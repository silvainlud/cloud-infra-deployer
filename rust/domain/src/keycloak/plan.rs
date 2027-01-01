//! Plan (étape 3) : ce que l'application ferait, **sans rien écrire**. Fonction pure : déclarations du dépôt + clients lus → lignes,
//! empreinte sha-256 du plan canonique (aucun secret n'y entre : seuls des champs de configuration non sensibles sont comparés).
//! L'étape 4 n'appliquera qu'un plan non expiré, une seule fois, dont l'empreinte est inchangée.

use super::classify::{classify, Classe, Declarations, Declare, Protections};
use super::observed::{ClientObserve, RoleObserve, ATTR_LOGO, ATTR_LOGO_SOURCE};
use super::stack_file::{client_integre, RoleAgrege, RoleDecl, ROLES_RESERVES};
use super::{ClientDecl, Profil};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Durée de validité d'un plan (décidé à l'étude : 15 minutes).
pub const VALIDITE_PLAN_MINUTES: i64 = 15;

/// État voulu, limité aux champs que la lecture observe aujourd'hui (le reste s'ajoutera avec l'écriture, étape 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Souhaite {
    pub public: bool,
    pub bearer_only: bool,
    /// Flux standard à utiliser uniquement lors de la création du client.
    pub flux_standard: bool,
    pub redirections: Vec<String>,
    /// Rôles de client déclarés (jamais de rôle de realm ni d'un client intégré : voir `souhaite`).
    pub roles: Vec<RoleVoulu>,
    /// La déclaration porte une section `roles` (sinon les rôles du client ne sont pas gérés).
    pub roles_geres: bool,
    /// Le plan propose de supprimer un rôle ou un agrégat non déclaré (`roles` explicite, sauf `supprimer_orphelins: false`).
    pub supprimer_roles_orphelins: bool,
    /// Logo déclaré (`representation.attributes.logoUri`) : URL http(s) à convertir en data URI à l'écriture, ou data URI déjà prête.
    pub logo: Option<String>,
    /// Stack (`serveur/stack`) à laquelle le client est rattaché : son icône (`icon.*`) sert de logo quand `logo` est absent.
    pub stack: Option<String>,
    /// Sources acceptables du logo par défaut (voir `SOURCES_ICONE` : la première est celle affichée dans l'écart), fournies au plan par
    /// l'appelant ; sans effet si `logo` est déclaré.
    pub icone_sources: Vec<String>,
}

/// Rôle de client voulu. Les agrégats vers un rôle de realm ou d'un autre client sont **documentaires** : jamais écrits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoleVoulu {
    pub nom: String,
    pub description: Option<String>,
    /// Agrégats vers d'autres rôles du MÊME client.
    pub agreges: Vec<String>,
    pub attributs: BTreeMap<String, Vec<String>>,
}

fn role_voulu(r: &RoleDecl) -> RoleVoulu {
    let (description, attributs) = match r {
        RoleDecl::Simple(_) => (None, BTreeMap::new()),
        RoleDecl::Detail(d) => (d.description.clone(), d.attributs.clone()),
    };
    RoleVoulu {
        nom: r.nom().to_string(),
        description,
        agreges: r
            .agrege()
            .iter()
            .filter_map(|a| match a {
                RoleAgrege::Meme(n) => Some(n.clone()),
                _ => None,
            })
            .collect(),
        attributs,
    }
}

/// Stack (`serveur/stack[/sous-stack]`) du dossier d'un `keycloak.yaml` (`src/data2/immich/keycloak.yaml` → `data2/immich`) ; `None` sous
/// le niveau d'une stack.
fn stack_du_fichier(fichier: &str) -> Option<String> {
    let mut p: Vec<&str> = fichier.split('/').filter(|s| !s.is_empty()).collect();
    p.pop()?;
    if p.first() == Some(&"src") {
        p.remove(0);
    }
    (p.len() >= 2).then(|| p.join("/"))
}

/// Comme `logo_declare_et_stack`, avec le repli sur le dossier du `keycloak.yaml` (même règle que `souhaite_depuis`).
pub fn logo_declare_et_stack_depuis(
    c: &ClientDecl,
    fichier: &str,
) -> (Option<String>, Option<String>) {
    let (logo, stack) = logo_declare_et_stack(c);
    (logo, stack.or_else(|| stack_du_fichier(fichier)))
}

/// Comme `souhaite`, avec le fichier de la déclaration : sans `ressource` ni `injection`, la stack du client est celle du dossier où vit
/// son `keycloak.yaml` (le client est déclaré à côté de la stack qui le consomme).
pub fn souhaite_depuis(c: &ClientDecl, fichier: &str) -> Option<Souhaite> {
    let mut s = souhaite(c)?;
    if s.stack.is_none() {
        s.stack = stack_du_fichier(fichier);
    }
    Some(s)
}

