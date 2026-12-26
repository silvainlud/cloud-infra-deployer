use super::doc::{render, render_preserving, LinkDoc, Named, Res};
use super::{Observed, ObservedInventory};
use crate::CoolifyKind;
use serde::Serialize;
use std::collections::BTreeSet;

/// Stack déployable (dossier avec un compose) du dépôt : chemin relatif à `src/` et serveur du dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackInput {
    pub path: String,
    pub server: String,
}

/// `.coolify.yaml` trouvé dans le dépôt (`dir` relatif à `src/`) avec son texte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkFile {
    pub dir: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Lie,
    Manquant,
    Incoherent,
    Illisible,
    /// L'API Coolify de l'équipe n'a pas pu être lue : seuls les contrôles locaux ont eu lieu.
    NonVerifiable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Anomaly {
    pub code: &'static str,
    pub message: String,
    /// `erreur` rend la liaison incohérente ; `avertissement` n'empêche pas « lié ».
    pub gravite: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub equipe: String,
    pub uuid: String,
    pub nom: String,
    #[serde(rename = "type")]
    pub type_: &'static str,
    pub score: u32,
    pub raison: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Proposition {
    pub fichier: String,
    /// Texte actuel du fichier (`None` : le fichier n'existe pas encore).
    pub avant: Option<String>,
    pub apres: String,
    pub explication: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StackReport {
    pub stack: String,
    pub serveur: String,
    pub etat: LinkState,
    /// Fichier qui s'applique (chemin relatif à la racine du dépôt), même s'il ne mentionne pas encore la stack.
    pub fichier: Option<String>,
    pub cle: String,
    pub equipe: Option<String>,
    pub ressource: Option<Res>,
    pub anomalies: Vec<Anomaly>,
    pub candidats: Vec<Candidate>,
    pub proposition: Option<Proposition>,
}

/// Nom d'équipe tel qu'on l'affiche : l'équipe du serveur `project` s'écrit `projet` dans les `.coolify.yaml` existants (identifiant
/// conservé tel quel, jamais réécrit) mais s'appelle `project` partout ailleurs (serveur, `COOLIFY_PROJECT_*`, `src/project/`).
pub fn team_label(id: &str) -> &str {
    if id.eq_ignore_ascii_case("projet") {
        "project"
    } else {
        id
    }
}

/// La clé de serveur du fichier est cohérente quand elle égale le nom Coolify du serveur ou son premier label DNS
/// (`data2` pour `data2.silvain.eu`), sans tenir compte de la casse.
pub fn server_key_matches(coolify_name: &str, key: &str) -> bool {
    let (n, k) = (coolify_name.trim(), key.trim());
    n.eq_ignore_ascii_case(k)
        || n.split('.')
            .next()
            .is_some_and(|l| l.eq_ignore_ascii_case(k))
}

fn kind_str(k: CoolifyKind) -> &'static str {
    match k {
        CoolifyKind::Application => "application",
        CoolifyKind::Service => "service",
        CoolifyKind::Database => "database",
    }
}

fn norm(p: &str) -> String {
    let t = p.trim().trim_end_matches('/');
    if t.starts_with('/') {
        t.to_string()
    } else {
        format!("/{t}")
    }
}

/// Dossier du compose que Coolify déploie : Base Directory + dossier de la « Docker Compose Location ».
fn deployed_dir(o: &Observed) -> Option<String> {
    let base = norm(o.base_directory.as_deref()?);
    let loc = o.compose_location.as_deref().unwrap_or("/");
    let sub = norm(loc.rsplit_once('/').map_or("", |(d, _)| d));
    Some(if sub == "/" || sub == "/." {
        if base.is_empty() {
            "/".into()
        } else {
            base
        }
    } else {
        format!("{}{sub}", if base == "/" { "" } else { &base })
    })
}

fn path_matches(o: &Observed, stack: &str) -> bool {
    deployed_dir(o).is_some_and(|d| d == format!("/src/{stack}"))
}

fn candidates(
    stack: &StackInput,
    inv: &ObservedInventory,
    used: &BTreeSet<String>,
    only_team: Option<&str>,
) -> Vec<(u32, Candidate)> {
    let last = stack.path.rsplit('/').next().unwrap_or_default();
    let mut out: Vec<(u32, Candidate)> = inv
        .resources
        .iter()
        .filter(|o| only_team.is_none_or(|t| o.team == t) && !used.contains(&o.uuid))
        .filter_map(|o| {
            let mut score = 0;
            let mut why = vec![];
            if path_matches(o, &stack.path) {
                score += 100;
                why.push(format!(
                    "Base Directory et Docker Compose Location pointent /src/{}",
                    stack.path
                ));
            }
            if o.name == last || o.name.eq_ignore_ascii_case(last) {
                score += 60;
                why.push(format!("nom identique à « {last} »"));
            }
            (score > 0).then(|| {
                (
                    score,
                    Candidate {
                        equipe: o.team.clone(),
                        uuid: o.uuid.clone(),
                        nom: o.name.clone(),
                        type_: kind_str(o.kind),
                        score,
                        raison: why.join(" ; "),
                    },
                )
            })
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.nom.cmp(&b.1.nom)));
    out.truncate(3);
    out
}

fn err(code: &'static str, message: String) -> Anomaly {
    Anomaly {
        code,
        message,
        gravite: "erreur",
    }
}

pub fn analyse(
    stacks: &[StackInput],
    files: &[LinkFile],
    inv: &ObservedInventory,
) -> Vec<StackReport> {
    // Ressources déjà liées par une stack : exclues des candidats d'une autre.
    let mut used: Vec<(String, String)> = vec![];
    for f in files {
        if let Ok(d) = LinkDoc::parse(&f.text) {
            for (k, r) in &d.ressources {
                let stack = if k == "." {
                    f.dir.clone()
                } else {
                    format!("{}/{k}", f.dir)
                };
                used.push((stack, r.uuid.clone()));
            }
        }
    }
    stacks.iter().map(|s| one(s, files, inv, &used)).collect()
}

fn one(
    stack: &StackInput,
    files: &[LinkFile],
    inv: &ObservedInventory,
    used: &[(String, String)],
) -> StackReport {
    let parent = stack.path.rsplit_once('/').map(|(p, _)| p.to_string());
    let (file, key) = match files.iter().find(|f| f.dir == stack.path) {
        Some(f) => (Some(f), ".".to_string()),
        None => (
            parent
                .as_ref()
                .and_then(|p| files.iter().find(|f| &f.dir == p)),
            stack
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string(),
        ),
    };
    let mut rep = StackReport {
        stack: stack.path.clone(),
        serveur: stack.server.clone(),
        etat: LinkState::Manquant,
        fichier: file.map(|f| format!("src/{}/.coolify.yaml", f.dir)),
        cle: key.clone(),
        equipe: None,
        ressource: None,
        anomalies: vec![],
        candidats: vec![],
        proposition: None,
    };
    let used_elsewhere: BTreeSet<String> = used
        .iter()
        .filter(|(s, _)| s != &stack.path)
        .map(|(_, u)| u.clone())
        .collect();
    let doc = match file.map(|f| LinkDoc::parse(&f.text)) {
        Some(Err(e)) => {
            rep.etat = LinkState::Illisible;
            rep.anomalies.push(err("fichier-illisible", e));
            return rep;
        }
        Some(Ok(d)) => Some(d),
        None => None,
    };
    let entry = doc.as_ref().and_then(|d| d.ressources.get(&key));
    rep.ressource = entry.cloned();
    rep.equipe = doc.as_ref().map(|d| d.coolify.clone());
    let (Some(d), Some(e)) = (doc.as_ref(), entry) else {
        // Manquant : proposer une ressource Coolify candidate.
        let only = doc.as_ref().map(|d| d.coolify.as_str());
        let cands = candidates(stack, inv, &used_elsewhere, only);
        rep.proposition = best(&cands)
            .and_then(|c| find(inv, c))
            .and_then(|o| build(stack, file, doc.as_ref(), &key, o, &[]));
        rep.candidats = cands.into_iter().map(|c| c.1).collect();
        let why = match &rep.fichier {
            Some(f) => format!("{f} existe mais ne contient pas la clé « {key} »"),
            None => "aucun .coolify.yaml ne couvre cette stack".to_string(),
        };
        rep.anomalies.push(err("liaison-manquante", why));
        return rep;
    };
    if d.serveur != stack.server {
        rep.anomalies.push(err(
            "serveur-different-du-dossier",
            format!(
                "le fichier annonce le serveur « {} » mais la stack est sous src/{}",
                d.serveur, stack.server
            ),
        ));
    }
    let team = &d.coolify;
    let mut fix_ids = vec![];
    if let Some(reason) = inv.unreachable.get(team) {
        rep.etat = if rep.anomalies.is_empty() {
            LinkState::NonVerifiable
        } else {
            LinkState::Incoherent
        };
        rep.anomalies.push(Anomaly {
            code: "coolify-injoignable",
            message: format!("équipe « {} » illisible : {reason}", team_label(team)),
            gravite: "avertissement",
        });
    } else {
        let team_res = || inv.resources.iter().filter(|o| &o.team == team);
        match team_res().find(|o| o.uuid == e.uuid) {
            None => {
                rep.anomalies.push(err(
                    "uuid-inconnu",
                    format!(
                        "la ressource {} n'existe pas dans l'équipe Coolify « {} »",
                        e.uuid,
                        team_label(team)
                    ),
                ));
                let cands = candidates(stack, inv, &used_elsewhere, Some(team));
                rep.candidats = cands.iter().map(|c| c.1.clone()).collect();
                rep.proposition = best(&cands)
                    .and_then(|c| find(inv, c))
                    .and_then(|o| build(stack, file, doc.as_ref(), &key, o, &["uuid"]));
            }
            Some(o) => {
                if e.kind != kind_str(o.kind) {
                    rep.anomalies.push(err(
                        "type-different",
                        format!(
                            "le fichier dit « {} », Coolify dit « {} »",
                            e.kind,
                            kind_str(o.kind)
                        ),
                    ));
                    fix_ids.push("type");
                }
                if !e.nom.is_empty() && e.nom != o.name {
                    rep.anomalies.push(err(
                        "nom-different",
                        format!(
                            "nom « {} » dans le fichier, « {} » dans Coolify",
                            e.nom, o.name
                        ),
                    ));
                    fix_ids.push("nom");
                }
                if o.kind == CoolifyKind::Application {
                    if let (Some(dir), true) = (deployed_dir(o), o.base_directory.is_some()) {
                        if dir != format!("/src/{}", stack.path) {
                            rep.anomalies.push(err(
                                "base-directory-different",
                                format!("Coolify déploie {dir} (Base Directory + Docker Compose Location) au lieu de /src/{}", stack.path),
                            ));
                        }
                    }
                }
                if let Some(p) = &o.project {
                    if p.uuid != d.projet.uuid {
                        rep.anomalies.push(err(
                            "projet-different",
                            format!(
                                "projet « {} » dans Coolify, « {} » dans le fichier",
                                p.nom, d.projet.nom
                            ),
                        ));
                        fix_ids.push("projet");
                    }
                }
                if let Some(en) = &o.environment {
                    if en.uuid != d.environnement.uuid {
                        rep.anomalies.push(err(
                            "environnement-different",
                            format!(
                                "environnement « {} » dans Coolify, « {} » dans le fichier",
                                en.nom, d.environnement.nom
                            ),
                        ));
                        fix_ids.push("environnement");
                    }
                }
                if let Some(s) = &o.server {
                    if !server_key_matches(s, &d.serveur) {
                        rep.anomalies.push(Anomaly {
                            code: "serveur-different",
                            message: format!("serveur Coolify « {s} », clé de serveur « {} » dans le fichier (noms différents : à vérifier)", d.serveur),
                            gravite: "avertissement",
                        });
                    }
                }
                if !fix_ids.is_empty() {
                    rep.proposition = build(stack, file, doc.as_ref(), &key, o, &fix_ids);
                }
                rep.etat = LinkState::Lie;
            }
        }
    }
    if rep.anomalies.iter().any(|a| a.gravite == "erreur") {
        rep.etat = LinkState::Incoherent;
    } else if rep.etat == LinkState::Manquant {
        rep.etat = LinkState::Lie;
    }
    rep
}

/// Ressource Coolify proposée dans la liste de choix de l'interface (jamais de jeton ni de valeur secrète).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub equipe: String,
    pub uuid: String,
    pub nom: String,
    #[serde(rename = "type")]
    pub type_: &'static str,
    pub serveur: Option<String>,
    pub projet: Option<String>,
    pub environnement: Option<String>,
    /// Stack qui pointe déjà vers cette ressource dans un `.coolify.yaml`.
    pub liee_a: Option<String>,
}

