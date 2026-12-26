//! Inventaire et liaison Keycloak (étapes 1 et 2) avec un faux Keycloak : classification de bout en bout, aucun appel hors lecture,
//! aucun secret dans les sorties.

use async_trait::async_trait;
use deployer_application::keycloak::*;
use deployer_application::{AppError, InfraRepo, SystemClock};
use deployer_domain::keycloak::*;
use deployer_domain::{Catalog, NetworkDiagram, Node};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

struct Repo(Vec<&'static str>);
#[async_trait]
impl InfraRepo for Repo {
    async fn catalog(&self) -> Result<Catalog, AppError> {
        let nodes: BTreeMap<String, Node> = self
            .0
            .iter()
            .map(|p| {
                (
                    p.to_string(),
                    Node {
                        path: p.to_string(),
                        server: p.split('/').next().unwrap().into(),
                        has_compose: true,
                        own_services: BTreeSet::new(),
                        all_services: BTreeSet::new(),
                        link: None,
                    },
                )
            })
            .collect();
        Ok(Catalog {
            nodes,
            revision: None,
        })
    }
    async fn diagram(&self) -> Result<NetworkDiagram, AppError> {
        unreachable!()
    }
}

const CENTRAL: &str = "version: 1\nbase_url: https://auth.silvain.eu\nrealms:\n  - nom: Silvain.Eu\n  - nom: riftbound\nsysteme: [authentik-*]\n";
const STACK: &str = "version: 1\nclients:\n  - id: dozzle\n    realm: Silvain.Eu\n    client_id: dozzle\n    profil: web-confidentiel\n    injection:\n      - ressource: data2/dozzle\n        variables: { DOZZLE_SECRET: secret }\n";

fn client(realm: &str, client_id: &str) -> ClientObserve {
    ClientObserve {
        realm: realm.into(),
        uuid: format!("u-{client_id}"),
        client_id: client_id.into(),
        actif: true,
        protocole: "openid-connect".into(),
        ..Default::default()
    }
}

struct Env {
    service: KeycloakService,
    kc: Arc<FakeKeycloak>,
    config: Arc<FakeConfigSource>,
}

impl Env {
    /// Ajoute des `keycloak.yaml` de stack au dépôt simulé.
    fn service_config_stacks(&self, fichiers: Vec<(&str, &str)>) {
        for (f, t) in fichiers {
            self.config.0.lock().unwrap().stacks.push(StackDeclaration {
                fichier: f.into(),
                contenu: StackFile::from_yaml(t).unwrap(),
            });
        }
    }
}

fn env(mode: Mode) -> Env {
    let mut dozzle = client("Silvain.Eu", "dozzle");
    dozzle.attributs.insert(ATTR_GERE.into(), "true".into());
    dozzle.attributs.insert(ATTR_ID.into(), "dozzle".into());
    let mut orphelin = client("Silvain.Eu", "orphelin");
    orphelin.attributs.insert(ATTR_GERE.into(), "true".into());
    orphelin.attributs.insert(ATTR_ID.into(), "orphelin".into());
    let kc = Arc::new(FakeKeycloak::avec(
        "Silvain.Eu",
        vec![
            client("Silvain.Eu", "account"),
            client("Silvain.Eu", "deployer-acces"),
            client("Silvain.Eu", "deployer"),
            client("Silvain.Eu", "authentik-prod"),
            client("Silvain.Eu", "bield"),
            dozzle,
            orphelin,
        ],
    ));
    kc.definir(
        "riftbound",
        Err(KeycloakError::Injoignable("connexion refusée".into())),
    );
    let config = Arc::new(
        FakeConfigSource::new(KeycloakConfig {
            central: Some(CentralConfig::from_yaml(CENTRAL).unwrap()),
            stacks: vec![StackDeclaration {
                fichier: "src/data2/dozzle/keycloak.yaml".into(),
                contenu: StackFile::from_yaml(STACK).unwrap(),
            }],
            problemes: vec![],
        })
        .avec_fichier("src/data2/dozzle/keycloak.yaml", STACK)
        .avec_fichier(
            "src/project/vide/keycloak.yaml",
            "version: 1\nclients: []\n",
        ),
    );
    let service = KeycloakService::new(
        mode,
        kc.clone(),
        config.clone(),
        Arc::new(Repo(vec!["project/bield", "project/vide", "data2/dozzle"])),
        Arc::new(SystemClock),
        vec![],
    );
    Env {
        service,
        kc,
        config,
    }
}

fn classe(inv: &Inventaire, realm: &str, id: &str) -> String {
    let r = inv.realms.iter().find(|r| r.realm == realm).unwrap();
    r.clients
        .iter()
        .find(|c| c.client.client_id == id)
        .unwrap()
        .classe
        .nom()
        .into()
}

#[tokio::test]
async fn inventaire_classe_chaque_client_et_rapporte_un_realm_illisible() {
    let e = env(Mode::Lecture);
    let inv = e.service.inventaire().await.unwrap();
    for (id, attendu) in [
        ("account", "systeme"),
        ("deployer-acces", "systeme"),
        ("deployer", "systeme"),
        ("authentik-prod", "systeme"),
        ("bield", "non_lie"),
        ("dozzle", "gere"),
        ("orphelin", "a_examiner"),
    ] {
        assert_eq!(classe(&inv, "Silvain.Eu", id), attendu, "{id}");
    }
    let rift = inv.realms.iter().find(|r| r.realm == "riftbound").unwrap();
    assert!(rift.erreur.as_deref().unwrap().contains("injoignable"));
    assert!(rift.clients.is_empty());
    // la ressource d'un client géré vient de sa déclaration
    let d = inv.realms[0]
        .clients
        .iter()
        .find(|c| c.client.client_id == "dozzle")
        .unwrap();
    assert_eq!(d.ressource.as_deref(), Some("data2/dozzle"));
    assert_eq!(e.kc.appels(), vec!["lire Silvain.Eu", "lire riftbound"]);
    assert!(e.service.dernier().is_some());
}

#[tokio::test]
async fn mode_off_n_appelle_pas_keycloak() {
    let e = env(Mode::Off);
    assert_eq!(
        e.service.inventaire().await.unwrap_err(),
        LienError::ModeOff
    );
    assert_eq!(
        e.service
            .preparer_lien("Silvain.Eu", "bield", "project/bield")
            .await
            .unwrap_err(),
        LienError::ModeOff
    );
    assert!(e.kc.appels().is_empty());
}

#[tokio::test]
async fn preparer_un_lien_ne_modifie_rien_et_donne_le_changement_du_depot() {
    let e = env(Mode::Lecture);
    let p = e
        .service
        .preparer_lien("Silvain.Eu", "bield", "project/bield")
        .await
        .unwrap();
    assert_eq!(p.fichier, "src/project/bield/keycloak.yaml");
    assert!(p.nouveau && p.id == "bield");
    assert!(p.contenu.contains("mode: observe") && p.contenu.contains("clients:\n  - id: bield"));
    assert!(p.diff.contains("+  - id: bield"));
    // le texte produit est relu par le deployer lui-même et déclare bien le client
    let f = StackFile::from_yaml(&p.contenu).unwrap();
    assert!(f.clients[0].observe() && f.clients[0].profil.is_none());
    // fichier existant (liste vide) : l'entrée est ajoutée, le reste conservé
    let q = e
        .service
        .preparer_lien("Silvain.Eu", "bield", "project/vide")
        .await
        .unwrap();
    assert!(!q.nouveau && q.fichier == "src/project/vide/keycloak.yaml");
    assert_eq!(StackFile::from_yaml(&q.contenu).unwrap().clients.len(), 1);
    // lecture seule : un seul appel à Keycloak par préparation, rien d'autre
    assert!(e.kc.appels().iter().all(|a| a.starts_with("lire ")));
}

#[tokio::test]
async fn un_client_declare_en_observe_est_lie_par_le_depot() {
    let e = env(Mode::Lecture);
    let observe = "version: 1\nclients:\n  - {id: bield, realm: Silvain.Eu, client_id: bield, mode: observe}\n";
    e.service_config_stacks(vec![("src/project/bield/keycloak.yaml", observe)]);
    let inv = e.service.inventaire().await.unwrap();
    let b = inv.realms[0]
        .clients
        .iter()
        .find(|c| c.client.client_id == "bield")
        .unwrap();
    assert_eq!(
        b.classe.nom(),
        "non_lie",
        "la classe reste la fonction pure"
    );
    assert_eq!(b.ressource.as_deref(), Some("project/bield"));
    let (liens, _, _) = e.service.liens().await;
    let l = liens.iter().find(|l| l.client_id == "bield").unwrap();
    assert!(l.observe && l.fichier == "src/project/bield/keycloak.yaml");
    // déjà déclaré : pas de seconde déclaration
    assert!(matches!(
        e.service
            .preparer_lien("Silvain.Eu", "bield", "project/bield")
            .await
            .unwrap_err(),
        LienError::DejaDeclare(_)
    ));
}

#[tokio::test]
async fn preparer_refuse_systeme_gere_a_examiner_et_entrees_inconnues() {
    let e = env(Mode::Ecriture);
    let l = |r: &'static str, c: &'static str, res: &'static str| {
        let s = &e.service;
        async move { s.preparer_lien(r, c, res).await.unwrap_err() }
    };
    for sys in ["account", "deployer-acces", "deployer", "authentik-prod"] {
        let err = l("Silvain.Eu", sys, "project/bield").await;
        assert!(matches!(err, LienError::Systeme(_)), "{sys}");
        assert_eq!((err.code(), err.status()), ("systeme_protege", 403));
    }
    assert_eq!(
        l("Silvain.Eu", "dozzle", "project/bield").await,
        // déjà déclaré dans le dépôt : refusé avant même de relire Keycloak
        LienError::DejaDeclare("src/data2/dozzle/keycloak.yaml".into())
    );
    assert!(matches!(
        l("Silvain.Eu", "orphelin", "project/bield").await,
        LienError::AExaminer(_)
    ));
    for res in ["project/inconnue", "../x", "project/bield/../.."] {
        assert!(
            matches!(
                l("Silvain.Eu", "bield", res).await,
                LienError::RessourceInconnue(_)
            ),
            "{res}"
        );
    }
    assert!(matches!(
        l("Silvain.Eu", "absent", "project/bield").await,
        LienError::ClientIntrouvable(_)
    ));
    assert!(matches!(
        l("master", "account", "project/bield").await,
        LienError::RealmNonCouvert(_)
    ));
    assert!(matches!(
        l("../x", "bield", "project/bield").await,
        LienError::RealmNonCouvert(_)
    ));
}

