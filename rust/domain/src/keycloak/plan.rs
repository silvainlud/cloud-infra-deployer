//! Plan (étape 3) : ce que l'application ferait, **sans rien écrire**. Fonction pure : déclarations du dépôt + clients lus → lignes,
//! empreinte sha-256 du plan canonique (aucun secret n'y entre : seuls des champs de configuration non sensibles sont comparés).
//! L'étape 4 n'appliquera qu'un plan non expiré, une seule fois, dont l'empreinte est inchangée.

use super::classify::{classify, Classe, Declarations, Declare, Protections};
use super::observed::ClientObserve;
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
    pub compte_de_service: bool,
    pub redirections: Vec<String>,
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
        .map(|u| u.racine.trim_end_matches('/').to_string());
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
    Some(Souhaite {
        public: profil == Profil::SpaPublicPkce,
        bearer_only: profil == Profil::Bearer,
        compte_de_service: profil == Profil::Service,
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
    if c.compte_de_service != s.compte_de_service {
        e.push(ecart(
            "serviceAccountsEnabled",
            c.compte_de_service,
            s.compte_de_service,
        ));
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
    e
}

/// Calcule le plan. `declarations` : `(fichier, déclaration)` des seuls clients gérés ; `observes` : clients lus par realm
/// (realm illisible : absent de la table, ses déclarations sont refusées).
pub fn planifier(
    declarations: &[(String, ClientDecl)],
    observes: &BTreeMap<String, Vec<ClientObserve>>,
    protections: &Protections,
    maintenant: DateTime<Utc>,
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
    for (fichier, d) in declarations {
        let Some(voulu) = souhaite(d) else { continue };
        let base = |action, raison: Option<String>, ecarts| LignePlan {
            realm: d.realm.clone(),
            client_id: d.client_id.clone(),
            id: d.id.clone(),
            fichier: fichier.clone(),
            action,
            raison,
            ecarts,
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
            let ecarts = comparer(&ClientObserve::default(), &voulu);
            lignes.push(base(Action::Creer, None, ecarts));
            continue;
        };
        lignes.push(match classify(c, &decls_realm, protections) {
            Classe::Gere(_) => {
                let ecarts = comparer(c, &voulu);
                if ecarts.is_empty() {
                    base(Action::Conforme, None, vec![])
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
    lignes.sort_by(|a, b| (&a.realm, &a.client_id).cmp(&(&b.realm, &b.client_id)));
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
    fn les_roles_documentaires_n_ont_aucun_effet_sur_le_plan() {
        let avec = "version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    profil: service\n    roles_compte_service:\n      - realm: default-roles-r\n      - realm-management/manage-users\n      - broker/read-token\n";
        let sans = "version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    profil: service\n";
        let (p, now) = (Protections::default(), Utc::now());
        let vide = BTreeMap::from([("R".to_string(), vec![])]);
        let (da, ds) = (decl(avec), decl(sans));
        assert_eq!(souhaite(&da[0].1), souhaite(&ds[0].1));
        // plan identique avec ou sans ces entrées, créé comme existant
        assert_eq!(
            planifier(&da, &vide, &p, now),
            planifier(&ds, &vide, &p, now)
        );
        let mut c = observe("a", true);
        c.compte_de_service = true;
        let obs = BTreeMap::from([("R".to_string(), vec![c])]);
        assert_eq!(planifier(&da, &obs, &p, now), planifier(&ds, &obs, &p, now));
        // aucune action supplémentaire : une seule ligne, l'écriture ne porte que le client
        assert_eq!(planifier(&da, &vide, &p, now).lignes.len(), 1);
    }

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
}
