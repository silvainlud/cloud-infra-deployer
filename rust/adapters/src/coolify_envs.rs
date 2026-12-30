//! Écriture des variables d'une ressource Coolify pour l'injection Keycloak (étape 5).
//!
//! La ressource (`data2/dozzle`) est résolue par son `.coolify.yaml` (équipe, uuid, type `application` ou `service`) ; le jeton de l'équipe
//! est `COOLIFY_<ÉQUIPE>_TOKEN` (celui du déploiement). Seules les variables **de la ressource** sont touchées, jamais les variables
//! partagées. Aucun redéploiement. Forme de l'API (POST/PATCH `…/envs`, `is_preview`, `is_literal`, `is_runtime`, `is_buildtime`) :
//! d'après la documentation de Coolify, **non vérifiée contre un vrai Coolify** (testée sur un faux serveur).

use crate::coolify_deployer::HttpCoolifyDeployer;
use crate::coolify_http::team_env_keys;
use async_trait::async_trait;
use deployer_application::deploy::CoolifyError;
use deployer_application::keycloak::{
    Constat, CoolifyVariables, EtatVariable, KeycloakError, RessourceCoolify,
};
use deployer_application::ports::InfraRepo;
use deployer_domain::coolify_link::LinkDoc;
use deployer_domain::keycloak::Secret;
use serde::Deserialize;
use std::sync::Arc;

type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct CoolifyEnvs {
    repo: Arc<dyn InfraRepo>,
    env: EnvFn,
    envs_path: String,
}

#[derive(Deserialize)]
struct EnvVar {
    key: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    is_preview: bool,
    #[serde(default)]
    is_shown_once: bool,
    #[serde(default)]
    is_sensitive: bool,
}

struct Cible {
    client: HttpCoolifyDeployer,
    chemin: String,
    ressource: RessourceCoolify,
}

fn kc(e: CoolifyError) -> KeycloakError {
    KeycloakError::Autre(e.to_string())
}

/// Résout `serveur/stack[/sous-stack]` vers sa ressource Coolify : `.coolify.yaml` du dossier lui-même (clé « . »), sinon celui du
/// dossier parent (clé = dernier segment : `project/headscale/headplane` → `project/headscale/.coolify.yaml`, clé `headplane`).
pub(crate) fn trouver_ressource<'a>(
    fichiers: &'a [deployer_domain::coolify_link::LinkFile],
    ressource: &str,
) -> Result<
    (
        &'a deployer_domain::coolify_link::LinkFile,
        LinkDoc,
        deployer_domain::coolify_link::Res,
    ),
    KeycloakError,
> {
    let parent = ressource.rsplit_once('/').map(|(p, _)| p);
    let dernier = ressource.rsplit('/').next().unwrap_or(ressource);
    let cherche = format!(
        "chemins cherchés : src/{ressource}/.coolify.yaml (clé « . ») et src/{}/.coolify.yaml (clé « {dernier} »)",
        parent.unwrap_or("")
    );
    for (dir, cle) in [(Some(ressource), "."), (parent, dernier)] {
        let Some(dir) = dir else { continue };
        let Some(f) = fichiers.iter().find(|f| f.dir == dir) else {
            continue;
        };
        let doc = LinkDoc::parse(&f.text).map_err(KeycloakError::Autre)?;
        if let Some(res) = doc.ressources.get(cle).cloned() {
            return Ok((f, doc, res));
        }
    }
    // un .coolify.yaml existe mais ne désigne pas cette ressource : dire laquelle est ambiguë plutôt que « aucun fichier »
    for dir in [Some(ressource), parent].into_iter().flatten() {
        if let Some(f) = fichiers.iter().find(|f| f.dir == dir) {
            let doc = LinkDoc::parse(&f.text).map_err(KeycloakError::Autre)?;
            let cles: Vec<&str> = doc.ressources.keys().map(String::as_str).collect();
            return Err(KeycloakError::Autre(format!(
                "ressource Coolify ambiguë : {ressource} n'est pas désignée par src/{dir}/.coolify.yaml (ressources : {}) ; {cherche}",
                cles.join(", ")
            )));
        }
    }
    Err(KeycloakError::Autre(format!(
        "{ressource} : aucun .coolify.yaml ({cherche})"
    )))
}

