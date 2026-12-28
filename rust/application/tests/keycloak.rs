//! Inventaire et liaison Keycloak (étapes 1 et 2) avec un faux Keycloak : classification de bout en bout, aucun appel hors lecture,
//! aucun secret dans les sorties.

use async_trait::async_trait;
use deployer_application::keycloak::*;
use deployer_application::{
    AppError, InfraRepo, PipelineRegistry, RunService, SystemClock, TaskError,
};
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
    writer: Arc<FakeWriter>,
    audit: Arc<MemAudit>,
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
    let (writer, audit) = (
        Arc::new(FakeWriter::default()),
        Arc::new(MemAudit::default()),
    );
    let service = service.avec_ecriture(writer.clone(), audit.clone());
    Env {
        service,
        kc,
        config,
        writer,
        audit,
    }
}

#[test]
fn preparation_step_up_keycloak_valide_les_entrees_sans_ecriture() {
    let e = env(Mode::Ecriture);
    let runs = RunService::new(
        PipelineRegistry::default().with(Arc::new(KeycloakApplyPipeline {
            service: Arc::new(e.service),
        })),
        Arc::new(deployer_application::deploy::fakes::MemRuns::default()),
        Arc::new(SystemClock),
    );
    let p = serde_json::json!({
        "empreinte": "a".repeat(64),
        "lignes": ["Silvain.Eu/dozzle"],
        "confirmation_forte": true
    });
    assert_eq!(
        runs.preparer_action_step_up("keycloak-application", &p)
            .unwrap(),
        p
    );
    assert!(matches!(
        runs.preparer_action_step_up(
            "keycloak-application",
            &serde_json::json!({"empreinte":"incorrect"})
        ),
        Err(TaskError::Invalid(_))
    ));
    assert!(matches!(
        runs.preparer_action_step_up(
            "keycloak-application",
            &serde_json::json!({"empreinte":"a".repeat(64),"lignes":[42]})
        ),
        Err(TaskError::Invalid(_))
    ));
    assert!(e.writer.appels().is_empty());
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
    // lecture seule : des lectures (liste, détail), rien d'autre
    assert!(e
        .kc
        .appels()
        .iter()
        .all(|a| a.starts_with("lire ") || a.starts_with("detail ")));
    // sans lecture détaillée : identité seule, et le rapport le dit
    assert!(p
        .rapport
        .iter()
        .any(|l| l.detail.contains("identité seule")));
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
    *kc.url.lock().unwrap() = Some("https://auth.silvain.eu".into());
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
    // le dépôt simulé : dozzle (géré, sans URL : valide) ; une origine invalide, elle, refuse le plan
    let invalide = "version: 1\nclients:\n  - {id: dozzle, realm: Silvain.Eu, client_id: dozzle, profil: web-confidentiel, urls: {racine: 'https://d.silvain.eu', origines: ['https://d.silvain.eu/x']}}\n";
    e.config.0.lock().unwrap().stacks[0].contenu = StackFile::from_yaml(invalide).unwrap();
    let err = e.service.planifier().await.unwrap_err();
    assert_eq!(err.code(), "configuration_invalide");
    assert!(err.to_string().contains("origines"), "{err}");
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

const GERE: &str = "version: 1\nclients:\n  - {id: dozzle, realm: Silvain.Eu, client_id: dozzle, profil: web-confidentiel, urls: {racine: 'https://d.silvain.eu', redirections: [/cb]}}\n  - {id: nouveau, realm: Silvain.Eu, client_id: nouveau, profil: spa-public-pkce, urls: {racine: 'https://n.silvain.eu', redirections: [/cb]}}\n";

fn prepare(mode: Mode) -> Env {
    let e = env(mode);
    e.config.0.lock().unwrap().stacks[0].contenu = StackFile::from_yaml(GERE).unwrap();
    e
}

#[tokio::test]
async fn la_reconciliation_ignore_l_activation_manuelle_du_compte_de_service() {
    let e = prepare(Mode::Ecriture);
    {
        let mut realms = e.kc.realms.lock().unwrap();
        let clients = realms.get_mut("Silvain.Eu").unwrap().as_mut().unwrap();
        clients
            .iter_mut()
            .find(|c| c.client_id == "dozzle")
            .unwrap()
            .compte_de_service = true;
    }
    let plan = e.service.planifier().await.unwrap();
    let ligne = plan
        .lignes
        .iter()
        .find(|l| l.client_id == "dozzle")
        .unwrap();
    assert_eq!(ligne.action, Action::MettreAJour);
    assert!(ligne.ecarts.iter().any(|e| e.champ == "redirectUris"));
    assert!(ligne
        .ecarts
        .iter()
        .all(|e| e.champ != "serviceAccountsEnabled"));
    e.service
        .appliquer(&plan.empreinte, false, "x", "op")
        .await
        .unwrap();
    assert!(e
        .writer
        .appels()
        .contains(&"mettre_a_jour Silvain.Eu/dozzle".to_string()));
}

#[tokio::test]
async fn l_application_est_refusee_hors_mode_ecriture() {
    let e = prepare(Mode::Lecture);
    let p = e.service.planifier().await.unwrap();
    assert_eq!(
        e.service
            .appliquer(&p.empreinte, false, "x", "op")
            .await
            .unwrap_err(),
        LienError::ModeNonEcriture
    );
    assert!(e.writer.appels().is_empty() && e.audit.0.lock().unwrap().is_empty());
}

#[tokio::test]
async fn un_plan_s_applique_une_fois_avec_audit_chaine() {
    let e = prepare(Mode::Ecriture);
    let p = e.service.planifier().await.unwrap();
    assert_eq!(p.changements(), 2);
    // empreinte inconnue : refus
    assert_eq!(
        e.service
            .appliquer(&"0".repeat(64), false, "x", "op")
            .await
            .unwrap_err(),
        LienError::PlanAbsent
    );
    let faits = e
        .service
        .appliquer(&p.empreinte, false, "ludwig", "op")
        .await
        .unwrap();
    assert_eq!(faits.len(), 2);
    let mut appels = e.writer.appels();
    appels.sort();
    assert_eq!(
        appels,
        vec![
            "creer Silvain.Eu/nouveau",
            "mettre_a_jour Silvain.Eu/dozzle"
        ]
    );
    // audit : début, 2 × (tentative, ok), fin ; chaîne intacte
    let a = e.audit.dernieres(20).unwrap();
    assert_eq!(a.len(), 6);
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
    assert!(a
        .iter()
        .all(|x| x.entree.acteur == "ludwig" && x.entree.plan == p.empreinte));
    // une seule application par plan
    assert_eq!(
        e.service
            .appliquer(&p.empreinte, false, "x", "op")
            .await
            .unwrap_err(),
        LienError::PlanDejaApplique
    );
    assert_eq!(e.writer.appels().len(), 2);
}

#[tokio::test]
async fn un_plan_perime_est_refuse_sans_rien_ecrire() {
    let e = prepare(Mode::Ecriture);
    let p = e.service.planifier().await.unwrap();
    // le dépôt change entre le plan et l'application
    e.config.0.lock().unwrap().stacks[0].contenu =
        StackFile::from_yaml(&GERE.replace("/cb]", "/cb2]")).unwrap();
    assert_eq!(
        e.service
            .appliquer(&p.empreinte, false, "x", "op")
            .await
            .unwrap_err(),
        LienError::PlanPerime
    );
    assert!(e.writer.appels().is_empty());
    assert_ne!(e.service.dernier_plan().unwrap().empreinte, p.empreinte);
}

#[tokio::test]
async fn au_dela_du_seuil_la_confirmation_forte_est_requise() {
    let e = prepare(Mode::Ecriture);
    let mut yaml = String::from("version: 1\nclients:\n");
    for i in 0..11 {
        yaml.push_str(&format!(
            "  - {{id: c{i}, realm: Silvain.Eu, client_id: c{i}, profil: service}}\n"
        ));
    }
    e.config.0.lock().unwrap().stacks[0].contenu = StackFile::from_yaml(&yaml).unwrap();
    let p = e.service.planifier().await.unwrap();
    assert_eq!(p.changements(), 11);
    assert!(matches!(
        e.service
            .appliquer(&p.empreinte, false, "x", "op")
            .await
            .unwrap_err(),
        LienError::ConfirmationRequise { n: 11, seuil: 10 }
    ));
    assert!(e.writer.appels().is_empty());
    assert_eq!(
        e.service
            .appliquer(&p.empreinte, true, "x", "op")
            .await
            .unwrap()
            .len(),
        11
    );
}

#[tokio::test]
async fn un_echec_arrete_l_application_le_journalise_et_ne_consomme_pas_le_plan() {
    let e = prepare(Mode::Ecriture);
    *e.writer.echec_sur.lock().unwrap() = Some("nouveau".into());
    let p = e.service.planifier().await.unwrap();
    let err = e
        .service
        .appliquer(&p.empreinte, false, "x", "op")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ecriture_echouee");
    assert!(err.to_string().contains("nouveau"));
    let a = e.audit.dernieres(20).unwrap();
    assert!(a.iter().any(|x| x.entree.resultat.starts_with("echec")));
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
    // le plan n'est pas marqué appliqué : on peut le reprendre une fois la cause corrigée
    *e.writer.echec_sur.lock().unwrap() = None;
    assert!(e
        .service
        .appliquer(&p.empreinte, false, "x", "op")
        .await
        .is_ok());
}

const AVEC_INJECTION: &str = "version: 1\nclients:\n  - id: dozzle\n    realm: Silvain.Eu\n    client_id: dozzle\n    profil: web-confidentiel\n    urls: {racine: 'https://d.silvain.eu', redirections: [/cb]}\n    injection:\n      - ressources: [data2/dozzle, project/bield]\n        variables: { OIDC_SECRET: secret, OIDC_ISSUER: issuer }\n";

const SECRET_TEST: &str = "SENTINELLE-secret-dozzle";

fn avec_injection(mode: Mode) -> (Env, Arc<FakeCoolifyVariables>) {
    let mut e = env(mode);
    e.config.0.lock().unwrap().stacks[0].contenu = StackFile::from_yaml(AVEC_INJECTION).unwrap();
    let secrets = Arc::new(FakeSecrets::default());
    secrets
        .0
        .lock()
        .unwrap()
        .insert("dozzle".into(), SECRET_TEST.into());
    let coolify = Arc::new(FakeCoolifyVariables::default());
    e.service = e.service.avec_injection(secrets, coolify.clone());
    e.service.delai_reprise = std::time::Duration::ZERO;
    (e, coolify)
}

#[tokio::test]
async fn etat_des_variables_sans_jamais_exposer_de_valeur() {
    let (e, coolify) = avec_injection(Mode::Ecriture);
    let v = e.service.etat_variables().await.unwrap();
    assert_eq!(v.len(), 4);
    assert!(v.iter().all(|l| l.etat == EtatVariable::Absent));
    coolify.valeurs.lock().unwrap().insert(
        ("data2/dozzle".into(), "OIDC_ISSUER".into()),
        ("https://auth.silvain.eu/realms/Silvain.Eu".into(), false),
    );
    coolify.valeurs.lock().unwrap().insert(
        ("data2/dozzle".into(), "OIDC_SECRET".into()),
        ("ancien".into(), true),
    );
    let v = e.service.etat_variables().await.unwrap();
    let etat = |r: &str, n: &str| {
        v.iter()
            .find(|l| l.ressource == r && l.variable == n)
            .unwrap()
            .etat
    };
    assert_eq!(etat("data2/dozzle", "OIDC_ISSUER"), EtatVariable::Ok);
    assert_eq!(etat("data2/dozzle", "OIDC_SECRET"), EtatVariable::Divergent);
    assert_eq!(etat("project/bield", "OIDC_SECRET"), EtatVariable::Absent);
    assert!(!format!("{v:?}{}", serde_json::to_string(&v).unwrap()).contains(SECRET_TEST));
}

#[tokio::test]
async fn l_injection_ecrit_le_manquant_et_ne_journalise_aucune_valeur() {
    let (e, coolify) = avec_injection(Mode::Ecriture);
    let f = e
        .service
        .injecter_variables("ludwig", "operateur-keycloak")
        .await
        .unwrap();
    assert_eq!(f.len(), 4);
    let (secret_ecrit, issuer_ecrit) = {
        let c = coolify.valeurs.lock().unwrap();
        (
            c[&("project/bield".to_string(), "OIDC_SECRET".to_string())].clone(),
            c[&("project/bield".to_string(), "OIDC_ISSUER".to_string())].clone(),
        )
    };
    assert_eq!(secret_ecrit, (SECRET_TEST.to_string(), true));
    assert!(!issuer_ecrit.1);
    assert!(e
        .service
        .etat_variables()
        .await
        .unwrap()
        .iter()
        .all(|l| l.etat == EtatVariable::Ok));
    let audit = format!("{:?}", e.audit.dernieres(50).unwrap());
    assert!(!audit.contains(SECRET_TEST) && audit.contains("injecter_variable"));
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
    // rien à refaire : aucune nouvelle écriture
    let avant = coolify.ecritures.lock().unwrap().len();
    assert!(e
        .service
        .injecter_variables("x", "op")
        .await
        .unwrap()
        .is_empty());
    assert_eq!(coolify.ecritures.lock().unwrap().len(), avant);
}

#[tokio::test]
async fn l_injection_reessaie_trois_fois_puis_s_arrete_et_se_reprend() {
    let (e, coolify) = avec_injection(Mode::Ecriture);
    coolify
        .echecs
        .lock()
        .unwrap()
        .insert("project/bield".into(), 2);
    // 2 échecs puis succès : réussi dans la même tâche
    assert!(e.service.injecter_variables("x", "op").await.is_ok());
    let (e, coolify) = avec_injection(Mode::Ecriture);
    coolify
        .echecs
        .lock()
        .unwrap()
        .insert("project/bield".into(), 3);
    let err = e.service.injecter_variables("x", "op").await.unwrap_err();
    assert_eq!(err.code(), "ecriture_echouee");
    assert!(!err.to_string().contains(SECRET_TEST));
    // ce qui est écrit reste, le reste est divergent/absent, et « Reprendre » relance seulement le manquant
    let manquant = e
        .service
        .etat_variables()
        .await
        .unwrap()
        .iter()
        .filter(|l| l.etat != EtatVariable::Ok)
        .count();
    assert!(manquant > 0 && manquant < 4);
    assert_eq!(
        e.service.injecter_variables("x", "op").await.unwrap().len(),
        manquant
    );
}

#[tokio::test]
async fn l_injection_est_refusee_hors_mode_ecriture_ou_sans_client_gere() {
    let (e, coolify) = avec_injection(Mode::Lecture);
    assert_eq!(
        e.service.injecter_variables("x", "op").await.unwrap_err(),
        LienError::ModeNonEcriture
    );
    assert!(coolify.ecritures.lock().unwrap().is_empty());
    // client déclaré mais pas encore créé dans Keycloak : aucun secret à écrire, refus
    let (e, coolify) = avec_injection(Mode::Ecriture);
    e.kc.definir("Silvain.Eu", Ok(vec![]));
    assert!(e.service.injecter_variables("x", "op").await.is_err());
    assert!(coolify.valeurs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn adoption_et_suppression_exigent_le_mode_ecriture_les_bons_clients_et_sont_auditees() {
    let e = prepare(Mode::Lecture);
    assert_eq!(
        e.service
            .adopter("Silvain.Eu", "bield", "a", "adm")
            .await
            .unwrap_err(),
        LienError::ModeNonEcriture
    );
    assert_eq!(
        e.service
            .supprimer("Silvain.Eu", "orphelin", &conf_ok("orphelin"), "a", "adm")
            .await
            .unwrap_err(),
        LienError::ModeNonEcriture
    );

    let e = prepare(Mode::Ecriture);
    e.config.0.lock().unwrap().stacks[0].contenu = StackFile::from_yaml(
        "version: 1\nclients:\n  - {id: bield, realm: Silvain.Eu, client_id: bield, profil: service}\n  - {id: account, realm: Silvain.Eu, client_id: account, profil: service}\n  - {id: dozzle, realm: Silvain.Eu, client_id: dozzle, profil: web-confidentiel, urls: {racine: 'https://d.silvain.eu', redirections: [/cb]}}\n",
    )
    .unwrap();
    // adoption : un client non lié et non protégé seulement
    assert!(e
        .service
        .adopter("Silvain.Eu", "account", "a", "adm")
        .await
        .unwrap_err()
        .to_string()
        .contains("protégé"));
    assert!(e
        .service
        .adopter("Silvain.Eu", "dozzle", "a", "adm")
        .await
        .unwrap_err()
        .to_string()
        .contains("déjà marqué"));
    assert!(e.writer.appels().is_empty());
    e.service
        .adopter("Silvain.Eu", "bield", "ludwig", "adm")
        .await
        .unwrap();
    assert_eq!(e.writer.appels(), vec!["adopter Silvain.Eu/bield"]);

    // suppression : mauvaise confirmation, client encore déclaré, client non marqué, puis orphelin confirmé
    let mut e = e;
    e.service.delai_suppression = std::time::Duration::ZERO;
    for (id, conf) in [
        ("orphelin", "autre"),
        ("dozzle", "dozzle"),
        ("authentik-prod", "authentik-prod"),
    ] {
        let _ = e
            .service
            .preparer_suppression("Silvain.Eu", id, "a", "adm")
            .await;
        assert!(
            e.service
                .supprimer(
                    "Silvain.Eu",
                    id,
                    &ConfirmationSuppression {
                        client_id: conf.into(),
                        realm: "Silvain.Eu".into(),
                        comprend: true
                    },
                    "a",
                    "adm"
                )
                .await
                .is_err(),
            "{id}"
        );
    }
    assert_eq!(e.writer.appels().len(), 1);
    e.service
        .preparer_suppression("Silvain.Eu", "orphelin", "ludwig", "adm")
        .await
        .unwrap();
    e.service
        .supprimer(
            "Silvain.Eu",
            "orphelin",
            &conf_ok("orphelin"),
            "ludwig",
            "adm",
        )
        .await
        .unwrap();
    assert_eq!(e.writer.appels()[1], "supprimer Silvain.Eu/orphelin");
    let a = e.audit.dernieres(20).unwrap();
    assert_eq!(a.len(), 6);
    assert!(a
        .iter()
        .all(|x| x.entree.acteur == "ludwig" || x.entree.acteur == "a"));
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
}

fn conf_ok(id: &str) -> ConfirmationSuppression {
    ConfirmationSuppression {
        client_id: id.into(),
        realm: "Silvain.Eu".into(),
        comprend: true,
    }
}

#[tokio::test]
async fn la_suppression_exige_une_confirmation_forte_revérifiee_par_le_serveur() {
    let mut e = prepare(Mode::Ecriture);
    e.service.delai_suppression = std::time::Duration::from_secs(3600);
    let code = |r: Result<(), LienError>| r.unwrap_err().code();
    // sans ouverture de l'étape finale
    assert_eq!(
        code(
            e.service
                .supprimer("Silvain.Eu", "orphelin", &conf_ok("orphelin"), "a", "adm")
                .await
        ),
        "confirmation_insuffisante"
    );
    // ouverture : l'impact ne contient aucun secret ; la suppression est trop rapide
    let impact = e
        .service
        .preparer_suppression("Silvain.Eu", "orphelin", "a", "adm")
        .await
        .unwrap();
    assert_eq!(impact.client_id, "orphelin");
    assert_eq!(impact.delai_minimal_s, 3600);
    assert!(!serde_json::to_string(&impact)
        .unwrap()
        .to_lowercase()
        .contains("secret\":\""));
    assert_eq!(
        code(
            e.service
                .supprimer("Silvain.Eu", "orphelin", &conf_ok("orphelin"), "a", "adm")
                .await
        ),
        "confirmation_trop_tot"
    );
    // sans ressaisie du realm, sans case, mauvais client_id : refus avec le bon code
    e.service.delai_suppression = std::time::Duration::ZERO;
    for conf in [
        ConfirmationSuppression {
            realm: "autre".into(),
            ..conf_ok("orphelin")
        },
        ConfirmationSuppression {
            comprend: false,
            ..conf_ok("orphelin")
        },
        conf_ok("orphelinx"),
    ] {
        assert_eq!(
            code(
                e.service
                    .supprimer("Silvain.Eu", "orphelin", &conf, "a", "adm")
                    .await
            ),
            "confirmation_insuffisante"
        );
    }
    assert_eq!(e.writer.appels().len(), 0, "rien n'a été écrit");
    // client système, client lié dans un keycloak.yaml : refusés dès la préparation, avec la marche à suivre
    for id in ["account", "authentik-prod"] {
        let err = e
            .service
            .preparer_suppression("Silvain.Eu", id, "a", "adm")
            .await
            .unwrap_err();
        assert_eq!(err.code(), "suppression_refusee", "{id}");
    }
    // succès, puis l'ouverture est consommée : une seconde suppression exige une nouvelle ouverture
    e.service
        .supprimer("Silvain.Eu", "orphelin", &conf_ok("orphelin"), "a", "adm")
        .await
        .unwrap();
    assert_eq!(e.writer.appels(), vec!["supprimer Silvain.Eu/orphelin"]);
    assert_eq!(
        code(
            e.service
                .supprimer("Silvain.Eu", "orphelin", &conf_ok("orphelin"), "a", "adm")
                .await
        ),
        "confirmation_insuffisante"
    );
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
}

#[tokio::test]
async fn un_client_non_lie_et_non_marque_se_supprime_avec_la_meme_confirmation_forte() {
    let mut e = prepare(Mode::Ecriture);
    e.service.delai_suppression = std::time::Duration::ZERO;
    let code = |r: Result<(), LienError>| r.unwrap_err().code();
    // « bield » : non lié, non marqué deployer.managed (créé à la main)
    e.service
        .preparer_suppression("Silvain.Eu", "bield", "a", "adm")
        .await
        .unwrap();
    assert_eq!(
        code(
            e.service
                .supprimer(
                    "Silvain.Eu",
                    "bield",
                    &ConfirmationSuppression {
                        comprend: false,
                        ..conf_ok("bield")
                    },
                    "a",
                    "adm"
                )
                .await
        ),
        "confirmation_insuffisante"
    );
    // client en brouillon de lien : refusé, à l'ouverture comme à l'exécution
    e.service
        .definir_brouillons(Arc::new(|| vec!["Silvain.Eu/bield".to_string()]));
    assert_eq!(
        e.service
            .preparer_suppression("Silvain.Eu", "bield", "a", "adm")
            .await
            .unwrap_err()
            .code(),
        "suppression_refusee"
    );
    assert_eq!(
        code(
            e.service
                .supprimer("Silvain.Eu", "bield", &conf_ok("bield"), "a", "adm")
                .await
        ),
        "suppression_refusee"
    );
    e.service.definir_brouillons(Arc::new(Vec::new));
    // anti-course : l'identifiant interne a changé entre l'ouverture et l'exécution
    e.service
        .preparer_suppression("Silvain.Eu", "bield", "a", "adm")
        .await
        .unwrap();
    let mut autre = client("Silvain.Eu", "bield");
    autre.uuid = "autre-uuid".into();
    e.kc.definir("Silvain.Eu", Ok(vec![autre]));
    assert_eq!(
        code(
            e.service
                .supprimer("Silvain.Eu", "bield", &conf_ok("bield"), "a", "adm")
                .await
        ),
        "confirmation_insuffisante"
    );
    // realm non couvert : refusé
    assert_eq!(
        e.service
            .preparer_suppression("Inconnu", "bield", "a", "adm")
            .await
            .unwrap_err()
            .code(),
        "realm_non_couvert"
    );
    assert!(e.writer.appels().is_empty());
    // succès avec toutes les confirmations
    let mut vrai = client("Silvain.Eu", "bield");
    vrai.uuid = "autre-uuid".into();
    e.kc.definir("Silvain.Eu", Ok(vec![vrai]));
    e.service
        .preparer_suppression("Silvain.Eu", "bield", "a", "adm")
        .await
        .unwrap();
    e.service
        .supprimer("Silvain.Eu", "bield", &conf_ok("bield"), "a", "adm")
        .await
        .unwrap();
    assert_eq!(e.writer.appels(), vec!["supprimer Silvain.Eu/bield"]);
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
}

async fn motif_secret(svc: &KeycloakService, client: &str) -> (EtatVariable, String) {
    let v = svc.etat_variables().await.unwrap();
    let l = v
        .iter()
        .find(|l| {
            l.client_id == client && l.variable == "OIDC_SECRET" && l.ressource == "data2/dozzle"
        })
        .unwrap();
    assert!(!format!("{v:?}").contains(SECRET_TEST));
    (l.etat, l.motif.clone())
}

#[tokio::test]
async fn le_motif_non_verifiable_dit_pourquoi_et_quoi_faire() {
    // (a) client non géré : jamais lu → adopter
    let (e, coolify) = avec_injection(Mode::Ecriture);
    coolify.valeurs.lock().unwrap().insert(
        ("data2/dozzle".into(), "OIDC_SECRET".into()),
        ("x".into(), true),
    );
    e.kc.definir("Silvain.Eu", Ok(vec![]));
    let (etat, m) = motif_secret(&e.service, "dozzle").await;
    assert_eq!(etat, EtatVariable::NonVerifiable);
    assert!(
        m.contains("client non géré") && m.contains("Adoptez"),
        "{m}"
    );

    // (b) mode lecture : client géré mais le secret n'est pas lu → passer en écriture
    let (e, coolify) = avec_injection(Mode::Lecture);
    coolify.valeurs.lock().unwrap().insert(
        ("data2/dozzle".into(), "OIDC_SECRET".into()),
        ("x".into(), true),
    );
    let (etat, m) = motif_secret(&e.service, "dozzle").await;
    assert_eq!(etat, EtatVariable::NonVerifiable);
    assert!(m.contains("mode lecture") && m.contains("ecriture"), "{m}");

    // (c) droit manage-clients manquant
    let (e, coolify) = avec_injection(Mode::Ecriture);
    coolify.valeurs.lock().unwrap().insert(
        ("data2/dozzle".into(), "OIDC_SECRET".into()),
        ("x".into(), true),
    );
    let secrets = Arc::new(FakeSecrets::default());
    *secrets.1.lock().unwrap() = true;
    let svc = e.service.avec_injection(secrets, coolify.clone());
    let (_, m) = motif_secret(&svc, "dozzle").await;
    assert!(
        m.contains("manage-clients") && m.contains("Silvain.Eu"),
        "{m}"
    );

    // et ce qui manque vraiment reste absent
    let (e, _) = avec_injection(Mode::Ecriture);
    let v = e.service.etat_variables().await.unwrap();
    assert!(v.iter().all(|l| l.etat == EtatVariable::Absent));
}

#[tokio::test]
async fn le_plan_et_son_etat_applique_survivent_a_un_redemarrage() {
    let store = Arc::new(MemPlanStore::default());
    let e = prepare(Mode::Ecriture);
    let service = e.service.avec_persistance(store.clone());
    let p = service.planifier().await.unwrap();
    assert_eq!(store.charger().unwrap().unwrap().0.empreinte, p.empreinte);
    // « redémarrage » : un nouveau service relit le plan ; il peut l'appliquer, une seule fois
    let e2 = prepare(Mode::Ecriture);
    let redemarre = e2.service.avec_persistance(store.clone());
    assert_eq!(redemarre.dernier_plan().unwrap().empreinte, p.empreinte);
    assert!(redemarre
        .appliquer(&p.empreinte, false, "x", "op")
        .await
        .is_ok());
    let e3 = prepare(Mode::Ecriture);
    let encore = e3.service.avec_persistance(store);
    assert_eq!(
        encore
            .appliquer(&p.empreinte, false, "x", "op")
            .await
            .unwrap_err(),
        LienError::PlanDejaApplique
    );
}

#[tokio::test]
async fn le_plafond_journalier_demande_une_confirmation_forte_sans_bloquer() {
    let e = prepare(Mode::Ecriture);
    // 49 écritures réussies dans les dernières 24 h ; le plan en ajoute 2 : 51 > 50
    for i in 0..49 {
        e.audit
            .ajouter(&deployer_domain::keycloak::NouvelleEntree {
                at: chrono::Utc::now() - chrono::Duration::hours(1),
                acteur: "x".into(),
                role: "op".into(),
                action: "mettre_a_jour".into(),
                realm: "R".into(),
                client_id: format!("c{i}"),
                diff_redige: String::new(),
                resultat: "ok".into(),
                plan: String::new(),
                ..Default::default()
            })
            .unwrap();
    }
    let p = e.service.planifier().await.unwrap();
    assert!(matches!(
        e.service
            .appliquer(&p.empreinte, false, "x", "op")
            .await
            .unwrap_err(),
        LienError::PlafondJournalier {
            deja: 49,
            n: 2,
            plafond: 50
        }
    ));
    assert!(e.writer.appels().is_empty());
    // avec la confirmation forte, l'écriture n'est pas bloquée
    assert_eq!(
        e.service
            .appliquer(&p.empreinte, true, "x", "op")
            .await
            .unwrap()
            .len(),
        2
    );
}

#[tokio::test]
async fn la_derive_compte_les_ecarts_sans_remplacer_le_plan_memorise() {
    let e = prepare(Mode::Lecture);
    assert!(e.service.dernier_plan().is_none());
    let d = e.service.derive().await.unwrap();
    assert_eq!(d.len(), 2, "dozzle à mettre à jour, nouveau à créer");
    assert!(
        e.service.dernier_plan().is_none(),
        "aucun plan mémorisé par la simple mesure de dérive"
    );
    assert!(e.writer.appels().is_empty());
}

#[tokio::test]
async fn l_application_selective_n_ecrit_que_les_lignes_cochees_et_audite_le_reste() {
    let e = prepare(Mode::Ecriture);
    let p = e.service.planifier().await.unwrap();
    assert_eq!(p.changements(), 2);
    // ligne inconnue ou vide : 400, rien d'écrit
    for sel in [vec!["Silvain.Eu/fantome".to_string()], vec![]] {
        let err = e
            .service
            .appliquer_selection(&p.empreinte, Some(&sel), false, "x", "op")
            .await
            .unwrap_err();
        assert_eq!(err.code(), "selection_invalide");
        assert_eq!(err.status(), 400);
    }
    assert!(e.writer.appels().is_empty());
    // seule la création est cochée
    let sel = vec!["Silvain.Eu/nouveau".to_string()];
    let faits = e
        .service
        .appliquer_selection(&p.empreinte, Some(&sel), false, "ludwig", "op")
        .await
        .unwrap();
    assert_eq!(faits, vec!["creer Silvain.Eu/nouveau"]);
    assert_eq!(e.writer.appels(), vec!["creer Silvain.Eu/nouveau"]);
    // l'audit garde les lignes choisies ET non choisies
    let audit = e.audit.dernieres(20).unwrap();
    let debut = audit
        .iter()
        .find(|x| x.entree.action == "application" && x.entree.resultat == "tentative")
        .unwrap();
    assert!(
        debut.entree.diff_redige.contains("1 sur 2")
            && debut.entree.diff_redige.contains("Silvain.Eu/nouveau"),
        "{}",
        debut.entree.diff_redige
    );
    assert!(
        debut
            .entree
            .diff_redige
            .contains("non sélectionnées : Silvain.Eu/dozzle"),
        "{}",
        debut.entree.diff_redige
    );
}

#[tokio::test]
async fn apres_une_application_partielle_le_plan_restant_est_disponible() {
    let e = prepare(Mode::Ecriture);
    let p = e.service.planifier().await.unwrap();
    let sel = vec!["Silvain.Eu/dozzle".to_string()];
    e.service
        .appliquer_selection(&p.empreinte, Some(&sel), false, "x", "op")
        .await
        .unwrap();
    // l'ancien plan est consommé, le nouveau (lignes restantes) est mémorisé
    assert_eq!(
        e.service
            .appliquer(&p.empreinte, false, "x", "op")
            .await
            .unwrap_err(),
        LienError::PlanDejaApplique
    );
    // le plan est recalculé et mémorisé (dans la vraie vie, sans la ligne appliquée ; le faux Keycloak ne change pas d'état)
    assert!(e.service.dernier_plan().is_some());
}

#[tokio::test]
async fn les_seuils_comptent_les_lignes_selectionnees() {
    let e = prepare(Mode::Ecriture);
    let mut yaml = String::from("version: 1\nclients:\n");
    for i in 0..11 {
        yaml.push_str(&format!(
            "  - {{id: c{i}, realm: Silvain.Eu, client_id: c{i}, profil: service}}\n"
        ));
    }
    e.config.0.lock().unwrap().stacks[0].contenu = StackFile::from_yaml(&yaml).unwrap();
    let p = e.service.planifier().await.unwrap();
    // 11 lignes dans le plan, mais 3 cochées : sous le seuil de 10, pas de confirmation forte
    let sel: Vec<String> = (0..3).map(|i| format!("Silvain.Eu/c{i}")).collect();
    assert_eq!(
        e.service
            .appliquer_selection(&p.empreinte, Some(&sel), false, "x", "op")
            .await
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn l_injection_selective_n_ecrit_que_les_variables_cochees() {
    let (e, coolify) = avec_injection(Mode::Ecriture);
    assert!(e
        .service
        .injecter_selection("x", "op", Some(&["data2/dozzle:INCONNUE".to_string()]))
        .await
        .unwrap_err()
        .to_string()
        .contains("inconnue"));
    assert!(e
        .service
        .injecter_selection("x", "op", Some(&[]))
        .await
        .is_err());
    assert!(coolify.ecritures.lock().unwrap().is_empty());
    let f = e
        .service
        .injecter_selection("x", "op", Some(&["project/bield:OIDC_ISSUER".to_string()]))
        .await
        .unwrap();
    assert_eq!(f, vec!["project/bield:OIDC_ISSUER"]);
    assert_eq!(coolify.ecritures.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn le_lien_reprend_toute_la_configuration_du_client_sans_aucun_secret() {
    use deployer_domain::keycloak::{DetailClient, Mapper, Origine, Profil, RoleClient};
    let e = env(Mode::Lecture);
    let uuid = client("Silvain.Eu", "bield").uuid;
    e.kc.definir_detail(
        "Silvain.Eu",
        &uuid,
        Ok(DetailClient {
            client: serde_json::json!({
                "id": uuid, "clientId": "bield", "name": "Bield", "protocol": "openid-connect", "publicClient": false,
                "secret": "TRES-SECRET", "registrationAccessToken": "JETON-RAT",
                "rootUrl": "https://bield.silvain.eu", "redirectUris": ["https://bield.silvain.eu/auth/oidc/callback"], "webOrigins": ["+"],
                "standardFlowEnabled": true, "attributes": {"pkce.code.challenge.method": "S256", "access.token.lifespan": "900"},
                "protocolMappers": [{"name": "roles", "protocol": "openid-connect", "protocolMapper": "oidc-usermodel-realm-role-mapper",
                    "config": {"claim.name": "roles", "multivalued": "true", "id.token.claim": "true"}}]
            }),
            roles: vec![RoleClient { nom: "admin".into(), ..Default::default() }],
            non_lus: vec!["scope mappings non lus".into()],
        }),
    );
    let p = e
        .service
        .preparer_lien("Silvain.Eu", "bield", "project/bield")
        .await
        .unwrap();
    let f = StackFile::from_yaml(&p.contenu).unwrap();
    let c = &f.clients[0];
    assert!(c.observe() && c.profil == Some(Profil::WebConfidentiel));
    assert_eq!(c.urls.as_ref().unwrap().racine, "https://bield.silvain.eu");
    assert!(matches!(c.mappers[0], Mapper::RolesRealm(_)));
    assert_eq!(c.roles.as_ref().unwrap().noms(), vec!["admin"]);
    for interdit in ["TRES-SECRET", "JETON-RAT"] {
        assert!(
            !p.contenu.contains(interdit) && !serde_json::to_string(&p).unwrap().contains(interdit)
        );
    }
    assert!(p
        .rapport
        .iter()
        .any(|l| l.origine == Origine::NonRepris && l.detail.contains("scope mappings")));
    assert!(p
        .rapport
        .iter()
        .any(|l| l.section == "profil" && l.origine == Origine::Deduit));
    // détail illisible : repli sur l'identité seule, jamais une entrée invalide
    e.kc.definir_detail(
        "Silvain.Eu",
        &uuid,
        Err(KeycloakError::Refuse("403".into())),
    );
    let q = e
        .service
        .preparer_lien("Silvain.Eu", "bield", "project/bield")
        .await
        .unwrap();
    assert!(StackFile::from_yaml(&q.contenu).unwrap().clients[0]
        .profil
        .is_none());
    assert!(q.rapport[0].detail.contains("impossible"));
}

#[tokio::test]
async fn un_client_qui_redirige_vers_keycloak_est_systeme_et_l_absence_de_l_adresse_est_signalee() {
    let e = env(Mode::Ecriture);
    let mut piege = client("Silvain.Eu", "piege");
    piege.redirections = vec!["https://auth.silvain.eu/realms/x/cb".into()];
    piege.attributs.insert(ATTR_GERE.into(), "true".into());
    piege.attributs.insert(ATTR_ID.into(), "piege".into());
    let mut voisin = client("Silvain.Eu", "voisin");
    voisin.redirections = vec!["https://auth.silvain.eu.evil.com/cb".into()];
    e.kc.definir("Silvain.Eu", Ok(vec![piege, voisin]));
    let inv = e.service.inventaire().await.unwrap();
    let lignes = &inv.realms[0].clients;
    let classe = |id: &str| {
        lignes
            .iter()
            .find(|l| l.client.client_id == id)
            .unwrap()
            .classe
            .nom()
    };
    assert_eq!((classe("piege"), classe("voisin")), ("systeme", "non_lie"));
    // un client système n'est pas liable
    assert!(matches!(
        e.service.preparer_lien("Silvain.Eu", "piege", "project/bield").await.unwrap_err(),
        LienError::Systeme(m) if m.contains("redirige vers Keycloak")
    ));
    assert!(inv
        .problemes
        .iter()
        .all(|p| !p.contains("KEYCLOAK_BASE_URL")));
    // adresse absente : la règle ne s'applique plus et l'inventaire le dit
    *e.kc.url.lock().unwrap() = None;
    let inv = e.service.inventaire().await.unwrap();
    assert!(inv
        .problemes
        .iter()
        .any(|p| p.contains("KEYCLOAK_BASE_URL absente")));
    let l = inv.realms[0]
        .clients
        .iter()
        .find(|l| l.client.client_id == "voisin")
        .unwrap();
    assert_eq!(l.classe.nom(), "non_lie");
}

#[tokio::test]
async fn la_fiche_client_lit_la_configuration_sans_secret_y_compris_pour_un_client_systeme() {
    use deployer_domain::keycloak::{DetailClient, RoleClient};
    let e = env(Mode::Lecture);
    let uuid = client("Silvain.Eu", "bield").uuid;
    e.kc.definir_detail(
        "Silvain.Eu",
        &uuid,
        Ok(DetailClient {
            client: serde_json::json!({
                "id": uuid, "clientId": "bield", "protocol": "openid-connect", "publicClient": false,
                "secret": "TRES-SECRET", "registrationAccessToken": "JETON-RAT",
                "rootUrl": "https://bield.silvain.eu", "redirectUris": ["https://bield.silvain.eu/cb"],
                "attributes": {"client.secret.creation.time": "1", "pkce.code.challenge.method": "S256"}
            }),
            roles: vec![RoleClient { nom: "admin".into(), ..Default::default() }],
            non_lus: vec![],
        }),
    );
    let f = e.service.fiche_client("Silvain.Eu", "bield").await.unwrap();
    assert!(f.lue && f.entree.contains("bield.silvain.eu") && f.entree.contains("admin"));
    for interdit in ["TRES-SECRET", "JETON-RAT"] {
        assert!(!serde_json::to_string(&f).unwrap().contains(interdit));
    }
    // lecture refusée : repli sur l'identité, motif dans le rapport ; aucune écriture n'a eu lieu
    e.kc.definir_detail(
        "Silvain.Eu",
        &uuid,
        Err(KeycloakError::Refuse("403".into())),
    );
    let g = e.service.fiche_client("Silvain.Eu", "bield").await.unwrap();
    assert!(!g.lue && g.rapport[0].detail.contains("impossible"));
    assert!(e
        .kc
        .appels()
        .iter()
        .all(|a| a.starts_with("lire ") || a.starts_with("detail ")));
    // inexistant et realm non couvert
    assert!(matches!(
        e.service.fiche_client("Silvain.Eu", "absent").await,
        Err(LienError::ClientIntrouvable(_))
    ));
    assert!(matches!(
        e.service.fiche_client("inconnu", "bield").await,
        Err(LienError::RealmNonCouvert(_))
    ));
}

// ── Synchronisation des rôles définis par le client ─────────────────────────────────────────────────────────────────────────────────

const ROLES_YAML: &str = "version: 1\nclients:\n  - id: dozzle\n    realm: Silvain.Eu\n    client_id: dozzle\n    profil: web-confidentiel\n    urls: {racine: 'https://d.silvain.eu', redirections: [/cb]}\n    roles:\n      supprimer_orphelins: true\n      client:\n        - viewer\n        - nom: admin\n          description: Administre\n          agrege: [viewer]\n";

fn role_lu(
    nom: &str,
    description: Option<&str>,
    composites: Option<Vec<RoleAgrege>>,
) -> RoleClient {
    RoleClient {
        nom: nom.into(),
        composite: composites.as_ref().is_some_and(|c| !c.is_empty()),
        description: description.map(String::from),
        composites,
        ..Default::default()
    }
}

/// Dozzle conforme (redirections alignées) avec les rôles vivants donnés.
fn env_roles(mode: Mode, vivants: Vec<RoleClient>) -> Env {
    let e = env(mode);
    e.config.0.lock().unwrap().stacks[0].contenu = StackFile::from_yaml(ROLES_YAML).unwrap();
    {
        let mut realms = e.kc.realms.lock().unwrap();
        let clients = realms.get_mut("Silvain.Eu").unwrap().as_mut().unwrap();
        clients
            .iter_mut()
            .find(|c| c.client_id == "dozzle")
            .unwrap()
            .redirections = vec!["https://d.silvain.eu/cb".into()];
    }
    e.kc.definir_detail(
        "Silvain.Eu",
        "u-dozzle",
        Ok(DetailClient {
            client: serde_json::json!({}),
            roles: vivants,
            non_lus: vec![],
        }),
    );
    e
}

fn vivants_a_nettoyer() -> Vec<RoleClient> {
    vec![
        role_lu("viewer", None, None),
        role_lu(
            "admin",
            Some("Administre"),
            Some(vec![
                RoleAgrege::Meme("viewer".into()),
                RoleAgrege::Meme("extra".into()),
            ]),
        ),
        role_lu("extra", None, None),
        role_lu("ancien", Some("à retirer"), None),
        role_lu("uma_protection", None, None),
    ]
}

#[tokio::test]
async fn le_plan_propose_creation_et_suppressions_de_roles_sans_les_appliquer_par_defaut() {
    let e = env_roles(Mode::Ecriture, vec![role_lu("viewer", None, None)]);
    let p = e.service.planifier().await.unwrap();
    let l = p.lignes.iter().find(|l| l.client_id == "dozzle").unwrap();
    assert_eq!(l.action, Action::MettreAJour);
    assert!(l
        .ecarts
        .iter()
        .any(|e| e.champ == "rôle admin" && e.voulu.contains("à créer")));
    // l'application ordinaire écrit le client (et ses rôles à la création/mise à jour), jamais une suppression
    let faits = e
        .service
        .appliquer(&p.empreinte, false, "ludwig", "op")
        .await
        .unwrap();
    assert_eq!(faits, vec!["mettre_a_jour Silvain.Eu/dozzle"]);
    assert!(e
        .writer
        .appels()
        .iter()
        .all(|a| !a.starts_with("supprimer_role") && !a.starts_with("retirer_agregat")));
}

#[tokio::test]
async fn les_suppressions_de_roles_sont_des_lignes_du_plan_ordinaire_appliquees_si_selectionnees() {
    let e = env_roles(Mode::Ecriture, vivants_a_nettoyer());
    let p = e.service.planifier().await.unwrap();
    let cles: Vec<String> = p
        .lignes
        .iter()
        .filter(|l| l.action == Action::SupprimerRole)
        .map(|l| l.cle())
        .collect();
    // `uma_protection` (rôle réservé) n'est jamais proposé ; l'agrégat en trop et les rôles non déclarés le sont
    assert_eq!(
        cles,
        vec![
            "Silvain.Eu/dozzle#role:admin#agrege:extra",
            "Silvain.Eu/dozzle#role:ancien",
            "Silvain.Eu/dozzle#role:extra",
        ]
    );
    // « tout appliquer » (sans sélection) n'écrit pas les suppressions : elles se choisissent explicitement
    let e2 = env_roles(Mode::Ecriture, vivants_a_nettoyer());
    let p2 = e2.service.planifier().await.unwrap();
    e2.service
        .appliquer(&p2.empreinte, false, "x", "op")
        .await
        .unwrap();
    assert!(e2
        .writer
        .appels()
        .iter()
        .all(|a| !a.starts_with("supprimer_role") && !a.starts_with("retirer_agregat")));
    // sélection : seules les lignes choisies sont écrites, comme les autres lignes du plan
    let sel = vec![
        "Silvain.Eu/dozzle#role:ancien".to_string(),
        "Silvain.Eu/dozzle#role:admin#agrege:extra".to_string(),
    ];
    let faits = e
        .service
        .appliquer_selection(&p.empreinte, Some(&sel), false, "ludwig", "op")
        .await
        .unwrap();
    assert_eq!(faits.len(), 2);
    let mut appels = e.writer.appels();
    appels.sort();
    assert_eq!(
        appels,
        vec![
            "retirer_agregat admin/extra Silvain.Eu/dozzle",
            "supprimer_role ancien Silvain.Eu/dozzle"
        ]
    );
    // audit chaîné comme les autres écritures, et les lignes non choisies sont tracées
    let a = e.audit.dernieres(30).unwrap();
    assert!(a
        .iter()
        .any(|x| x.entree.action == "supprimer_role" && x.entree.resultat == "ok"));
    assert!(a
        .iter()
        .any(|x| x.entree.action == "retirer_agregat" && x.entree.resultat == "ok"));
    assert!(a
        .iter()
        .any(|x| x.entree.action == "application" && x.entree.diff_redige.contains("role:extra")));
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
    // ce plan n'est appliquable qu'une fois ; le plan restant (rôle « extra ») est recalculé
    assert_eq!(
        e.service
            .appliquer_selection(&p.empreinte, Some(&sel), false, "x", "op")
            .await
            .unwrap_err(),
        LienError::PlanDejaApplique
    );
    assert!(e
        .service
        .dernier_plan()
        .unwrap()
        .lignes
        .iter()
        .any(|l| l.cle().ends_with("#role:extra")));
}

#[tokio::test]
async fn les_suppressions_de_roles_suivent_le_mode_les_seuils_et_ne_visent_que_le_perimetre() {
    let e = env_roles(Mode::Lecture, vivants_a_nettoyer());
    let p = e.service.planifier().await.unwrap();
    let l = vec!["Silvain.Eu/dozzle#role:ancien".to_string()];
    assert_eq!(
        e.service
            .appliquer_selection(&p.empreinte, Some(&l), false, "x", "op")
            .await
            .unwrap_err(),
        LienError::ModeNonEcriture
    );
    // seuil à 0 : une seule ligne exige déjà la confirmation forte, comme n'importe quelle ligne
    let e = env_roles(Mode::Ecriture, vivants_a_nettoyer());
    e.config.0.lock().unwrap().central = Some(
        CentralConfig::from_yaml(&CENTRAL.replace("systeme:", "validation_supplementaire: { clients_modifies_plus_de: 0, ecritures_par_jour: 100 }\nsysteme:")).unwrap(),
    );
    let p = e.service.planifier().await.unwrap();
    assert!(matches!(
        e.service
            .appliquer_selection(&p.empreinte, Some(&l), false, "x", "op")
            .await
            .unwrap_err(),
        LienError::ConfirmationRequise { .. }
    ));
    assert!(e
        .service
        .appliquer_selection(&p.empreinte, Some(&l), true, "x", "op")
        .await
        .is_ok());
    // une clé inconnue reste refusée
    let e = env_roles(Mode::Ecriture, vivants_a_nettoyer());
    let p = e.service.planifier().await.unwrap();
    assert!(matches!(
        e.service
            .appliquer_selection(
                &p.empreinte,
                Some(&["Silvain.Eu/dozzle#role:inconnu".to_string()]),
                false,
                "x",
                "op"
            )
            .await
            .unwrap_err(),
        LienError::SelectionInvalide(_)
    ));
    assert!(e.writer.appels().is_empty());
}

#[tokio::test]
async fn la_resynchronisation_refuse_un_client_systeme_et_se_trace_dans_l_audit() {
    let e = env(Mode::Ecriture);
    e.service_config_stacks(vec![(
        "src/project/bield/keycloak.yaml",
        "version: 1\nclients:\n  - {id: auth, realm: Silvain.Eu, client_id: authentik-prod, mode: observe}\n",
    )]);
    let err = e
        .service
        .resync_ecarts("Silvain.Eu", "authentik-prod", None)
        .await
        .unwrap_err();
    assert!(matches!(err, LienError::Systeme(_)), "{err:?}");
    e.service
        .journaliser_resync(
            "ludwig",
            "operateur-keycloak",
            "Silvain.Eu",
            "dozzle",
            &["roles.client|viewer".into()],
        )
        .unwrap();
    let a = e.audit.dernieres(5).unwrap();
    assert!(a.iter().any(|x| x.entree.action == "resync_brouillon"
        && x.entree.diff_redige.contains("roles.client|viewer")));
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
    // rien n'a été écrit dans Keycloak
    assert!(e.writer.appels().is_empty());
}