/// Logo déclaré (`representation.attributes.logoUri`) et stack (`serveur/stack`) d'un client déclaré, géré ou observé : les deux
/// entrées de la résolution du logo (voir `deployer_adapters::logo`).
pub fn logo_declare_et_stack(c: &ClientDecl) -> (Option<String>, Option<String>) {
    let logo = c
        .representation
        .as_ref()
        .and_then(|r| r.get("attributes")?.get(ATTR_LOGO)?.as_str())
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty());
    let stack = c
        .ressource
        .iter()
        .chain(
            c.injection
                .iter()
                .flat_map(|i| i.ressource.iter().chain(i.ressources.iter())),
        )
        .next()
        .cloned();
    (logo, stack)
}

/// État voulu d'une déclaration gérée ; `None` pour un simple lien (`mode: observe`).
pub fn souhaite(c: &ClientDecl) -> Option<Souhaite> {
    if c.observe() {
        return None;
    }
    let profil = c.profil?;
    let racine = c
        .urls
        .as_ref()
        .map(|u| u.racine.trim_end_matches('/').to_string())
        .filter(|r| !r.is_empty());
    let mut redirections: Vec<String> = c
        .urls
        .iter()
        .flat_map(|u| u.redirections.iter().chain(u.redirection.iter()))
        .map(|r| match (&racine, r.starts_with('/')) {
            (Some(rac), true) => format!("{rac}{r}"),
            _ => r.clone(),
        })
        .collect();
    if profil == Profil::Service || profil == Profil::Bearer {
        redirections.clear();
    }
    redirections.sort();
    redirections.dedup();
    // jamais de rôle d'un client intégré (realm-management…) : impossible de les écrire, même déclarés
    let roles_geres = c.roles.is_some() && !client_integre(&c.client_id);
    let roles = if roles_geres {
        c.roles
            .iter()
            .flat_map(|r| r.client.iter().map(role_voulu))
            .collect()
    } else {
        vec![]
    };
    let (logo, stack) = logo_declare_et_stack(c);
    Some(Souhaite {
        logo,
        stack,
        icone_sources: vec![],
        roles,
        roles_geres,
        supprimer_roles_orphelins: roles_geres
            && c.roles
                .as_ref()
                .is_some_and(|r| r.supprimer_orphelins.unwrap_or(true)),
        public: profil == Profil::SpaPublicPkce,
        bearer_only: profil == Profil::Bearer,
        flux_standard: !matches!(profil, Profil::Service | Profil::Bearer),
        redirections,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Le client n'existe pas dans Keycloak.
    Creer,
    MettreAJour,
    Conforme,
    /// Existe sans marque `deployer.managed` : l'adoption (étape 6, administrateur) est nécessaire, aucune écriture avant.
    AdoptionRequise,
    /// Système ou à examiner : jamais écrit.
    Refuse,
    /// Supprime un rôle de client (ou retire un agrégat) absent de la déclaration : destructif : appliqué seulement si sa ligne est sélectionnée.
    SupprimerRole,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ecart {
    pub champ: String,
    pub actuel: String,
    pub voulu: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LignePlan {
    pub realm: String,
    pub client_id: String,
    pub id: String,
    pub fichier: String,
    pub action: Action,
    pub raison: Option<String>,
    pub ecarts: Vec<Ecart>,
    /// Ligne `SupprimerRole` : rôle visé.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Ligne `SupprimerRole` : si présent, seul cet agrégat est retiré du rôle (le rôle reste).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agrege: Option<String>,
}

impl LignePlan {
    /// Identifiant de sélection : `realm/client_id`, ou `realm/client_id#role:NOM[#agrege:ENFANT]` pour une suppression de rôle.
    pub fn cle(&self) -> String {
        let mut c = format!("{}/{}", self.realm, self.client_id);
        if let Some(r) = &self.role {
            c.push_str(&format!("#role:{r}"));
        }
        if let Some(a) = &self.agrege {
            c.push_str(&format!("#agrege:{a}"));
        }
        c
    }
    /// Ce que l'administrateur doit retaper pour confirmer cette suppression : le nom du rôle, ou `rôle/agrégat`.
    pub fn confirmation(&self) -> Option<String> {
        let r = self.role.as_ref()?;
        Some(match &self.agrege {
            Some(a) => format!("{r}/{a}"),
            None => r.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    pub lignes: Vec<LignePlan>,
    /// sha-256 (hex) des lignes canoniques.
    pub empreinte: String,
    pub cree_a: DateTime<Utc>,
    pub expire_a: DateTime<Utc>,
}

impl Plan {
    pub fn expire(&self, maintenant: DateTime<Utc>) -> bool {
        maintenant >= self.expire_a
    }
    /// Nombre de lignes qui écriraient quelque chose (création ou mise à jour).
    pub fn changements(&self) -> usize {
        self.lignes
            .iter()
            .filter(|l| matches!(l.action, Action::Creer | Action::MettreAJour))
            .count()
    }
}

fn ecart(champ: &str, actuel: impl ToString, voulu: impl ToString) -> Ecart {
    Ecart {
        champ: champ.into(),
        actuel: actuel.to_string(),
        voulu: voulu.to_string(),
    }
}

fn comparer(c: &ClientObserve, s: &Souhaite) -> Vec<Ecart> {
    let mut e = vec![];
    if c.public != s.public {
        e.push(ecart("publicClient", c.public, s.public));
    }
    if c.bearer_only != s.bearer_only {
        e.push(ecart("bearerOnly", c.bearer_only, s.bearer_only));
    }
    let mut actuel = c.redirections.clone();
    actuel.sort();
    actuel.dedup();
    if actuel != s.redirections {
        e.push(ecart(
            "redirectUris",
            actuel.join(", "),
            s.redirections.join(", "),
        ));
    }
    // Logo : comparé à l'URL d'origine mémorisée (jamais à la data URI stockée, qui ne ressemble pas à l'URL déclarée). Une data URI
    // déclarée telle quelle est écrite sans être comparée.
    let actuel = c.attribut(ATTR_LOGO_SOURCE);
    if let Some(l) = s.logo.as_deref().filter(|l| !l.starts_with("data:")) {
        if actuel != Some(l) {
            e.push(ecart(ATTR_LOGO, actuel.unwrap_or(""), l));
        }
    } else if let (None, Some(attendu)) = (&s.logo, s.icone_sources.first()) {
        // un logo posé à la main dans Keycloak (sans source mémorisée) n'est ni signalé ni écrasé
        let manuel = c.logo_pose && actuel.is_none();
        if !actuel.is_some_and(|a| s.icone_sources.iter().any(|x| x == a)) && !manuel {
            e.push(ecart(ATTR_LOGO, actuel.unwrap_or(""), attendu));
        }
    }
    e
}

/// Écarts de rôles (création, description, attributs, agrégats ajoutés) et suppressions proposées (rôles et agrégats non déclarés).
/// `observes` à `None` : rôles non lus, rien n'est comparé. Les suppressions ne sont proposées que pour un `roles:` explicite (sauf `supprimer_orphelins: false`).
fn comparer_roles(
    observes: Option<&[RoleObserve]>,
    s: &Souhaite,
    client_existe: bool,
) -> (Vec<Ecart>, Vec<(String, Option<String>)>) {
    let (mut ecarts, mut suppressions) = (vec![], vec![]);
    if s.roles.is_empty() && !s.supprimer_roles_orphelins {
        return (ecarts, suppressions);
    }
    let vivants: &[RoleObserve] = if client_existe {
        observes.unwrap_or(&[])
    } else {
        &[]
    };
    if client_existe && observes.is_none() {
        return (ecarts, suppressions);
    }
    for v in &s.roles {
        let champ = |suite: &str| format!("rôle {}{suite}", v.nom);
        let Some(o) = vivants.iter().find(|o| o.nom == v.nom) else {
            let detail = [
                v.description.as_ref().map(|_| "description".to_string()),
                (!v.agreges.is_empty()).then(|| format!("agrège {}", v.agreges.join(", "))),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ; ");
            ecarts.push(ecart(
                &champ(""),
                "absent",
                if detail.is_empty() {
                    "à créer".to_string()
                } else {
                    format!("à créer ({detail})")
                },
            ));
            continue;
        };
        if let Some(d) = &v.description {
            if o.description.as_deref() != Some(d.as_str()) {
                ecarts.push(ecart(
                    &champ(" · description"),
                    o.description.clone().unwrap_or_default(),
                    d,
                ));
            }
        }
        for (k, vals) in &v.attributs {
            if o.attributs.get(k) != Some(vals) {
                ecarts.push(ecart(
                    &champ(&format!(" · attribut {k}")),
                    o.attributs.get(k).map(|a| a.join(", ")).unwrap_or_default(),
                    vals.join(", "),
                ));
            }
        }
        if let Some(actuels) = &o.agreges_meme {
            for a in v.agreges.iter().filter(|a| !actuels.contains(a)) {
                ecarts.push(ecart(
                    &champ(&format!(" · agrège {a}")),
                    "absent",
                    "à ajouter",
                ));
            }
            // retrait d'agrégat : seulement si la déclaration liste ses agrégats du même client (source de vérité)
            if s.supprimer_roles_orphelins && !v.agreges.is_empty() {
                for a in actuels.iter().filter(|a| !v.agreges.contains(a)) {
                    suppressions.push((v.nom.clone(), Some(a.clone())));
                }
            }
        }
    }
    if s.supprimer_roles_orphelins {
        for o in vivants {
            if !s.roles.iter().any(|v| v.nom == o.nom) && !ROLES_RESERVES.contains(&o.nom.as_str())
            {
                suppressions.push((o.nom.clone(), None));
            }
        }
    }
    (ecarts, suppressions)
}

/// Calcule le plan. `declarations` : `(fichier, déclaration)` des seuls clients gérés ; `observes` : clients lus par realm
/// (realm illisible : absent de la table, ses déclarations sont refusées).
pub fn planifier(
    declarations: &[(String, ClientDecl)],
    observes: &BTreeMap<String, Vec<ClientObserve>>,
    protections: &Protections,
    maintenant: DateTime<Utc>,
) -> Plan {
    planifier_avec_icones(
        declarations,
        observes,
        protections,
        maintenant,
        &BTreeMap::new(),
    )
}

/// Comme `planifier`, avec les sources acceptables du logo par défaut de chaque stack (`serveur/stack` → `stack:<dossier>#<empreinte>`,
/// `selfhst:<nom>`, `selfhst:-` si rien n'a été trouvé) : le plan signale un écart « logoUri » quand `deployer.logo.source` n'en fait
/// pas partie.
pub fn planifier_avec_icones(
    declarations: &[(String, ClientDecl)],
    observes: &BTreeMap<String, Vec<ClientObserve>>,
    protections: &Protections,
    maintenant: DateTime<Utc>,
    icones: &BTreeMap<String, Vec<String>>,
) -> Plan {
    let decls = Declarations::new(
        declarations
            .iter()
            .map(|(_, d)| Declare {
                realm: d.realm.clone(),
                id: d.id.clone(),
                client_id: d.client_id.clone(),
                ressource: d.ressource.clone(),
            })
            .collect(),
    );
    let mut lignes = vec![];
    let mut supprimer_lignes: Vec<LignePlan> = vec![];
    for (fichier, d) in declarations {
        let Some(mut voulu) = souhaite_depuis(d, fichier) else {
            continue;
        };
        voulu.icone_sources = voulu
            .stack
            .as_ref()
            .and_then(|s| icones.get(s))
            .cloned()
            .unwrap_or_default();
        let base = |action, raison: Option<String>, ecarts| LignePlan {
            realm: d.realm.clone(),
            client_id: d.client_id.clone(),
            id: d.id.clone(),
            fichier: fichier.clone(),
            action,
            raison,
            ecarts,
            role: None,
            agrege: None,
        };
        let Some(clients) = observes.get(&d.realm) else {
            lignes.push(base(
                Action::Refuse,
                Some("realm non lu : aucun plan sûr".into()),
                vec![],
            ));
            continue;
        };
        let decls_realm = decls.clone().avec_observes(clients);
        let Some(c) = clients.iter().find(|c| c.client_id == d.client_id) else {
            let mut ecarts = comparer(&ClientObserve::default(), &voulu);
            ecarts.extend(comparer_roles(None, &voulu, false).0);
            lignes.push(base(Action::Creer, None, ecarts));
            continue;
        };
        lignes.push(match classify(c, &decls_realm, protections) {
            Classe::Gere(_) => {
                let mut ecarts = comparer(c, &voulu);
                let (e_roles, suppressions) = comparer_roles(c.roles.as_deref(), &voulu, true);
                ecarts.extend(e_roles);
                for (role, agrege) in suppressions {
                    let mut l = base(
                        Action::SupprimerRole,
                        Some(match &agrege {
                            Some(a) => format!("l'agrégat {a} n'est plus déclaré pour le rôle {role}"),
                            None => format!("le rôle {role} n'est plus déclaré : sa suppression retire aussi ses affectations et les agrégats qui l'incluent"),
                        }),
                        vec![],
                    );
                    l.role = Some(role);
                    l.agrege = agrege;
                    supprimer_lignes.push(l);
                }
                let sans_lecture = !voulu.roles.is_empty() && c.roles.is_none();
                if ecarts.is_empty() {
                    base(
                        Action::Conforme,
                        sans_lecture.then(|| "rôles non lus : non comparés".to_string()),
                        vec![],
                    )
                } else {
                    base(Action::MettreAJour, None, ecarts)
                }
            }
            Classe::NonLie => base(
                Action::AdoptionRequise,
                Some("le client existe sans marque deployer.managed : adoption par un administrateur (étape 6)".into()),
                vec![],
            ),
            Classe::Systeme { raison } => base(Action::Refuse, Some(format!("client système : {}", raison.libelle())), vec![]),
            Classe::AExaminer { raison } => base(Action::Refuse, Some(format!("à examiner : {raison}")), vec![]),
        });
    }
    lignes.extend(supprimer_lignes);
    lignes.sort_by(|a, b| {
        (&a.realm, &a.client_id, &a.role, &a.agrege).cmp(&(
            &b.realm,
            &b.client_id,
            &b.role,
            &b.agrege,
        ))
    });
    let canon = serde_json::to_vec(&lignes).unwrap_or_default();
    let empreinte = Sha256::digest(&canon)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Plan {
        lignes,
        empreinte,
        cree_a: maintenant,
        expire_a: maintenant + Duration::minutes(VALIDITE_PLAN_MINUTES),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycloak::{StackFile, ATTR_GERE, ATTR_ID};

    fn decl(yaml: &str) -> Vec<(String, ClientDecl)> {
        StackFile::from_yaml(yaml)
            .unwrap()
            .clients
            .into_iter()
            .map(|c| ("src/a/b/keycloak.yaml".to_string(), c))
            .collect()
    }
    fn observe(client_id: &str, gere: bool) -> ClientObserve {
        let mut c = ClientObserve {
            realm: "R".into(),
            client_id: client_id.into(),
            actif: true,
            ..Default::default()
        };
        if gere {
            c.attributs.insert(ATTR_GERE.into(), "true".into());
            c.attributs.insert(ATTR_ID.into(), client_id.into());
        }
        c
    }
    const Y: &str = "version: 1\nclients:\n  - {id: a, realm: R, client_id: a, profil: web-confidentiel, urls: {racine: 'https://a.x', redirections: [/cb]}}\n";

    #[test]
    fn cree_met_a_jour_et_reconnait_le_conforme() {
        let now = Utc::now();
        let p = Protections::default();
        let vide = BTreeMap::from([("R".to_string(), vec![])]);
        let plan = planifier(&decl(Y), &vide, &p, now);
        assert_eq!(plan.lignes[0].action, Action::Creer);
        assert_eq!(plan.changements(), 1);
        let mut c = observe("a", true);
        let obs = |c: ClientObserve| BTreeMap::from([("R".to_string(), vec![c])]);
        let plan = planifier(&decl(Y), &obs(c.clone()), &p, now);
        assert_eq!(plan.lignes[0].action, Action::MettreAJour);
        assert!(plan.lignes[0]
            .ecarts
            .iter()
            .any(|e| e.champ == "redirectUris" && e.voulu == "https://a.x/cb"));
        c.redirections = vec!["https://a.x/cb".into()];
        let plan = planifier(&decl(Y), &obs(c), &p, now);
        assert_eq!(plan.lignes[0].action, Action::Conforme);
        assert_eq!(plan.changements(), 0);
    }

    #[test]
    fn le_plan_ignore_l_activation_du_compte_de_service() {
        let now = Utc::now();
        let p = Protections::default();
        for (yaml, redirections) in [
            (Y, vec!["https://a.x/cb".to_string()]),
            (
                "version: 1\nclients:\n  - {id: a, realm: R, client_id: a, profil: service}\n",
                vec![],
            ),
        ] {
            for actif in [false, true] {
                let mut c = observe("a", true);
                c.compte_de_service = actif;
                c.redirections = redirections.clone();
                let obs = BTreeMap::from([("R".to_string(), vec![c])]);
                let plan = planifier(&decl(yaml), &obs, &p, now);
                assert_eq!(plan.lignes[0].action, Action::Conforme);
                assert!(plan.lignes[0]
                    .ecarts
                    .iter()
                    .all(|e| e.champ != "serviceAccountsEnabled"));
            }
        }
    }

    #[test]
    fn adoption_systeme_realm_illisible_et_observe_ne_donnent_aucune_ecriture() {
        let now = Utc::now();
        let p = Protections::default();
        let o = BTreeMap::from([(
            "R".to_string(),
            vec![observe("a", false), observe("account", false)],
        )]);
        assert_eq!(
            planifier(&decl(Y), &o, &p, now).lignes[0].action,
            Action::AdoptionRequise
        );
        let sys = Y
            .replace("client_id: a,", "client_id: account,")
            .replace("id: a,", "id: s,");
        let l = &planifier(&decl(&sys), &o, &p, now).lignes[0];
        assert_eq!(l.action, Action::Refuse);
        assert!(l.raison.as_deref().unwrap().contains("système"));
        assert_eq!(
            planifier(&decl(Y), &BTreeMap::new(), &p, now).lignes[0].action,
            Action::Refuse
        );
        let obs = "version: 1\nclients:\n  - {id: a, realm: R, client_id: a, mode: observe}\n";
        assert!(planifier(&decl(obs), &o, &p, now).lignes.is_empty());
    }

    #[test]
    fn empreinte_stable_sensible_et_expiration() {
        let now = Utc::now();
        let p = Protections::default();
        let vide = BTreeMap::from([("R".to_string(), vec![])]);
        let a = planifier(&decl(Y), &vide, &p, now);
        let b = planifier(&decl(Y), &vide, &p, now + Duration::minutes(3));
        assert_eq!(a.empreinte, b.empreinte, "indépendante de l'heure");
        let autre = planifier(&decl(&Y.replace("/cb", "/cb2")), &vide, &p, now);
        assert_ne!(a.empreinte, autre.empreinte);
        assert!(!a.expire(now + Duration::minutes(14)) && a.expire(now + Duration::minutes(15)));
    }

    fn obs_roles(roles: Vec<RoleObserve>) -> BTreeMap<String, Vec<ClientObserve>> {
        let mut c = observe("a", true);
        c.roles = Some(roles);
        BTreeMap::from([("R".to_string(), vec![c])])
    }
    fn ro(nom: &str, desc: Option<&str>, agr: Option<Vec<&str>>) -> RoleObserve {
        RoleObserve {
            nom: nom.into(),
            description: desc.map(String::from),
            agreges_meme: agr.map(|a| a.into_iter().map(String::from).collect()),
            attributs: BTreeMap::new(),
        }
    }
    const R: &str = "version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    profil: web-confidentiel\n    urls: {racine: 'https://a.x', redirections: [/cb]}\n    roles:\n      client:\n        - viewer\n        - nom: admin\n          description: Administre\n          agrege: [viewer, { realm: offline_access }]\n";

    fn conforme_hors_roles(mut c: ClientObserve) -> ClientObserve {
        c.redirections = vec!["https://a.x/cb".into()];
        c
    }

    #[test]
    fn un_role_declare_absent_est_cree_avec_son_detail_sans_rien_supprimer() {
        let (p, now) = (Protections::default(), Utc::now());
        let mut obs = obs_roles(vec![ro("autre", None, Some(vec![]))]);
        obs.get_mut("R").unwrap()[0] = conforme_hors_roles(obs["R"][0].clone());
        let plan = planifier(
            &decl(&R.replace(
                "    roles:\n",
                "    roles:\n      supprimer_orphelins: false\n",
            )),
            &obs,
            &p,
            now,
        );
        // `supprimer_orphelins: false` : jamais de ligne de suppression, même pour un rôle non déclaré
        assert_eq!(plan.lignes.len(), 1);
        let l = &plan.lignes[0];
        assert_eq!(l.action, Action::MettreAJour);
        let champs: Vec<&str> = l.ecarts.iter().map(|e| e.champ.as_str()).collect();
        assert_eq!(champs, vec!["rôle viewer", "rôle admin"]);
        assert!(
            l.ecarts[1].voulu.contains("description")
                && l.ecarts[1].voulu.contains("agrège viewer")
        );
        // l'agrégat vers un rôle de realm est documentaire : jamais comparé
        assert!(!l.ecarts.iter().any(|e| e.voulu.contains("offline_access")));
    }

    #[test]
    fn mise_a_jour_de_description_et_ajout_d_agregat_puis_conforme() {
        let (p, now) = (Protections::default(), Utc::now());
        let mut o = obs_roles(vec![
            ro("viewer", None, Some(vec![])),
            ro("admin", Some("Ancienne"), Some(vec![])),
        ]);
        o.get_mut("R").unwrap()[0] = conforme_hors_roles(o["R"][0].clone());
        let plan = planifier(&decl(R), &o, &p, now);
        let champs: Vec<&str> = plan.lignes[0]
            .ecarts
            .iter()
            .map(|e| e.champ.as_str())
            .collect();
        assert_eq!(
            champs,
            vec!["rôle admin · description", "rôle admin · agrège viewer"]
        );
        // rien à faire quand tout correspond (idempotent)
        let mut ok = obs_roles(vec![
            ro("viewer", None, Some(vec![])),
            ro("admin", Some("Administre"), Some(vec!["viewer"])),
        ]);
        ok.get_mut("R").unwrap()[0] = conforme_hors_roles(ok["R"][0].clone());
        assert_eq!(
            planifier(&decl(R), &ok, &p, now).lignes[0].action,
            Action::Conforme
        );
    }

    #[test]
    fn la_suppression_d_un_role_est_opt_in_dediee_et_jamais_pour_un_role_reserve() {
        let (p, now) = (Protections::default(), Utc::now());
        let avec = R.replace(
            "    roles:\n",
            "    roles:\n      supprimer_orphelins: true\n",
        );
        let mut o = obs_roles(vec![
            ro("viewer", None, Some(vec![])),
            ro("admin", Some("Administre"), Some(vec!["viewer", "extra"])),
            ro("ancien", None, Some(vec![])),
            ro("uma_protection", None, Some(vec![])),
        ]);
        o.get_mut("R").unwrap()[0] = conforme_hors_roles(o["R"][0].clone());
        let plan = planifier(&decl(&avec), &o, &p, now);
        let dels: Vec<&LignePlan> = plan
            .lignes
            .iter()
            .filter(|l| l.action == Action::SupprimerRole)
            .collect();
        let cles: Vec<String> = dels.iter().map(|l| l.cle()).collect();
        assert_eq!(cles, vec!["R/a#role:admin#agrege:extra", "R/a#role:ancien"]);
        assert_eq!(dels[1].confirmation().as_deref(), Some("ancien"));
        assert_eq!(dels[0].confirmation().as_deref(), Some("admin/extra"));
        // le client lui-même n'a aucun écart : sa ligne reste conforme (les suppressions sont à part)
        assert_eq!(plan.lignes[0].action, Action::Conforme);
        assert_eq!(plan.changements(), 0);
    }

    #[test]
    fn sans_roles_declare_rien_n_est_compare_ni_supprime() {
        let sans = "version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    profil: web-confidentiel\n    urls: {racine: 'https://a.x', redirections: [/cb]}\n";
        let (p, now) = (Protections::default(), Utc::now());
        let mut o = obs_roles(vec![ro("quelconque", None, Some(vec![]))]);
        o.get_mut("R").unwrap()[0] = conforme_hors_roles(o["R"][0].clone());
        let plan = planifier(&decl(sans), &o, &p, now);
        assert_eq!(plan.lignes.len(), 1);
        assert_eq!(plan.lignes[0].action, Action::Conforme);
    }

    #[test]
    fn jamais_de_role_pour_un_client_integre_et_roles_non_lus_non_compares() {
        let d = decl("version: 1\nclients:\n  - id: b\n    realm: R\n    client_id: broker\n    profil: service\n    roles:\n      supprimer_orphelins: true\n      client: [x]\n");
        let s = souhaite(&d[0].1).unwrap();
        assert!(s.roles.is_empty() && !s.roles_geres && !s.supprimer_roles_orphelins);
        // rôles non lus : aucune comparaison ni suppression, dit dans la raison
        let (p, now) = (Protections::default(), Utc::now());
        let mut c = conforme_hors_roles(observe("a", true));
        c.roles = None;
        let plan = planifier(
            &decl(R),
            &BTreeMap::from([("R".to_string(), vec![c])]),
            &p,
            now,
        );
        assert_eq!(plan.lignes[0].action, Action::Conforme);
        assert_eq!(
            plan.lignes[0].raison.as_deref(),
            Some("rôles non lus : non comparés")
        );
        // à la création : tous les rôles sont à créer avec le client
        let vide = BTreeMap::from([("R".to_string(), vec![])]);
        let plan = planifier(&decl(R), &vide, &p, now);
        assert_eq!(plan.lignes[0].action, Action::Creer);
        assert_eq!(
            plan.lignes[0]
                .ecarts
                .iter()
                .filter(|e| e.champ.starts_with("rôle "))
                .count(),
            2
        );
    }

    #[test]
    fn le_logo_est_compare_a_l_url_d_origine_memorisee() {
        let y = "version: 1\nclients:\n  - {id: a, realm: R, client_id: a, profil: web-confidentiel, urls: {racine: 'https://a.x', redirections: [/cb]}, representation: {attributes: {logoUri: 'https://a.x/l.png'}}}\n";
        let (now, p) = (Utc::now(), Protections::default());
        let mut c = observe("a", true);
        c.redirections = vec!["https://a.x/cb".into()];
        let obs = |c: ClientObserve| BTreeMap::from([("R".to_string(), vec![c])]);
        let plan = planifier(&decl(y), &obs(c.clone()), &p, now);
        assert_eq!(plan.lignes[0].action, Action::MettreAJour);
        assert_eq!(plan.lignes[0].ecarts[0].champ, "logoUri");
        // data URI en base, source mémorisée identique : aucun écart perpétuel
        c.attributs
            .insert(ATTR_LOGO_SOURCE.into(), "https://a.x/l.png".into());
        let plan = planifier(&decl(y), &obs(c), &p, now);
        assert_eq!(plan.lignes[0].action, Action::Conforme);
    }

    #[test]
    fn l_icone_de_stack_est_un_ecart_sauf_logo_manuel() {
        let y = "version: 1\nclients:\n  - {id: a, realm: R, client_id: a, ressource: data2/app, profil: web-confidentiel, urls: {racine: 'https://a.x', redirections: [/cb]}}\n";
        let (now, p) = (Utc::now(), Protections::default());
        let icones = BTreeMap::from([(
            "data2/app".to_string(),
            vec!["stack:data2/app#ab".to_string()],
        )]);
        let mut c = observe("a", true);
        c.redirections = vec!["https://a.x/cb".into()];
        let plan = |c: &ClientObserve| {
            let o = BTreeMap::from([("R".to_string(), vec![c.clone()])]);
            planifier_avec_icones(&decl(y), &o, &p, now, &icones)
        };
        let l = &plan(&c).lignes[0];
        assert_eq!(l.action, Action::MettreAJour);
        assert_eq!(
            (l.ecarts[0].champ.as_str(), l.ecarts[0].voulu.as_str()),
            ("logoUri", "stack:data2/app#ab")
        );
        c.attributs
            .insert(ATTR_LOGO_SOURCE.into(), "stack:data2/app#cd".into());
        assert_eq!(
            plan(&c).lignes[0].action,
            Action::MettreAJour,
            "empreinte changée"
        );
        c.attributs
            .insert(ATTR_LOGO_SOURCE.into(), "stack:data2/app#ab".into());
        assert_eq!(plan(&c).lignes[0].action, Action::Conforme);
        c.attributs.remove(ATTR_LOGO_SOURCE);
        c.logo_pose = true;
        assert_eq!(
            plan(&c).lignes[0].action,
            Action::Conforme,
            "logo manuel intact"
        );
    }

    #[test]
    fn repli_selfhst_accepte_tout_candidat_ou_l_absence_memorisee() {
        let y = "version: 1\nclients:\n  - {id: a, realm: R, client_id: a, ressource: data2/app, profil: web-confidentiel, urls: {racine: 'https://a.x', redirections: [/cb]}}\n";
        let (now, p) = (Utc::now(), Protections::default());
        let src = ["selfhst:paperless-ngx", "selfhst:paperless", "selfhst:-"]
            .map(String::from)
            .to_vec();
        let icones = BTreeMap::from([("data2/app".to_string(), src)]);
        let mut c = observe("a", true);
        c.redirections = vec!["https://a.x/cb".into()];
        let plan = |c: &ClientObserve| {
            let o = BTreeMap::from([("R".to_string(), vec![c.clone()])]);
            planifier_avec_icones(&decl(y), &o, &p, now, &icones)
        };
        assert_eq!(plan(&c).lignes[0].ecarts[0].voulu, "selfhst:paperless-ngx");
        for ok in ["selfhst:paperless", "selfhst:-"] {
            c.attributs.insert(ATTR_LOGO_SOURCE.into(), ok.into());
            assert_eq!(plan(&c).lignes[0].action, Action::Conforme, "{ok}");
        }
        c.attributs
            .insert(ATTR_LOGO_SOURCE.into(), "selfhst:autre".into());
        assert_eq!(plan(&c).lignes[0].action, Action::MettreAJour);
    }

    #[test]
    fn la_stack_d_un_client_sans_ressource_est_le_dossier_de_son_fichier() {
        // régression : le client Immich n'a ni `ressource` ni `injection`, son icône n'était donc jamais cherchée
        let y = "version: 1\nclients:\n  - {id: a, realm: R, client_id: a, profil: web-confidentiel, urls: {racine: 'https://a.x', redirections: [/cb]}}\n";
        let d = decl(y);
        assert_eq!(souhaite(&d[0].1).unwrap().stack, None);
        let s = souhaite_depuis(&d[0].1, "src/data2/immich/keycloak.yaml").unwrap();
        assert_eq!(s.stack.as_deref(), Some("data2/immich"));
        assert_eq!(
            souhaite_depuis(&d[0].1, "keycloak.yaml").unwrap().stack,
            None
        );
        let (now, p) = (Utc::now(), Protections::default());
        let icones = BTreeMap::from([(
            "data2/immich".to_string(),
            vec!["selfhst:immich".to_string()],
        )]);
        let mut c = observe("a", true);
        c.redirections = vec!["https://a.x/cb".into()];
        let o = BTreeMap::from([("R".to_string(), vec![c])]);
        let plan = planifier_avec_icones(
            &[("src/data2/immich/keycloak.yaml".into(), d[0].1.clone())],
            &o,
            &p,
            now,
            &icones,
        );
        assert_eq!(plan.lignes[0].ecarts[0].voulu, "selfhst:immich");
    }
}