impl CoolifyEnvs {
    pub fn new(repo: Arc<dyn InfraRepo>, env: EnvFn, envs_path: &str) -> Self {
        Self {
            repo,
            env,
            envs_path: envs_path.into(),
        }
    }

    /// Résout `serveur/stack` en client Coolify de l'équipe et chemin des variables.
    async fn cible(&self, ressource: &str) -> Result<Cible, KeycloakError> {
        let fichiers = self
            .repo
            .link_files()
            .await
            .map_err(|e| KeycloakError::Autre(e.to_string()))?;
        let (_, doc, res) = trouver_ressource(&fichiers, ressource)?;
        let (url, token) = team_env_keys(&doc.coolify)
            .into_iter()
            .find_map(|k| {
                Some((
                    (self.env)(&format!("COOLIFY_{k}_URL"))?,
                    (self.env)(&format!("COOLIFY_{k}_TOKEN"))?,
                ))
            })
            .ok_or_else(|| {
                KeycloakError::Autre(format!(
                    "équipe {} : COOLIFY_<ÉQUIPE>_URL / _TOKEN non définis",
                    doc.coolify
                ))
            })?;
        let client = HttpCoolifyDeployer::new(&url, &token, &self.envs_path);
        let chemin = match res.kind.as_str() {
            "application" => client.envs_path_for(&res.uuid),
            "service" => format!("/api/v1/services/{}/envs", res.uuid),
            autre => {
                return Err(KeycloakError::Autre(format!(
                    "{ressource} : type {autre} sans variables prises en charge"
                )))
            }
        };
        let ressource = RessourceCoolify {
            equipe: doc.coolify.clone(),
            uuid: res.uuid.clone(),
            kind: res.kind.clone(),
            nom: res.nom.clone(),
        };
        Ok(Cible {
            client,
            chemin,
            ressource,
        })
    }

    async fn lire(c: &Cible) -> Result<Vec<EnvVar>, KeycloakError> {
        let data = c
            .client
            .call("lecture variables", reqwest::Method::GET, &c.chemin, None)
            .await
            .map_err(kc)?;
        serde_json::from_slice(&data)
            .map_err(|_| KeycloakError::Autre("variables : réponse illisible".into()))
    }
}

/// Lecture de la valeur d'une variable de tag d'image dans le contexte Coolify de la ressource (jamais les variables partagées).
/// Une variable masquée, sensible ou affichée une fois n'est jamais considérée comme résolue.
#[async_trait]
impl deployer_application::images::ImageVariables for CoolifyEnvs {
    async fn managed_applications(
        &self,
        _variable: &str,
    ) -> Result<Vec<deployer_application::images::ManagedApplication>, String> {
        Ok(vec![])
    }

    async fn managed_value(
        &self,
        _application: &str,
        _variable: &str,
    ) -> deployer_application::images::VariableLookup {
        deployer_application::images::VariableLookup::Absent
    }

    async fn resource_value(
        &self,
        stack: &str,
        variable: &str,
    ) -> deployer_application::images::VariableLookup {
        use deployer_application::images::VariableLookup as L;
        let cible = match self.cible(stack).await {
            Ok(c) => c,
            Err(e) => return L::Unavailable(e.to_string()),
        };
        let liste = match Self::lire(&cible).await {
            Ok(l) => l,
            Err(e) => return L::Unavailable(e.to_string()),
        };
        let found: Vec<&EnvVar> = liste
            .iter()
            .filter(|e| !e.is_preview && e.key == variable)
            .collect();
        if found.is_empty() {
            return L::Absent;
        }
        match found.iter().find(|e| {
            !e.is_sensitive && !e.is_shown_once && e.value.as_deref().is_some_and(|v| !v.is_empty())
        }) {
            Some(e) => L::Value(e.value.clone().unwrap_or_default()),
            None if found
                .iter()
                .any(|e| e.is_sensitive || e.is_shown_once || e.value.is_none()) =>
            {
                L::Masked
            }
            None => L::Absent,
        }
    }
}