/// Toutes les ressources Coolify lisibles, avec la stack qui les utilise déjà.
pub fn choices(files: &[LinkFile], inv: &ObservedInventory) -> Vec<Choice> {
    let mut used: Vec<(String, String)> = vec![];
    for f in files {
        if let Ok(d) = LinkDoc::parse(&f.text) {
            for (k, r) in &d.ressources {
                let stack = if k == "." {
                    f.dir.clone()
                } else {
                    format!("{}/{k}", f.dir)
                };
                used.push((r.uuid.clone(), stack));
            }
        }
    }
    let mut out: Vec<Choice> = inv
        .resources
        .iter()
        .map(|o| Choice {
            equipe: o.team.clone(),
            uuid: o.uuid.clone(),
            nom: o.name.clone(),
            type_: kind_str(o.kind),
            serveur: o.server.clone(),
            projet: o.project.as_ref().map(|p| p.nom.clone()),
            environnement: o.environment.as_ref().map(|e| e.nom.clone()),
            liee_a: used
                .iter()
                .find(|(u, _)| u == &o.uuid)
                .map(|(_, s)| s.clone()),
        })
        .collect();
    out.sort_by(|a, b| (&a.equipe, &a.nom, &a.uuid).cmp(&(&b.equipe, &b.nom, &b.uuid)));
    out
}