#[tokio::test]
async fn fichier_central_absent_ne_couvre_aucun_realm() {
    let kc = Arc::new(FakeKeycloak::default());
    let service = KeycloakService::new(
        Mode::Lecture,
        kc.clone(),
        Arc::new(FakeConfigSource::new(KeycloakConfig {
            problemes: vec!["absent".into()],
            ..Default::default()
        })),
        Arc::new(Repo(vec![])),
        Arc::new(SystemClock),
        vec![],
    );
    let inv = service.inventaire().await.unwrap();
    assert!(inv.realms.is_empty() && inv.problemes.len() == 2);
    assert!(kc.appels().is_empty());
}

#[tokio::test]
async fn le_plan_ne_calcule_que_sans_ecrire_et_refuse_un_depot_invalide() {
    let e = env(Mode::Lecture);
    // le dépôt simulé : dozzle (géré, URLs absentes -> invalide pour un profil web)
    let err = e.service.planifier().await.unwrap_err();
    assert_eq!(err.code(), "configuration_invalide");
    assert!(err.to_string().contains("urls"), "{err}");
    // un dépôt valide : un client géré existant (attribut présent) à mettre à jour
    let propre = "version: 1\nclients:\n  - {id: dozzle, realm: Silvain.Eu, client_id: dozzle, profil: web-confidentiel, urls: {racine: 'https://d.silvain.eu', redirections: [/cb]}}\n";
    e.config.0.lock().unwrap().stacks[0].contenu = StackFile::from_yaml(propre).unwrap();
    let plan = e.service.planifier().await.unwrap();
    assert_eq!(plan.lignes.len(), 1);
    assert_eq!(
        plan.lignes[0].action,
        deployer_domain::keycloak::Action::MettreAJour
    );
    assert_eq!(e.service.dernier_plan().unwrap().empreinte, plan.empreinte);
    // lecture seule : seuls des appels « lire »
    assert!(e.kc.appels().iter().all(|a| a.starts_with("lire ")));
    // mode off : refusé
    assert_eq!(
        env(Mode::Off).service.planifier().await.unwrap_err(),
        LienError::ModeOff
    );
}