#[async_trait]
impl CoolifyVariables for CoolifyEnvs {
    /// Constat sur la variable de la ressource. Une valeur absente de la réponse (`value` null) pour une variable présente = valeur masquée
    /// par Coolify (`read:sensitive` manquant, `is_shown_once`) : jamais interprétée comme « absente ». Les variables `is_preview` ne comptent pas.
    async fn etat(
        &self,
        ressource: &str,
        variable: &str,
        voulu: Option<&Secret>,
    ) -> Result<Constat, KeycloakError> {
        let c = self.cible(ressource).await?;
        let liste = Self::lire(&c).await?;
        let (mut hors_preview, mut preview) = (vec![], false);
        for e in liste.iter().filter(|e| e.key == variable) {
            if e.is_preview {
                preview = true;
            } else {
                hors_preview.push(e);
            }
        }
        let (etat, motif) = if hors_preview.is_empty() {
            let proche = liste
                .iter()
                .any(|e| !e.is_preview && e.key.eq_ignore_ascii_case(variable));
            let m = if preview {
                "absente (seule une variable « preview » de ce nom existe)".to_string()
            } else if proche {
                "absente sous ce nom exact (une variable de même nom existe avec une autre casse)"
                    .to_string()
            } else {
                format!(
                    "absente des {} variable(s) de la ressource interrogée",
                    liste.len()
                )
            };
            (EtatVariable::Absent, m)
        } else {
            // plusieurs entrées (build/runtime) : une valeur lisible identique suffit
            let lisibles: Vec<&&EnvVar> =
                hors_preview.iter().filter(|e| e.value.is_some()).collect();
            match voulu {
                None => (
                    EtatVariable::NonVerifiable,
                    "présente ; valeur voulue non calculable".into(),
                ),
                Some(w) if lisibles.is_empty() => {
                    let _ = w;
                    (EtatVariable::Illisible, "présente, mais Coolify masque la valeur (droit read:sensitive du jeton ou variable « affichée une fois »)".into())
                }
                Some(w)
                    if lisibles.iter().any(|e| {
                        Secret::new(e.value.clone().unwrap_or_default()).constant_time_eq(w)
                    }) =>
                {
                    (EtatVariable::Ok, "présente et identique".into())
                }
                Some(_)
                    if hors_preview.iter().all(|e| {
                        (e.is_shown_once || e.is_sensitive)
                            && e.value.as_deref().unwrap_or("").is_empty()
                    }) =>
                {
                    (
                        EtatVariable::Illisible,
                        "présente, valeur vide ou masquée par Coolify".into(),
                    )
                }
                Some(_) => (EtatVariable::Divergent, "présente et différente".into()),
            }
        };
        Ok(Constat {
            etat,
            ressource: c.ressource,
            motif,
        })
    }

    async fn ecrire(
        &self,
        ressource: &str,
        variable: &str,
        valeur: &Secret,
        _secret: bool,
    ) -> Result<(), KeycloakError> {
        let c = self.cible(ressource).await?;
        let existe = Self::lire(&c)
            .await?
            .iter()
            .any(|e| e.key == variable && !e.is_preview);
        let methode = if existe {
            reqwest::Method::PATCH
        } else {
            reqwest::Method::POST
        };
        // `is_shown_once` n'est volontairement pas posé : Coolify ne renverrait plus la valeur et l'état ok/divergent serait inobservable.
        let corps = serde_json::json!({
            "key": variable, "value": valeur.expose(), "is_preview": false,
            "is_literal": true, "is_runtime": true, "is_buildtime": false,
        });
        c.client
            .call("écriture variable", methode, &c.chemin, Some(corps))
            .await
            .map(|_| ())
            .map_err(kc)
    }
}

#[cfg(test)]
mod tests_ressource {
    use super::*;
    use deployer_domain::coolify_link::LinkFile;

    const HEADSCALE: &str = "version: 1\nserveur: project\ncoolify: infra\nprojet: { nom: VPN, uuid: p }\nenvironnement: { nom: production, uuid: e }\nressources:\n  .: { uuid: u1, type: application, nom: headscale }\n  headplane: { uuid: u2, type: application, nom: headplane }\n  headscale-admin: { uuid: u3, type: application, nom: headscale-admin }\n";
    const BACKUPS: &str = "version: 1\nserveur: data2\ncoolify: infra\nprojet: { nom: B, uuid: p }\nenvironnement: { nom: production, uuid: e }\nressources:\n  databasus: { uuid: d1, type: application, nom: databasus }\n  zerobyte: { uuid: z1, type: application, nom: zerobyte }\n";