/// Correction pour une ressource choisie à la main (équipe + uuid), comme la sélection de l'outil local `coolify-lien.py lier`.
/// `Ok(None)` : le fichier est déjà tel que le choix l'écrirait.
pub fn propose_choice(
    stack: &StackInput,
    files: &[LinkFile],
    inv: &ObservedInventory,
    team: &str,
    uuid: &str,
) -> Result<Option<Proposition>, String> {
    let o = inv
        .resources
        .iter()
        .find(|o| o.team == team && o.uuid == uuid)
        .ok_or_else(|| {
            format!(
                "ressource {uuid} introuvable dans l'équipe Coolify « {} »",
                team_label(team)
            )
        })?;
    let parent = stack.path.rsplit_once('/').map(|(p, _)| p);
    let (file, key) = match files.iter().find(|f| f.dir == stack.path) {
        Some(f) => (Some(f), ".".to_string()),
        None => (
            parent.and_then(|p| files.iter().find(|f| f.dir == p)),
            stack
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string(),
        ),
    };
    let doc = match file.map(|f| LinkDoc::parse(&f.text)) {
        Some(Err(e)) => return Err(e),
        Some(Ok(d)) => Some(d),
        None => None,
    };
    if let Some(d) = &doc {
        if d.coolify != team {
            return Err(format!(
                "le fichier concerne l'équipe « {} » : une ressource de l'équipe « {} » ne peut pas y figurer",
                team_label(&d.coolify),
                team_label(team)
            ));
        }
    } else if o.project.is_none() || o.environment.is_none() {
        return Err("Coolify ne donne pas le projet ou l'environnement de cette ressource : impossible de créer le fichier".into());
    }
    if let Some(other) = files.iter().find_map(|f| {
        let d = LinkDoc::parse(&f.text).ok()?;
        d.ressources.iter().find_map(|(k, r)| {
            let s = if k == "." {
                f.dir.clone()
            } else {
                format!("{}/{k}", f.dir)
            };
            (r.uuid == uuid && s != stack.path).then_some(s)
        })
    }) {
        return Err(format!("cette ressource est déjà liée à la stack {other}"));
    }
    Ok(build(stack, file, doc.as_ref(), &key, o, &[]))
}

fn best(c: &[(u32, Candidate)]) -> Option<&Candidate> {
    let first = c.first()?;
    let second_score = c.get(1).map(|x| x.0).unwrap_or(0);
    (first.0 >= 50 && first.0 > second_score).then_some(&first.1)
}

fn find<'a>(inv: &'a ObservedInventory, c: &Candidate) -> Option<&'a Observed> {
    inv.resources
        .iter()
        .find(|o| o.uuid == c.uuid && o.team == c.equipe)
}

/// Correction : fichier existant mis à jour pour la seule clé de la stack, ou nouveau fichier à la racine de la stack.
fn build(
    stack: &StackInput,
    file: Option<&LinkFile>,
    doc: Option<&LinkDoc>,
    key: &str,
    o: &Observed,
    _fix: &[&str],
) -> Option<Proposition> {
    let res = Res {
        uuid: o.uuid.clone(),
        kind: kind_str(o.kind).into(),
        nom: o.name.clone(),
    };
    let (path, new_doc, key_used) = match (file, doc) {
        (Some(f), Some(d)) => {
            let mut d = d.clone();
            d.ressources.insert(key.to_string(), res);
            if d.serveur != stack.server {
                d.serveur = stack.server.clone();
            }
            if let Some(p) = &o.project {
                d.projet = p.clone();
            }
            if let Some(e) = &o.environment {
                d.environnement = e.clone();
            }
            (format!("src/{}/.coolify.yaml", f.dir), d, key.to_string())
        }
        _ => {
            let (p, e) = (o.project.clone()?, o.environment.clone()?);
            let d = LinkDoc {
                version: 1,
                serveur: stack.server.clone(),
                coolify: o.team.clone(),
                projet: Named {
                    nom: p.nom,
                    uuid: p.uuid,
                },
                environnement: Named {
                    nom: e.nom,
                    uuid: e.uuid,
                },
                ressources: [(".".to_string(), res)].into_iter().collect(),
            };
            (
                format!("src/{}/.coolify.yaml", stack.path),
                d,
                ".".to_string(),
            )
        }
    };
    // Fichier existant : ses commentaires et lignes inchangées sont conservés ; nouveau fichier : format habituel.
    let apres = match file {
        Some(f) => render_preserving(&f.text, &new_doc),
        None => render(&new_doc),
    };
    let avant = file.map(|f| f.text.clone());
    if avant.as_deref() == Some(apres.as_str()) {
        return None;
    }
    let explication = match &avant {
        None => format!(
            "créer le fichier avec la ressource « {} » ({}) de l'équipe {}",
            o.name,
            kind_str(o.kind),
            team_label(&o.team)
        ),
        Some(_) => format!(
            "aligner l'entrée « {key_used} » sur la ressource Coolify « {} » ({})",
            o.name, o.uuid
        ),
    };
    Some(Proposition {
        fichier: path,
        avant,
        apres,
        explication,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(team: &str, uuid: &str, name: &str, base: Option<&str>, loc: Option<&str>) -> Observed {
        Observed {
            team: team.into(),
            uuid: uuid.into(),
            name: name.into(),
            kind: CoolifyKind::Application,
            base_directory: base.map(Into::into),
            compose_location: loc.map(Into::into),
            server: None,
            project: Some(Named {
                nom: "Deployer".into(),
                uuid: "proj-uuid-0001".into(),
            }),
            environment: Some(Named {
                nom: "production".into(),
                uuid: "env-uuid-00001".into(),
            }),
        }
    }
    fn stack(p: &str) -> StackInput {
        StackInput {
            path: p.into(),
            server: p.split('/').next().unwrap().into(),
        }
    }
    fn inv(r: Vec<Observed>) -> ObservedInventory {
        ObservedInventory {
            resources: r,
            unreachable: Default::default(),
        }
    }
    fn file(dir: &str, team: &str, entries: &str) -> LinkFile {
        LinkFile {
            dir: dir.into(),
            text: format!("version: 1\nserveur: {}\ncoolify: {team}\nprojet: {{ nom: Deployer, uuid: proj-uuid-0001 }}\nenvironnement: {{ nom: production, uuid: env-uuid-00001 }}\nressources:\n{entries}", dir.split('/').next().unwrap()),
        }
    }

    #[test]
    fn a_missing_link_gets_a_new_file_from_the_resource_that_points_at_the_stack() {
        let i = inv(vec![
            obs(
                "projet",
                "uuid-ui-0001",
                "project-deployer-ui",
                Some("/src/project/deployer"),
                Some("/ui/compose.yaml"),
            ),
            obs(
                "projet",
                "uuid-api-0001",
                "project-deployer",
                Some("/src/project/deployer"),
                Some("/api/compose.yaml"),
            ),
        ]);
        let r = &analyse(&[stack("project/deployer/ui")], &[], &i)[0];
        assert_eq!(r.etat, LinkState::Manquant);
        let p = r.proposition.as_ref().expect("proposition");
        assert_eq!(p.fichier, "src/project/deployer/ui/.coolify.yaml");
        assert!(p.avant.is_none());
        assert!(
            p.apres.contains("uuid-ui-0001")
                && p.apres.contains("coolify: projet")
                && p.apres.contains("  .: {")
        );
        assert_eq!(r.candidats[0].uuid, "uuid-ui-0001");
    }

    #[test]
    fn an_ambiguous_match_proposes_nothing_but_lists_candidates() {
        let i = inv(vec![
            obs(
                "projet",
                "uuid-a-00001",
                "x",
                Some("/src/project/s"),
                Some("/compose.yaml"),
            ),
            obs(
                "projet",
                "uuid-b-00001",
                "x",
                Some("/src/project/s"),
                Some("/compose.yaml"),
            ),
        ]);
        let r = &analyse(&[stack("project/s")], &[], &i)[0];
        assert!(r.proposition.is_none());
        assert_eq!(r.candidats.len(), 2);
    }

    #[test]
    fn a_consistent_link_is_ok() {
        let f = file(
            "project/hub",
            "projet",
            "  .: { uuid: uuid-hub-0001, type: application, nom: hub }\n",
        );
        let i = inv(vec![obs(
            "projet",
            "uuid-hub-0001",
            "hub",
            Some("/src/project/hub"),
            Some("/docker-compose.yaml"),
        )]);
        let r = &analyse(&[stack("project/hub")], &[f], &i)[0];
        assert_eq!(r.etat, LinkState::Lie);
        assert!(r.anomalies.is_empty() && r.proposition.is_none());
    }

    #[test]
    fn differences_with_coolify_are_named_and_corrected_in_the_existing_file() {
        let f = file(
            "project/hub",
            "projet",
            "  .: { uuid: uuid-hub-0001, type: service, nom: ancien }\n",
        );
        let mut o = obs(
            "projet",
            "uuid-hub-0001",
            "hub",
            Some("/src/project/autre"),
            Some("/docker-compose.yaml"),
        );
        o.project = Some(Named {
            nom: "Hub".into(),
            uuid: "proj-autre-001".into(),
        });
        let r = &analyse(&[stack("project/hub")], &[f], &inv(vec![o]))[0];
        assert_eq!(r.etat, LinkState::Incoherent);
        let codes: Vec<_> = r.anomalies.iter().map(|a| a.code).collect();
        for c in [
            "type-different",
            "nom-different",
            "base-directory-different",
            "projet-different",
        ] {
            assert!(codes.contains(&c), "{c} absent de {codes:?}");
        }
        let p = r.proposition.as_ref().unwrap();
        assert!(
            p.avant.is_some()
                && p.apres.contains("nom: hub }")
                && p.apres.contains("proj-autre-001")
        );
        assert_eq!(
            LinkDoc::parse(&p.apres).unwrap().ressources["."].kind,
            "application"
        );
    }

    #[test]
    fn an_unknown_uuid_is_replaced_only_by_an_unambiguous_candidate() {
        let f = file(
            "data2/a",
            "infra",
            "  .: { uuid: disparu-0001, type: application, nom: a }\n",
        );
        let i = inv(vec![obs(
            "infra",
            "uuid-a-00001",
            "a",
            Some("/src/data2/a"),
            Some("/compose.yaml"),
        )]);
        let r = &analyse(&[stack("data2/a")], &[f], &i)[0];
        assert_eq!(r.etat, LinkState::Incoherent);
        assert!(r.anomalies.iter().any(|a| a.code == "uuid-inconnu"));
        assert!(r
            .proposition
            .as_ref()
            .unwrap()
            .apres
            .contains("uuid-a-00001"));
    }

    #[test]
    fn a_family_file_gets_the_missing_key_without_touching_the_others() {
        let f = file(
            "project/keycloak",
            "infra",
            "  database: { uuid: uuid-db-00001, type: application, nom: database }\n",
        );
        let i = inv(vec![
            obs(
                "infra",
                "uuid-db-00001",
                "database",
                Some("/src/project/keycloak/database"),
                Some("/compose.yaml"),
            ),
            obs(
                "infra",
                "uuid-kc-00001",
                "keycloak",
                Some("/src/project/keycloak/keycloak"),
                Some("/compose.yaml"),
            ),
        ]);
        let r = &analyse(
            &[stack("project/keycloak/keycloak")],
            std::slice::from_ref(&f),
            &i,
        )[0];
        assert_eq!(r.etat, LinkState::Manquant);
        let p = r.proposition.as_ref().unwrap();
        assert_eq!(p.fichier, "src/project/keycloak/.coolify.yaml");
        assert!(
            p.apres.contains("  database: { uuid: uuid-db-00001")
                && p.apres.contains("  keycloak: { uuid: uuid-kc-00001")
        );
        // l'autre stack de la famille reste liée
        let db = &analyse(&[stack("project/keycloak/database")], &[f], &i)[0];
        assert_eq!(db.etat, LinkState::Lie);
    }

    #[test]
    fn an_unreachable_team_is_not_verifiable_and_an_unreadable_file_is_reported() {
        let f = file(
            "data2/a",
            "infra",
            "  .: { uuid: uuid-a-00001, type: application, nom: a }\n",
        );
        let mut i = inv(vec![]);
        i.unreachable
            .insert("infra".into(), "équipe non configurée".into());
        assert_eq!(
            analyse(&[stack("data2/a")], &[f], &i)[0].etat,
            LinkState::NonVerifiable
        );
        let bad = LinkFile {
            dir: "data2/b".into(),
            text: "pas du yaml: [".into(),
        };
        let r = &analyse(&[stack("data2/b")], &[bad], &i)[0];
        assert_eq!(r.etat, LinkState::Illisible);
        assert!(r.proposition.is_none());
    }

    #[test]
    fn the_server_in_the_file_must_be_the_one_of_the_folder() {
        let mut f = file(
            "data2/a",
            "infra",
            "  .: { uuid: uuid-a-00001, type: application, nom: a }\n",
        );
        f.text = f.text.replace("serveur: data2", "serveur: project");
        let i = inv(vec![obs("infra", "uuid-a-00001", "a", None, None)]);
        let r = &analyse(&[stack("data2/a")], &[f], &i)[0];
        assert_eq!(r.etat, LinkState::Incoherent);
        assert!(r
            .anomalies
            .iter()
            .any(|a| a.code == "serveur-different-du-dossier"));
    }

    #[test]
    fn a_short_server_key_matches_the_full_coolify_name_but_not_another_server() {
        assert!(server_key_matches("data2.silvain.eu", "data2"));
        assert!(server_key_matches("Data2", "data2"));
        assert!(server_key_matches("data2", "data2"));
        assert!(!server_key_matches("project.silvain.eu", "data2"));
        let mut o = obs("infra", "uuid-a-00001", "immich", None, None);
        o.server = Some("data2.silvain.eu".into());
        let f = file(
            "data2/immich",
            "infra",
            "  .: { uuid: uuid-a-00001, type: application, nom: immich }\n",
        );
        let r = &analyse(
            &[stack("data2/immich")],
            std::slice::from_ref(&f),
            &inv(vec![o.clone()]),
        )[0];
        assert!(
            r.anomalies.iter().all(|a| a.code != "serveur-different"),
            "{:?}",
            r.anomalies
        );
        o.server = Some("project.silvain.eu".into());
        let r = &analyse(&[stack("data2/immich")], &[f], &inv(vec![o]))[0];
        assert!(r.anomalies.iter().any(|a| a.code == "serveur-different"));
    }

    #[test]
    fn the_projet_team_is_shown_as_project_but_stored_unchanged() {
        assert_eq!(
            (team_label("projet"), team_label("infra")),
            ("project", "infra")
        );
        let i = inv(vec![obs("projet", "uuid-a-00001", "x", None, None)]);
        let p = propose_choice(&stack("project/s"), &[], &i, "projet", "uuid-a-00001")
            .unwrap()
            .unwrap();
        assert!(p.apres.contains("coolify: projet\n"), "{}", p.apres);
        assert!(p.explication.contains("équipe project") && !p.explication.contains("projet"));
    }

    #[test]
    fn a_hand_picked_resource_writes_the_same_file_as_an_automatic_match() {
        let i = inv(vec![
            obs("projet", "uuid-a-00001", "x", None, None),
            obs("projet", "uuid-b-00001", "y", None, None),
        ]);
        let st = stack("project/s");
        let p = propose_choice(&st, &[], &i, "projet", "uuid-b-00001")
            .unwrap()
            .unwrap();
        assert_eq!(p.fichier, "src/project/s/.coolify.yaml");
        assert!(
            p.avant.is_none()
                && p.apres
                    .contains("{ uuid: uuid-b-00001, type: application, nom: y }")
        );
        assert_eq!(LinkDoc::parse(&p.apres).unwrap().coolify, "projet");
        assert!(propose_choice(&st, &[], &i, "projet", "inconnu").is_err());
    }

    #[test]
    fn a_hand_picked_resource_must_be_in_the_team_of_the_file_and_free() {
        let i = inv(vec![
            obs("projet", "uuid-a-00001", "x", None, None),
            obs("infra", "uuid-b-00001", "y", None, None),
        ]);
        let f = file(
            "project",
            "projet",
            "  hub: { uuid: uuid-a-00001, type: application, nom: x }\n",
        );
        let st = stack("project/s");
        let e =
            propose_choice(&st, std::slice::from_ref(&f), &i, "infra", "uuid-b-00001").unwrap_err();
        assert!(e.contains("équipe"));
        let e = propose_choice(&st, &[f], &i, "projet", "uuid-a-00001").unwrap_err();
        assert!(e.contains("project/hub"));
    }

    #[test]
    fn the_choice_list_names_the_stack_that_already_uses_each_resource() {
        let i = inv(vec![
            obs("projet", "uuid-a-00001", "x", None, None),
            obs("projet", "uuid-b-00001", "y", None, None),
        ]);
        let f = file(
            "project",
            "projet",
            "  hub: { uuid: uuid-a-00001, type: application, nom: x }\n",
        );
        let c = choices(&[f], &i);
        assert_eq!(c[0].liee_a.as_deref(), Some("project/hub"));
        assert!(c[1].liee_a.is_none());
    }
}