    fn fichiers() -> Vec<LinkFile> {
        vec![
            LinkFile {
                dir: "project/headscale".into(),
                text: HEADSCALE.into(),
            },
            LinkFile {
                dir: "data2/backups".into(),
                text: BACKUPS.into(),
            },
        ]
    }

    #[test]
    fn la_ressource_d_une_sous_stack_vient_du_coolify_yaml_de_la_stack_mere() {
        let f = fichiers();
        for (ressource, uuid) in [
            ("project/headscale", "u1"),
            ("project/headscale/headplane", "u2"),
            ("project/headscale/headscale-admin", "u3"),
            ("data2/backups/zerobyte", "z1"),
        ] {
            let (_, _, r) =
                trouver_ressource(&f, ressource).unwrap_or_else(|e| panic!("{ressource} : {e}"));
            assert_eq!(r.uuid, uuid, "{ressource}");
        }
    }

    #[test]
    fn une_ressource_ambigue_ou_absente_est_expliquee_avec_les_chemins_cherches() {
        let f = fichiers();
        let e = trouver_ressource(&f, "data2/backups")
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("ambiguë") && e.contains("databasus, zerobyte"),
            "{e}"
        );
        let e = trouver_ressource(&f, "project/headscale/inconnue")
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("ambiguë") && e.contains("src/project/headscale/.coolify.yaml"),
            "{e}"
        );
        let e = trouver_ressource(&f, "project/hub")
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("aucun .coolify.yaml")
                && e.contains("src/project/hub/.coolify.yaml")
                && e.contains("src/project/.coolify.yaml"),
            "{e}"
        );
    }

    fn lister(dir: &std::path::Path, rel: &str, sortie: &mut Vec<LinkFile>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if e.path().is_dir() && !n.starts_with('.') {
                lister(
                    &e.path(),
                    &if rel.is_empty() {
                        n
                    } else {
                        format!("{rel}/{n}")
                    },
                    sortie,
                );
            } else if n == ".coolify.yaml" {
                sortie.push(LinkFile {
                    dir: rel.into(),
                    text: std::fs::read_to_string(e.path()).unwrap(),
                });
            }
        }
    }

    /// Sur une copie locale du vrai dépôt (ignoré si absent) : la ressource Coolify de CHAQUE client déclaré se résout, sans ambiguïté.
    #[test]
    fn toutes_les_ressources_des_clients_du_depot_reel_se_resolvent() {
        let racine =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cloud-infra/src");
        if !racine.is_dir() {
            return;
        }
        let mut fichiers = vec![];
        lister(&racine, "", &mut fichiers);
        for serveur in ["data2", "project"] {
            let mut stacks = vec![];
            let mut pile = vec![racine.join(serveur)];
            while let Some(d) = pile.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    if e.path().is_dir() && !n.starts_with('.') {
                        pile.push(e.path());
                    } else if n == "keycloak.yaml"
                        && !d.components().any(|c| c.as_os_str() == "config")
                    {
                        stacks.push(e.path());
                    }
                }
            }
            for chemin in stacks {
                let t = std::fs::read_to_string(&chemin).unwrap();
                let dossier = chemin
                    .parent()
                    .unwrap()
                    .strip_prefix(&racine)
                    .unwrap()
                    .to_string_lossy()
                    .to_string();
                for c in deployer_domain::keycloak::StackFile::from_yaml(&t)
                    .unwrap()
                    .clients
                {
                    let mut cibles: Vec<String> = c.ressource.iter().cloned().collect();
                    for i in &c.injection {
                        cibles.extend(i.ressource.iter().cloned());
                        cibles.extend(i.ressources.iter().cloned());
                    }
                    if cibles.is_empty() {
                        cibles.push(dossier.clone());
                    }
                    for r in cibles {
                        match trouver_ressource(&fichiers, &r) {
                            Ok((f, _, res)) => println!(
                                "RAPPORT {}/{} -> {r} : src/{}/.coolify.yaml ({} / {})",
                                c.realm, c.client_id, f.dir, res.nom, res.kind
                            ),
                            Err(e) => panic!("{}/{} -> {r} : {e}", c.realm, c.client_id),
                        }
                    }
                }
            }
        }
    }
}
