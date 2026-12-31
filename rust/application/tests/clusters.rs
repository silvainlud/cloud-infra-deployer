//! Redémarrage de clusters sur doublures (spec `docs/rust/CLUSTERS-REDEMARRAGE.md` §15) : déroulement nominal, invariant « jamais plus de
//! `max_indisponibles` membres hors service », échecs à chaque phase, arrêt au premier échec, reprise, conflits, audit chaîné.
//! Le temps est celui de `tokio::time` (en pause) : aucune attente réelle.

use async_trait::async_trait;
use deployer_application::cluster::*;
use deployer_application::deploy::fakes::MemRuns;
use deployer_application::keycloak::{AuditStore, MemAudit};
use deployer_application::{
    AppError, Pipeline, PipelineRegistry, RunContext, RunService, SystemClock, TaskError,
};
use deployer_domain::cluster::{Cluster, ModeEcriture};
use deployer_domain::{Report, Run, RunStatus, Severity, Trigger};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const KEYCLOAK: &str = include_str!("../../../docs/rust/exemples/clusters/keycloak.yaml");
const TROIS: &str = r#"
version: 1
cluster: grappe
titre: Grappe de test
max_indisponibles: 1
droits: { lancer: [deployer-admins] }
exclusions: [grappe]
github:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [production]
  workflows: [".github/workflows/deploy-keycloak.yml@refs/heads/main"]
groupes_optionnels:
  database: { titre: Base de données, description: La base du membre a }
  redis: { titre: Cache Redis }
membres:
  a: { titre: A, hote: 100.64.0.1, ressources: [ { stack: srv/a/web, role: service }, { stack: srv/a/db, role: donnees, groupe: database, impact: ecriture } ], controles: [ { type: coolify_sante }, { type: http, url: "http://100.64.0.1:80/" } ] }
  b: { titre: B, hote: 100.64.0.2, ressources: [ { stack: srv/b/web, role: service }, { stack: srv/b/redis, role: donnees, groupe: redis } ], controles: [ { type: coolify_sante }, { type: http, url: "http://100.64.0.2:80/" } ] }
  c: { titre: C, hote: 100.64.0.3, ressources: [ { stack: srv/c/web, role: service } ], controles: [ { type: coolify_sante }, { type: http, url: "http://100.64.0.3:80/" } ] }
ordre: [c, b, a]
groupe: { controle: { type: metrique, url: "http://{hote}:9/metrics", nom: taille, valeur: taille_groupe } }
delais: { coolify: 120, sante: 120, convergence: 60, stabilisation: 10, total: 3600 }
"#;

fn def(nom: &str, t: &str) -> Cluster {
    Cluster::depuis_yaml(nom, t, &[]).unwrap()
}

const KC_DATA2: &str = "u-data2/keycloak/keycloak";
const KC_PROJECT: &str = "u-project/keycloak/keycloak";
const KC_DB_DATA2: &str = "u-data2/keycloak/database";
const KC_DB_PROJECT: &str = "u-project/keycloak/database";

struct Env {
    runs: Arc<RunService>,
    monde: Monde,
    depot: Arc<FakeDepotClusters>,
    audit: Arc<MemAudit>,
    store: Arc<MemRuns>,
    svc: Arc<ClusterService>,
}

struct CoolifyRetarde {
    inner: FakeCoolifyCluster,
    bloquer: AtomicBool,
    debut: tokio::sync::Notify,
    suite: tokio::sync::Notify,
}

struct HistoriqueVariable {
    inner: Arc<MemRuns>,
    indisponible: AtomicBool,
}

#[async_trait]
impl deployer_application::RunStore for HistoriqueVariable {
    async fn save(&self, run: &Run) -> Result<(), AppError> {
        self.inner.save(run).await
    }
    async fn get(&self, id: &str) -> Result<Option<Run>, AppError> {
        self.inner.get(id).await
    }
    async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError> {
        if self.indisponible.load(Ordering::SeqCst) {
            Err(AppError::Other("historique indisponible".into()))
        } else {
            self.inner.list(limit).await
        }
    }
}

#[async_trait]
impl CoolifyCluster for CoolifyRetarde {
    async fn redemarrer(
        &self,
        l: &Liaison,
    ) -> Result<Option<String>, deployer_application::deploy::CoolifyError> {
        self.inner.redemarrer(l).await
    }
    async fn statut_deploiement(
        &self,
        l: &Liaison,
        id: &str,
    ) -> Result<
        deployer_application::deploy::CoolifyDeployment,
        deployer_application::deploy::CoolifyError,
    > {
        self.inner.statut_deploiement(l, id).await
    }
    async fn statut_ressource(
        &self,
        l: &Liaison,
    ) -> Result<StatutRessource, deployer_application::deploy::CoolifyError> {
        if self.bloquer.swap(false, Ordering::SeqCst) {
            self.debut.notify_one();
            self.suite.notified().await;
        }
        self.inner.statut_ressource(l).await
    }
    async fn deploiements_en_cours(
        &self,
        l: &Liaison,
    ) -> Result<usize, deployer_application::deploy::CoolifyError> {
        self.inner.deploiements_en_cours(l).await
    }
}

/// Dummy bloquant : une pipeline d'un identifiant donné, qui attend d'être libérée, pour éprouver les conflits.
struct Bloquante {
    id: &'static str,
    conflits: Vec<String>,
    porte: Arc<tokio::sync::Notify>,
}
#[async_trait]
impl Pipeline for Bloquante {
    fn spec(&self) -> deployer_domain::PipelineSpec {
        deployer_domain::PipelineSpec {
            id: self.id.into(),
            title: self.id.into(),
            description: String::new(),
            launchable: true,
            read_only: false,
            inputs: vec![],
        }
    }
    fn conflicts_with(&self, _p: &Value) -> Vec<String> {
        self.conflits.clone()
    }
    async fn execute(&self, _ctx: &RunContext) -> Result<Report, AppError> {
        self.porte.notified().await;
        Ok(Report {
            summary: "ok".into(),
            steps: vec![],
            findings: vec![],
            result: Value::Null,
        })
    }
}

struct LectureInstantanee(&'static str, Option<bool>);
#[async_trait]
impl Pipeline for LectureInstantanee {
    fn spec(&self) -> deployer_domain::PipelineSpec {
        deployer_domain::PipelineSpec {
            id: self.0.into(),
            title: self.0.into(),
            description: String::new(),
            launchable: true,
            read_only: true,
            inputs: vec![],
        }
    }
    async fn execute(&self, _ctx: &RunContext) -> Result<Report, AppError> {
        Ok(Report {
            result: json!({"modifie": self.1}),
            ..Report::default()
        })
    }
}

fn env(defs: Vec<Cluster>, mode: ModeEcriture, extra: Vec<Arc<dyn Pipeline>>) -> Env {
    let monde = Monde::default();
    for (u, h) in [
        (KC_DATA2, "100.64.0.14"),
        (KC_PROJECT, "100.64.0.12"),
        (KC_DB_DATA2, "100.64.0.15"),
        (KC_DB_PROJECT, "100.64.0.13"),
        ("u-srv/a/web", "100.64.0.1"),
        ("u-srv/a/db", "100.64.0.11"),
        ("u-srv/b/redis", "100.64.0.21"),
        ("u-srv/b/web", "100.64.0.2"),
        ("u-srv/c/web", "100.64.0.3"),
    ] {
        monde.membre(u, h);
        monde.groupe(
            u,
            if u.contains("keycloak") {
                "keycloak"
            } else {
                "grappe"
            },
            u != "u-srv/a/db" && u != "u-srv/b/redis" && u != KC_DB_DATA2 && u != KC_DB_PROJECT,
        );
    }
    let depot = Arc::new(FakeDepotClusters::new(defs));
    let audit = Arc::new(MemAudit::default());
    let store = Arc::new(MemRuns::default());
    let svc = ClusterService::new(
        depot.clone(),
        Arc::new(FakeCoolifyCluster(monde.clone())),
        Arc::new(FakeControles(monde.clone())),
        audit.clone(),
        store.clone(),
        Arc::new(SystemClock),
        ConfigCluster {
            mode,
            modes: Default::default(),
        },
    );
    let mut reg = PipelineRegistry::default()
        .with(Arc::new(ClusterReadPipeline {
            service: svc.clone(),
        }))
        .with(Arc::new(ClusterRestartPipeline {
            service: svc.clone(),
        }))
        .with(Arc::new(ClusterGithubPipeline::new(svc.clone())));
    for p in extra {
        reg = reg.with(p);
    }
    Env {
        runs: RunService::new(reg, store.clone(), Arc::new(SystemClock)),
        monde,
        depot,
        audit,
        store,
        svc,
    }
}

async fn charger(e: &Env) {
    e.svc.rafraichir().await;
}

fn params(cluster: &str, extra: Value) -> Value {
    let mut p = json!({"cluster": cluster, "confirmation": "redemarrer"});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    p
}

async fn lancer(e: &Env, p: Value) -> Run {
    charger(e).await;
    let id = e
        .runs
        .submit(
            "cluster-redemarrage",
            Trigger {
                kind: "manual".into(),
                actor: "ludwig".into(),
            },
            p,
        )
        .await
        .unwrap_or_else(|x| panic!("refus : {x}"));
    e.runs
        .wait_finished(&id, Duration::from_secs(36_000))
        .await
        .unwrap()
}

fn etape<'a>(r: &'a Run, nom: &str) -> &'a deployer_domain::StepReport {
    r.report
        .as_ref()
        .unwrap()
        .steps
        .iter()
        .find(|s| s.name == nom)
        .unwrap_or_else(|| {
            panic!(
                "étape {nom} absente : {:?}",
                r.report
                    .as_ref()
                    .unwrap()
                    .steps
                    .iter()
                    .map(|s| &s.name)
                    .collect::<Vec<_>>()
            )
        })
}

fn actions(e: &Env) -> Vec<String> {
    e.monde
        .commandes()
        .into_iter()
        .map(|c| format!("{}:{}", c.uuid, c.action))
        .collect()
}

async fn lancer_avec_snapshot(e: &Env, snapshot: SnapshotRedemarrage, cluster: &str) -> Run {
    e.svc.rafraichir().await;
    let runs = RunService::new(
        PipelineRegistry::default().with(Arc::new(ClusterRestartPipeline {
            service: e.svc.clone(),
        })),
        e.store.clone(),
        Arc::new(SystemClock),
    );
    let id = runs
        .submit_cluster_avec_snapshot(
            Trigger {
                kind: "manual".into(),
                actor: "ludwig".into(),
            },
            params(cluster, json!({})),
            snapshot,
        )
        .await
        .unwrap();
    runs.wait_finished(&id, Duration::from_secs(36_000))
        .await
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn snapshot_redemarrage_refuse_definition_ou_liaison_modifiee() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let snapshot = e.svc.snapshot_redemarrage("grappe").await.unwrap();
    e.depot
        .lus
        .lock()
        .unwrap()
        .clusters
        .get_mut("grappe")
        .unwrap()
        .titre = "titre modifié".into();
    let run = lancer_avec_snapshot(&e, snapshot, "grappe").await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(etape(&run, "Plan")
        .detail
        .contains("modifiées depuis la validation"));
    assert!(actions(&e).is_empty());

    let snapshot = e.svc.snapshot_redemarrage("grappe").await.unwrap();
    e.depot
        .sans_liaison
        .lock()
        .unwrap()
        .push("srv/a/web".into());
    let run = lancer_avec_snapshot(&e, snapshot, "grappe").await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(etape(&run, "Plan")
        .detail
        .contains("modifiées depuis la validation"));
    assert!(actions(&e).is_empty());
    assert!(e.svc.snapshot_redemarrage("grappe").await.is_err());
}

#[tokio::test(start_paused = true)]
async fn snapshot_redemarrage_inchange_permet_le_plan_valide() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let snapshot = e.svc.snapshot_redemarrage("grappe").await.unwrap();
    let run = lancer_avec_snapshot(&e, snapshot, "grappe").await;
    assert_eq!(run.status, RunStatus::Succeeded);
    assert!(!actions(&e).is_empty());
    assert!(run.params.get("cluster_snapshot").is_none());
}

#[tokio::test(start_paused = true)]
async fn snapshot_redemarrage_ne_peut_pas_cibler_un_autre_cluster() {
    let autre = TROIS.replace("cluster: grappe", "cluster: autre");
    let e = env(
        vec![def("grappe", TROIS), def("autre", &autre)],
        ModeEcriture::Ecriture,
        vec![],
    );
    let snapshot = e.svc.snapshot_redemarrage("grappe").await.unwrap();
    let run = lancer_avec_snapshot(&e, snapshot, "autre").await;
    assert_eq!(run.status, RunStatus::Failed);
    assert!(etape(&run, "Plan")
        .detail
        .contains("modifiées depuis la validation"));
    assert!(actions(&e).is_empty());
}

#[tokio::test(start_paused = true)]
async fn snapshot_redemarrage_reste_la_cible_si_le_depot_change_apres_le_plan() {
    let mut e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let coolify = Arc::new(CoolifyRetarde {
        inner: FakeCoolifyCluster(e.monde.clone()),
        bloquer: AtomicBool::new(true),
        debut: tokio::sync::Notify::new(),
        suite: tokio::sync::Notify::new(),
    });
    e.svc = ClusterService::new(
        e.depot.clone(),
        coolify.clone(),
        Arc::new(FakeControles(e.monde.clone())),
        e.audit.clone(),
        e.store.clone(),
        Arc::new(SystemClock),
        ConfigCluster {
            mode: ModeEcriture::Ecriture,
            modes: Default::default(),
        },
    );
    let snapshot = e.svc.snapshot_redemarrage("grappe").await.unwrap();
    let e = Arc::new(e);
    let exec = {
        let e = e.clone();
        tokio::spawn(async move { lancer_avec_snapshot(&e, snapshot, "grappe").await })
    };
    coolify.debut.notified().await;
    e.depot
        .sans_liaison
        .lock()
        .unwrap()
        .push("srv/c/web".into());
    e.depot
        .lus
        .lock()
        .unwrap()
        .clusters
        .get_mut("grappe")
        .unwrap()
        .ordre
        .reverse();
    coolify.suite.notify_one();
    let run = exec.await.unwrap();
    assert_eq!(run.status, RunStatus::Succeeded);
    assert_eq!(
        actions(&e),
        vec![
            "u-srv/c/web:deployer",
            "u-srv/b/web:deployer",
            "u-srv/a/web:deployer"
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn redemarrage_nominal_keycloak_secondaire_d_abord() {
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    let r = lancer(&e, params("keycloak", json!({}))).await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    assert_eq!(
        actions(&e),
        [
            format!("{KC_PROJECT}:deployer"),
            format!("{KC_DATA2}:deployer")
        ]
    );
    assert!(e.monde.max_hors_simultanes() <= 1);
    let res = &r.report.unwrap().result;
    assert_eq!(res["membres"].as_array().unwrap().len(), 2);
    assert_eq!(res["membres"][0]["id"], "project");
    // Audit : intention, membre (tentative puis ok) ×2, fin ; chaîne intacte, domaine cluster, tâche liée.
    let v = e.audit.dernieres(50).unwrap();
    let actions: Vec<String> = v
        .iter()
        .rev()
        .map(|x| format!("{}:{}", x.entree.action, x.entree.resultat))
        .collect();
    assert_eq!(
        actions,
        [
            "cluster.demarrage:tentative",
            "cluster.membre:tentative",
            "cluster.membre:ok",
            "cluster.membre:tentative",
            "cluster.membre:ok",
            "cluster.fin:ok",
            "cluster.surveillance:ok"
        ]
    );
    assert!(v.iter().all(|x| x.entree.domaine == "cluster"
        && x.entree.run_id.as_deref() == Some(r.id.as_str())
        && x.entree.plan == r.id));
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
}

#[tokio::test(start_paused = true)]
async fn redemarrage_trois_membres_dans_l_ordre_unique_de_la_definition() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    assert_eq!(
        actions(&e),
        [
            "u-srv/c/web:deployer",
            "u-srv/b/web:deployer",
            "u-srv/a/web:deployer"
        ]
    );
    assert!(e.monde.max_hors_simultanes() <= 1);
    let rapport = r.report.unwrap();
    assert!(rapport
        .findings
        .iter()
        .all(|f| f.severity != Severity::Error));
}

#[tokio::test(start_paused = true)]
async fn groupes_optionnels_exclus_par_defaut_et_inclus_a_la_demande() {
    // Par défaut : aucune ressource de groupe n'est touchée.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    assert!(!actions(&e)
        .iter()
        .any(|x| x.contains("/db") || x.contains("redis")));
    assert_eq!(r.report.unwrap().result["groupes_optionnels"], json!([]));
    // Un groupe : ses ressources seulement, après les ressources de service du même membre.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let r = lancer(
        &e,
        params("grappe", json!({"groupes_optionnels": ["database"]})),
    )
    .await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    let a = actions(&e);
    assert!(!a.iter().any(|x| x.contains("redis")), "{a:?}");
    let (web, db) = (
        a.iter().position(|x| x == "u-srv/a/web:deployer").unwrap(),
        a.iter().position(|x| x == "u-srv/a/db:deployer").unwrap(),
    );
    assert!(web < db);
    assert_eq!(
        r.report.unwrap().result["groupes_optionnels"],
        json!(["database"])
    );
    // L'audit consigne les groupes inclus.
    let audit: Vec<String> = e
        .audit
        .dernieres(50)
        .unwrap()
        .iter()
        .map(|x| x.entree.diff_redige.clone())
        .collect();
    assert!(
        audit
            .iter()
            .any(|d| d.contains("groupes optionnels : database")),
        "{audit:?}"
    );
    // Les deux groupes.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let r = lancer(
        &e,
        params(
            "grappe",
            json!({"groupes_optionnels": ["database", "redis"]}),
        ),
    )
    .await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    let a = actions(&e);
    assert!(a.contains(&"u-srv/a/db:deployer".to_string()));
    assert!(a.contains(&"u-srv/b/redis:deployer".to_string()));
}

#[tokio::test(start_paused = true)]
async fn apercu_avec_groupe_liste_ses_ressources_sans_ecrire() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let r = lancer(
        &e,
        params(
            "grappe",
            json!({"apercu": true, "groupes_optionnels": ["redis"]}),
        ),
    )
    .await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    let res = r.report.unwrap().result;
    let b = res["membres"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "b")
        .unwrap()
        .clone();
    assert_eq!(b["stacks"], json!(["srv/b/web", "srv/b/redis"]));
    assert!(res["membres"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["impact"].is_null()));
    assert!(actions(&e).is_empty());
}

#[tokio::test(start_paused = true)]
async fn invariant_jamais_plus_de_max_indisponibles_sur_latences_aleatoires() {
    use rand::{Rng, SeedableRng};
    for seed in 0..25u64 {
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
        let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
        for (u, h) in [
            ("u-srv/a/web", "a"),
            ("u-srv/b/web", "b"),
            ("u-srv/c/web", "c"),
        ] {
            let _ = h;
            e.monde.arret(u, Duration::from_secs(rng.gen_range(1..90)));
            e.monde
                .groupe_apres(u, Duration::from_secs(rng.gen_range(0..40)));
        }
        let r = lancer(&e, params("grappe", json!({}))).await;
        assert_eq!(
            r.status,
            RunStatus::Succeeded,
            "seed {seed} : {:?}",
            r.report.map(|x| x.summary)
        );
        assert!(e.monde.max_hors_simultanes() <= 1, "seed {seed}");
        assert_eq!(e.monde.commandes().len(), 3);
    }
}

async fn echec(comportement: ComportementMonde, uuid: &str) -> (Env, Run) {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    e.monde.comportement(uuid, comportement);
    let r = lancer(&e, params("grappe", json!({}))).await;
    (e, r)
}

#[tokio::test(start_paused = true)]
async fn restart_refuse_arrete_avant_tout_autre_membre_et_sans_fuite() {
    let (e, r) = echec(ComportementMonde::RefusRestart, "u-srv/b/web").await;
    assert_eq!(r.status, RunStatus::Failed);
    // Ordre c, b, a : c fait, b refusé, a jamais appelé.
    assert_eq!(
        actions(&e),
        ["u-srv/c/web:deployer", "u-srv/b/web:deployer"]
    );
    assert_eq!(
        etape(&r, "Membre b : action Coolify").status,
        deployer_domain::StepStatus::Failed
    );
    let tout = serde_json::to_string(&r).unwrap();
    assert!(
        !tout.contains("jeton"),
        "le message brut de Coolify ne doit pas fuiter"
    );
    assert!(tout.contains("HTTP 403"));
    assert!(tout.contains("membre a non touché"));
    // Audit : l'échec est consigné, la chaîne reste intacte.
    let v = e.audit.dernieres(50).unwrap();
    assert!(v
        .iter()
        .any(|x| x.entree.action == "cluster.membre" && x.entree.resultat.starts_with("echec")));
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
}

#[tokio::test(start_paused = true)]
async fn jamais_sain_une_seule_relance_puis_arret() {
    let (e, r) = echec(ComportementMonde::NeJamaisSain, "u-srv/b/web").await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(
        e.monde.appels("u-srv/b/web"),
        2,
        "un appel + une relance, jamais de boucle"
    );
    assert_eq!(
        e.monde.appels("u-srv/a/web"),
        0,
        "le membre suivant n'est jamais appelé"
    );
    assert!(r
        .events
        .iter()
        .any(|x| x.message.contains("Nouvelle tentative")));
}

#[tokio::test(start_paused = true)]
async fn une_relance_suffit_quand_le_membre_revient() {
    let (e, r) = echec(ComportementMonde::SainApresRelance, "u-srv/b/web").await;
    assert_eq!(
        r.status,
        RunStatus::Succeeded,
        "{:?}",
        r.report.map(|x| x.summary)
    );
    assert_eq!(e.monde.appels("u-srv/b/web"), 2);
}

#[tokio::test(start_paused = true)]
async fn controle_qui_oscille_ne_donne_jamais_un_membre_sain() {
    // Deux contrôles HTTP sur c : une sonde sur deux échoue, ils ne sont donc jamais Ok ensemble.
    let t = TROIS.replace(
        "{ type: http, url: \"http://100.64.0.3:80/\" }",
        "{ type: http, url: \"http://100.64.0.3:80/\" }, { type: http, url: \"http://100.64.0.3:81/\" }",
    );
    let e = env(vec![def("grappe", &t)], ModeEcriture::Ecriture, vec![]);
    e.monde
        .comportement("u-srv/c/web", ComportementMonde::Oscille);
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(
        etape(&r, "Membre c : contrôles du membre").status,
        deployer_domain::StepStatus::Failed
    );
    assert_eq!(e.monde.appels("u-srv/b/web"), 0);
}

#[tokio::test(start_paused = true)]
async fn groupe_qui_ne_converge_pas() {
    let (e, r) = echec(ComportementMonde::GroupeNeConverge, "u-srv/c/web").await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(
        etape(&r, "Membre c : convergence du groupe").status,
        deployer_domain::StepStatus::Failed
    );
    assert_eq!(e.monde.appels("u-srv/b/web"), 0);
}

#[tokio::test(start_paused = true)]
async fn sonde_injoignable_distinguee_de_membre_malade() {
    let (_e, r) = echec(ComportementMonde::SondeInjoignable, "u-srv/c/web").await;
    // Dès l'état initial, le cluster n'est pas complet : refusé avant toute action, cause « connexion impossible ».
    assert_eq!(r.status, RunStatus::Failed);
    let s = serde_json::to_string(&r).unwrap();
    assert!(s.contains("connexion impossible depuis le deployer"), "{s}");
}

#[tokio::test(start_paused = true)]
async fn membre_qui_retombe_pendant_la_stabilisation() {
    let (e, r) = echec(ComportementMonde::RetombeApres, "u-srv/c/web").await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(
        etape(&r, "Membre c : stabilisation").status,
        deployer_domain::StepStatus::Failed
    );
    assert_eq!(e.monde.appels("u-srv/b/web"), 0);
}

#[tokio::test(start_paused = true)]
async fn delai_total_est_un_arret_dur() {
    let court = TROIS
        .replace("total: 3600", "total: 200")
        .replace("sante: 120", "sante: 1000");
    let e = env(vec![def("grappe", &court)], ModeEcriture::Ecriture, vec![]);
    e.monde
        .comportement("u-srv/c/web", ComportementMonde::NeJamaisSain);
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(r.report.unwrap().summary.contains("délai total"));
    assert_eq!(e.monde.appels("u-srv/b/web"), 0);
}

#[tokio::test(start_paused = true)]
async fn prealables_file_coolify_auto_deploy_et_cluster_incomplet() {
    // File non vide.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    e.monde.file("u-srv/b/web", 1);
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(actions(&e).is_empty());
    // « Automatic Deploy » actif.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    e.monde.deploiement_auto("u-srv/a/web", Some(true));
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(r.report.unwrap().summary.contains("Automatic Deploy"));
    assert!(actions(&e).is_empty());
    // Non vérifiable : avertissement, la tâche continue.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    for u in ["u-srv/a/web", "u-srv/b/web", "u-srv/c/web"] {
        e.monde.deploiement_auto(u, None);
    }
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Succeeded);
    assert!(r
        .report
        .unwrap()
        .findings
        .iter()
        .any(|f| f.message.contains("Automatic Deploy")
            && f.message.contains("is_auto_deploy_enabled absent")
            && f.message.contains("Configuration > Advanced > Auto Deploy")));
    // Cluster incomplet : redémarrage général refusé.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    e.monde.panne("u-srv/b/web");
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(r.report.unwrap().summary.contains("pas complet"));
    assert!(actions(&e).is_empty());
}

#[tokio::test(start_paused = true)]
async fn reparation_d_un_membre_en_panne_et_jamais_du_dernier_sain() {
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    e.monde.panne(KC_DATA2);
    let r = lancer(&e, params("keycloak", json!({"membres": ["data2"]}))).await;
    assert_eq!(
        r.status,
        RunStatus::Succeeded,
        "{:?}",
        r.report.map(|x| x.summary)
    );
    assert_eq!(actions(&e), [format!("{KC_DATA2}:deployer")]);
    // Toucher le seul membre sain pour réparer l'autre : refusé.
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    e.monde.panne(KC_DATA2);
    let r = lancer(&e, params("keycloak", json!({"membres": ["project"]}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(actions(&e).is_empty());
}

#[tokio::test(start_paused = true)]
async fn echec_puis_reprise_saute_les_membres_termines_et_rejoue_les_prealables() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    e.monde
        .comportement("u-srv/b/web", ComportementMonde::NeJamaisSain);
    let r1 = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r1.status, RunStatus::Failed);
    assert_eq!(e.monde.appels("u-srv/c/web"), 1);
    // Reprise sans avoir réparé b : les préalables sur l'état réel refusent (b est hors service, a sain, c sain → réparation de b et a).
    e.monde.reparer("u-srv/b/web");
    let r2 = lancer(&e, params("grappe", json!({"reprise_de": r1.id}))).await;
    assert_eq!(
        r2.status,
        RunStatus::Succeeded,
        "{:?}",
        r2.report.map(|x| x.summary)
    );
    assert_eq!(
        e.monde.appels("u-srv/c/web"),
        1,
        "c, terminé avant la reprise, n'est pas rappelé"
    );
    assert_eq!(
        e.monde.appels("u-srv/b/web"),
        3,
        "b : deux appels de la première tâche (relance comprise), un de la reprise"
    );
    assert_eq!(e.monde.appels("u-srv/a/web"), 1);
    // Une reprise ne vise qu'une tâche en échec ou interrompue du même cluster.
    let r3 = lancer(&e, params("grappe", json!({"reprise_de": r2.id}))).await;
    assert_eq!(r3.status, RunStatus::Failed);
    assert!(r3.report.unwrap().summary.contains("rien à reprendre"));
}

#[tokio::test(start_paused = true)]
async fn apercu_et_modes_off_lecture() {
    // Aperçu : plan et préalables, rien écrit, pas de confirmation requise, aucun audit.
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Lecture,
        vec![],
    );
    let r = lancer(&e, json!({"cluster": "keycloak", "apercu": true})).await;
    assert_eq!(
        r.status,
        RunStatus::Succeeded,
        "{:?}",
        r.report.map(|x| x.summary)
    );
    assert!(actions(&e).is_empty());
    assert!(e.audit.dernieres(5).unwrap().is_empty());
    assert!(r.report.unwrap().summary.starts_with("aperçu"));
    // Mode lecture : le redémarrage est refusé par le service lui-même.
    let r = lancer(&e, params("keycloak", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(r.report.unwrap().summary.contains("mode lecture"));
    assert!(actions(&e).is_empty());
    // Mode off : tout est refusé, aperçu compris.
    let e = env(vec![def("keycloak", KEYCLOAK)], ModeEcriture::Off, vec![]);
    let r = lancer(&e, json!({"cluster": "keycloak", "apercu": true})).await;
    assert_eq!(r.status, RunStatus::Failed);
}

#[tokio::test(start_paused = true)]
async fn entrees_validees_avant_la_ligne_d_execution() {
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    charger(&e).await;
    let t = |p: Value| {
        let runs = e.runs.clone();
        async move {
            runs.submit(
                "cluster-redemarrage",
                Trigger {
                    kind: "manual".into(),
                    actor: "x".into(),
                },
                p,
            )
            .await
        }
    };
    for (p, attendu) in [
        (
            json!({"cluster": "inconnu", "confirmation": "redemarrer"}),
            "inconnu",
        ),
        (json!({"cluster": "keycloak"}), "confirmation"),
        (
            json!({"cluster": "keycloak", "confirmation": "oui"}),
            "confirmation",
        ),
        (
            json!({"cluster": "keycloak", "confirmation": "redeployer"}),
            "confirmation",
        ),
        (
            json!({"cluster": "keycloak", "mode": "detruire", "confirmation": "redemarrer"}),
            "entrée inconnue",
        ),
        (
            json!({"cluster": "keycloak", "membres": ["zzz"], "confirmation": "redemarrer"}),
            "inconnu",
        ),
        (
            json!({"cluster": "keycloak", "membres": "data2", "confirmation": "redemarrer"}),
            "membres",
        ),
        (
            json!({"cluster": "keycloak", "groupes_optionnels": ["base"], "confirmation": "redemarrer"}),
            "groupe base inconnu",
        ),
        (
            json!({"cluster": "keycloak", "groupes_optionnels": "base", "confirmation": "redemarrer"}),
            "groupes_optionnels",
        ),
        (
            json!({"cluster": "keycloak", "avec_optionnelles": true, "confirmation": "redemarrer"}),
            "entrée inconnue",
        ),
        (
            json!({"cluster": "keycloak", "confirmation": "redemarrer", "uuid": "x"}),
            "entrée inconnue",
        ),
        (
            json!({"cluster": "../etc", "confirmation": "redemarrer"}),
            "nom non admis",
        ),
    ] {
        match t(p.clone()).await {
            Err(TaskError::Invalid(l)) => assert!(l.join(" ").contains(attendu), "{p} → {l:?}"),
            autre => panic!("{p} : {autre:?}"),
        }
    }
    assert!(actions(&e).is_empty());
}

#[tokio::test(start_paused = true)]
async fn liaison_manquante_refuse_le_plan() {
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    e.depot
        .sans_liaison
        .lock()
        .unwrap()
        .push("project/keycloak/keycloak".into());
    let r = lancer(&e, params("keycloak", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(r.report.unwrap().summary.contains("sans liaison Coolify"));
    assert!(actions(&e).is_empty());
}

#[tokio::test(start_paused = true)]
async fn convergence_non_mesuree_est_un_avertissement() {
    let sans_groupe: String = TROIS
        .lines()
        .filter(|l| !l.starts_with("groupe:"))
        .collect::<Vec<_>>()
        .join("\n");
    let e = env(
        vec![def("grappe", &sans_groupe)],
        ModeEcriture::Ecriture,
        vec![],
    );
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Succeeded);
    assert!(r
        .report
        .unwrap()
        .findings
        .iter()
        .any(|f| f.message.contains("convergence non mesurée")));
}

#[tokio::test(start_paused = true)]
async fn lecture_d_etat_cartes_et_alerte_apres_echec() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let v = e.svc.lire("grappe").await.unwrap();
    assert!(v.complet);
    assert_eq!(v.membres.len(), 3);
    assert!(v.alerte.is_none());
    assert!(e.svc.lire("inconnu").await.is_err());
    e.monde
        .comportement("u-srv/b/web", ComportementMonde::NeJamaisSain);
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    let v = e.svc.lire("grappe").await.unwrap();
    assert!(!v.complet);
    assert!(v.alerte.as_deref().unwrap().contains("état intermédiaire"));
    assert_eq!(v.derniere_operation.unwrap().run_id, r.id);
    assert_eq!(v.operations_24h, 1);
    // La pipeline de lecture rapporte le membre malade.
    let id = e
        .runs
        .submit(
            "cluster-lecture",
            Trigger {
                kind: "manual".into(),
                actor: "x".into(),
            },
            json!({"cluster": "grappe"}),
        )
        .await
        .unwrap();
    let r = e
        .runs
        .wait_finished(&id, Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(r.status, RunStatus::Succeeded);
    assert!(r
        .report
        .unwrap()
        .findings
        .iter()
        .any(|f| f.code == "cluster-membre-malade"));
}

async fn laisser_tourner() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)]
async fn lecture_automatique_initiale_periodique_et_apres_modification() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Lecture, vec![]);
    e.monde.groupe_apres("u-srv/b/web", Duration::ZERO);
    let tache = e.svc.demarrer_lectures();
    laisser_tourner().await;
    assert!(e.svc.dernier("grappe").unwrap().complet);

    e.monde.panne("u-srv/b/web");
    tokio::time::advance(INTERVALLE_LECTURE - Duration::from_secs(1)).await;
    laisser_tourner().await;
    assert!(e.svc.dernier("grappe").unwrap().complet);
    tokio::time::advance(Duration::from_secs(1)).await;
    laisser_tourner().await;
    assert!(!e.svc.dernier("grappe").unwrap().complet);

    e.monde.reparer("u-srv/b/web");
    e.svc.programmer_lecture();
    assert!(e.svc.dernier("grappe").unwrap().perime);
    laisser_tourner().await;
    tokio::time::advance(DELAI_APRES_MODIFICATION - Duration::from_secs(1)).await;
    laisser_tourner().await;
    assert!(!e.svc.dernier("grappe").unwrap().complet);
    tokio::time::advance(Duration::from_secs(1)).await;
    laisser_tourner().await;
    let mesure = e.svc.dernier("grappe").unwrap();
    assert!(mesure.complet);
    assert!(!mesure.perime);
    tache.abort();
}

#[tokio::test(start_paused = true)]
async fn fin_et_interruption_des_ecritures_programment_une_lecture() {
    let porte = Arc::new(tokio::sync::Notify::new());
    let e = env(
        vec![def("grappe", TROIS)],
        ModeEcriture::Lecture,
        vec![Arc::new(Bloquante {
            id: "modification",
            conflits: vec![],
            porte: porte.clone(),
        })],
    );
    e.monde.groupe_apres("u-srv/b/web", Duration::ZERO);
    e.svc.observer_taches(&e.runs);
    let tache = e.svc.demarrer_lectures();
    laisser_tourner().await;
    e.monde.panne("u-srv/b/web");
    let trigger = Trigger {
        kind: "manual".into(),
        actor: "test".into(),
    };
    e.runs
        .submit("modification", trigger.clone(), json!({}))
        .await
        .unwrap();
    laisser_tourner().await;
    porte.notify_one();
    laisser_tourner().await;
    assert!(e.svc.dernier("grappe").unwrap().perime);
    tokio::time::advance(DELAI_APRES_MODIFICATION).await;
    laisser_tourner().await;
    assert!(!e.svc.dernier("grappe").unwrap().complet);

    e.monde.reparer("u-srv/b/web");
    e.runs
        .submit("modification", trigger, json!({}))
        .await
        .unwrap();
    laisser_tourner().await;
    assert_eq!(e.runs.interrupt_running("test").await, 1);
    assert!(e.svc.dernier("grappe").unwrap().perime);
    laisser_tourner().await;
    tokio::time::advance(DELAI_APRES_MODIFICATION).await;
    laisser_tourner().await;
    assert!(e.svc.dernier("grappe").unwrap().complet);
    tache.abort();
}

#[tokio::test(start_paused = true)]
async fn lecture_simple_ignoree_mais_synchronisation_du_depot_declenche_une_lecture() {
    let e = env(
        vec![def("grappe", TROIS)],
        ModeEcriture::Lecture,
        vec![
            Arc::new(LectureInstantanee("lecture-test", None)),
            Arc::new(LectureInstantanee("depot-synchronisation", None)),
        ],
    );
    e.svc.observer_taches(&e.runs);
    let tache = e.svc.demarrer_lectures();
    laisser_tourner().await;
    let trigger = Trigger {
        kind: "manual".into(),
        actor: "test".into(),
    };
    e.runs
        .submit("lecture-test", trigger.clone(), Value::Null)
        .await
        .unwrap();
    laisser_tourner().await;
    assert!(!e.svc.dernier("grappe").unwrap().perime);
    e.monde.panne("u-srv/b/web");
    e.runs
        .submit("depot-synchronisation", trigger, Value::Null)
        .await
        .unwrap();
    laisser_tourner().await;
    assert!(e.svc.dernier("grappe").unwrap().perime);
    tokio::time::advance(DELAI_APRES_MODIFICATION).await;
    laisser_tourner().await;
    assert!(!e.svc.dernier("grappe").unwrap().complet);
    tache.abort();
}

#[tokio::test(start_paused = true)]
async fn synchronisation_sans_changement_ne_rend_pas_la_mesure_perimee() {
    let e = env(
        vec![def("grappe", TROIS)],
        ModeEcriture::Lecture,
        vec![Arc::new(LectureInstantanee(
            "depot-synchronisation",
            Some(false),
        ))],
    );
    e.svc.observer_taches(&e.runs);
    e.svc.lire("grappe").await.unwrap();
    e.runs
        .submit(
            "depot-synchronisation",
            Trigger {
                kind: "manual".into(),
                actor: "test".into(),
            },
            Value::Null,
        )
        .await
        .unwrap();
    laisser_tourner().await;
    assert!(!e.svc.dernier("grappe").unwrap().perime);
}

#[tokio::test(start_paused = true)]
async fn une_lecture_periodique_ne_supprime_pas_la_lecture_differee() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Lecture, vec![]);
    let tache = e.svc.demarrer_lectures();
    laisser_tourner().await;
    tokio::time::advance(INTERVALLE_LECTURE - Duration::from_secs(2)).await;
    laisser_tourner().await;
    e.svc.programmer_lecture();
    laisser_tourner().await;
    tokio::time::advance(Duration::from_secs(2)).await;
    laisser_tourner().await;
    assert!(e.svc.dernier("grappe").unwrap().complet);
    e.monde.panne("u-srv/b/web");
    tokio::time::advance(Duration::from_secs(3)).await;
    laisser_tourner().await;
    assert!(!e.svc.dernier("grappe").unwrap().complet);
    tache.abort();
}

#[tokio::test(start_paused = true)]
async fn demandes_rapprochees_attendent_la_derniere_modification() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Lecture, vec![]);
    let tache = e.svc.demarrer_lectures();
    laisser_tourner().await;
    e.monde.panne("u-srv/b/web");
    e.svc.programmer_lecture();
    laisser_tourner().await;
    tokio::time::advance(Duration::from_secs(4)).await;
    e.svc.programmer_lecture();
    laisser_tourner().await;
    tokio::time::advance(Duration::from_secs(4)).await;
    laisser_tourner().await;
    assert!(e.svc.dernier("grappe").unwrap().complet);
    tokio::time::advance(Duration::from_secs(1)).await;
    laisser_tourner().await;
    assert!(!e.svc.dernier("grappe").unwrap().complet);
    tache.abort();
}

#[tokio::test(start_paused = true)]
async fn echec_de_lecture_signale_puis_efface_apres_retablissement() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Lecture, vec![]);
    let store = Arc::new(HistoriqueVariable {
        inner: e.store.clone(),
        indisponible: AtomicBool::new(false),
    });
    let service = ClusterService::new(
        e.depot.clone(),
        Arc::new(FakeCoolifyCluster(e.monde.clone())),
        Arc::new(FakeControles(e.monde.clone())),
        e.audit.clone(),
        store.clone(),
        Arc::new(SystemClock),
        ConfigCluster::default(),
    );
    let tache = service.demarrer_lectures();
    laisser_tourner().await;
    assert!(!service.dernier("grappe").unwrap().perime);
    store.indisponible.store(true, Ordering::SeqCst);
    tokio::time::advance(INTERVALLE_LECTURE).await;
    laisser_tourner().await;
    assert!(service.lecture_en_echec("grappe"));
    assert!(service.dernier("grappe").unwrap().perime);
    store.indisponible.store(false, Ordering::SeqCst);
    service.programmer_lecture();
    laisser_tourner().await;
    tokio::time::advance(DELAI_APRES_MODIFICATION).await;
    laisser_tourner().await;
    assert!(!service.lecture_en_echec("grappe"));
    assert!(!service.dernier("grappe").unwrap().perime);
    tache.abort();
}

#[tokio::test(start_paused = true)]
async fn echec_d_une_ecriture_invalide_et_actualise_la_mesure() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    e.svc.observer_taches(&e.runs);
    let tache = e.svc.demarrer_lectures();
    laisser_tourner().await;
    e.monde
        .comportement("u-srv/c/web", ComportementMonde::RefusRestart);
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(e.svc.dernier("grappe").unwrap().perime);
    laisser_tourner().await;
    tokio::time::advance(DELAI_APRES_MODIFICATION).await;
    laisser_tourner().await;
    let vue = e.svc.dernier("grappe").unwrap();
    assert!(!vue.perime);
    assert!(vue.alerte.is_some());
    tache.abort();
}

#[tokio::test(start_paused = true)]
async fn interruption_du_redemarrage_libere_l_etat_en_operation() {
    use deployer_application::pipelines::RunControl;
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    e.svc.observer_taches(&e.runs);
    e.svc.lire("grappe").await.unwrap();
    let id = e
        .runs
        .submit(
            "cluster-redemarrage",
            Trigger {
                kind: "manual".into(),
                actor: "test".into(),
            },
            params("grappe", json!({})),
        )
        .await
        .unwrap();
    laisser_tourner().await;
    assert!(e.svc.en_operation("grappe").is_some());
    assert_eq!(
        e.svc.dernier("grappe").unwrap().etat,
        deployer_domain::cluster::EtatGlobal::EnOperation
    );
    assert!(e.runs.interrupt_run(&id, "test").await);
    assert!(e.svc.en_operation("grappe").is_none());
    let etat = e.svc.dernier("grappe").unwrap();
    assert_ne!(etat.etat, deployer_domain::cluster::EtatGlobal::EnOperation);
    assert!(etat.perime);
}

#[tokio::test(start_paused = true)]
async fn un_apercu_ne_libere_pas_le_redemarrage_en_cours() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    e.svc.observer_taches(&e.runs);
    e.svc.rafraichir().await;
    let trigger = Trigger {
        kind: "manual".into(),
        actor: "test".into(),
    };
    let id = e
        .runs
        .submit(
            "cluster-redemarrage",
            trigger.clone(),
            params("grappe", json!({})),
        )
        .await
        .unwrap();
    laisser_tourner().await;
    assert_eq!(e.svc.en_operation("grappe").unwrap().run_id, id);
    e.runs
        .submit(
            "cluster-redemarrage",
            trigger,
            params("grappe", json!({"apercu": true})),
        )
        .await
        .unwrap();
    laisser_tourner().await;
    assert_eq!(e.svc.en_operation("grappe").unwrap().run_id, id);
}

#[tokio::test]
async fn changement_de_definition_invalide_la_mesure_precedente() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Lecture, vec![]);
    e.svc.lire("grappe").await.unwrap();
    e.depot
        .lus
        .lock()
        .unwrap()
        .clusters
        .get_mut("grappe")
        .unwrap()
        .titre = "Nouveau titre".into();
    e.svc.rafraichir().await;
    assert!(e.svc.dernier("grappe").is_none());
    assert_eq!(e.svc.lire("grappe").await.unwrap().titre, "Nouveau titre");
    e.depot.lus.lock().unwrap().clusters.remove("grappe");
    e.svc.rafraichir().await;
    assert!(e.svc.dernier("grappe").is_none());
}

#[tokio::test]
async fn une_modification_pendant_la_lecture_ne_produit_pas_un_etat_frais() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Lecture, vec![]);
    let coolify = Arc::new(CoolifyRetarde {
        inner: FakeCoolifyCluster(e.monde.clone()),
        bloquer: AtomicBool::new(true),
        debut: tokio::sync::Notify::new(),
        suite: tokio::sync::Notify::new(),
    });
    let service = ClusterService::new(
        e.depot.clone(),
        coolify.clone(),
        Arc::new(FakeControles(e.monde.clone())),
        e.audit.clone(),
        e.store.clone(),
        Arc::new(SystemClock),
        ConfigCluster::default(),
    );
    let lecture = {
        let service = service.clone();
        tokio::spawn(async move { service.lire("grappe").await })
    };
    coolify.debut.notified().await;
    service.programmer_lecture();
    coolify.suite.notify_one();
    lecture.await.unwrap().unwrap();
    assert!(service.dernier("grappe").unwrap().perime);
}

#[tokio::test]
async fn une_liaison_modifiee_pendant_la_lecture_invalide_son_resultat() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Lecture, vec![]);
    let coolify = Arc::new(CoolifyRetarde {
        inner: FakeCoolifyCluster(e.monde.clone()),
        bloquer: AtomicBool::new(true),
        debut: tokio::sync::Notify::new(),
        suite: tokio::sync::Notify::new(),
    });
    let service = ClusterService::new(
        e.depot.clone(),
        coolify.clone(),
        Arc::new(FakeControles(e.monde.clone())),
        e.audit.clone(),
        e.store.clone(),
        Arc::new(SystemClock),
        ConfigCluster::default(),
    );
    let lecture = {
        let service = service.clone();
        tokio::spawn(async move { service.lire("grappe").await })
    };
    coolify.debut.notified().await;
    e.depot
        .sans_liaison
        .lock()
        .unwrap()
        .push("srv/a/web".into());
    coolify.suite.notify_one();
    assert!(lecture
        .await
        .unwrap()
        .unwrap_err()
        .to_string()
        .contains("liaisons modifiées"));
    assert!(service.dernier("grappe").is_none());
}

#[tokio::test(start_paused = true)]
async fn seuil_quotidien_et_confirmation_forte() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    charger(&e).await;
    let d = Demande::depuis(&json!({"cluster": "grappe"})).unwrap();
    assert!(!e.svc.confirmation_forte_requise(&d).await);
    for _ in 0..3 {
        lancer(&e, params("grappe", json!({}))).await;
    }
    assert!(
        e.svc.confirmation_forte_requise(&d).await,
        "3 opérations dans la journée : seuil atteint"
    );
    // Une ressource à impact incluse l'exige toujours.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    charger(&e).await;
    let d =
        Demande::depuis(&json!({"cluster": "grappe", "groupes_optionnels": ["database"]})).unwrap();
    assert!(e.svc.confirmation_forte_requise(&d).await);
    // Un groupe sans impact (cache) ou aucun groupe ne l'exige pas.
    let d =
        Demande::depuis(&json!({"cluster": "grappe", "groupes_optionnels": ["redis"]})).unwrap();
    assert!(!e.svc.confirmation_forte_requise(&d).await);
    assert_eq!(e.store.0.lock().unwrap().len(), 0);
}

// ---- conflits et exclusions (§9) ----

async fn soumettre(e: &Env, id: &str, p: Value) -> Result<String, TaskError> {
    charger(e).await;
    e.runs
        .submit(
            id,
            Trigger {
                kind: "manual".into(),
                actor: "ludwig".into(),
            },
            p,
        )
        .await
}

#[tokio::test(start_paused = true)]
async fn conflits_dans_les_deux_sens_et_familles() {
    let porte = Arc::new(tokio::sync::Notify::new());
    let bloque = |id: &'static str, conflits: Vec<String>| -> Arc<dyn Pipeline> {
        Arc::new(Bloquante {
            id,
            conflits,
            porte: porte.clone(),
        })
    };
    let extra = vec![
        bloque("traefik-synchronisation", vec![]),
        bloque("keycloak-application", vec![]),
        bloque("sauvegardes-sync", vec![]),
        bloque("depot-synchronisation", vec![]),
        // Une pipeline qui déclare un conflit avec la famille du cluster (sens inverse : le cluster ne déclare rien de ce nom).
        bloque("autre-ecriture", vec!["cluster-redemarrage".into()]),
    ];
    let e = env(
        vec![def("keycloak", KEYCLOAK), def("grappe", TROIS)],
        ModeEcriture::Ecriture,
        extra,
    );
    async fn go(e: &Env) -> Result<String, TaskError> {
        soumettre(e, "cluster-redemarrage", params("keycloak", json!({}))).await
    }
    async fn lib(porte: &tokio::sync::Notify) {
        porte.notify_waiters();
        // laisse les tâches bloquantes se terminer
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    // 1. Traefik en cours : le redémarrage est en conflit (409 en_conflit, message qui nomme la tâche).
    let t = soumettre(&e, "traefik-synchronisation", Value::Null)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    match go(&e).await {
        Err(TaskError::Conflict(m)) => assert!(
            m.contains(&t) && m.contains("traefik-synchronisation"),
            "{m}"
        ),
        autre => panic!("{autre:?}"),
    }
    lib(&porte).await;
    // 2. Écriture de client Keycloak en cours (famille keycloak) : refus ; autre cluster (grappe, sans la famille) accepté.
    soumettre(&e, "keycloak-application", Value::Null)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(matches!(go(&e).await, Err(TaskError::Conflict(_))));
    let g = soumettre(&e, "cluster-redemarrage", params("grappe", json!({}))).await;
    assert!(g.is_ok(), "{g:?}");
    // 3. Sens inverse : le cluster tourne, une pipeline qui le déclare est refusée (et la famille keycloak aussi).
    assert!(matches!(
        soumettre(&e, "autre-ecriture", Value::Null).await,
        Err(TaskError::Conflict(_))
    ));
    assert!(matches!(
        soumettre(&e, "traefik-synchronisation", Value::Null).await,
        Err(TaskError::Conflict(_))
    ));
    lib(&porte).await;
    e.runs
        .wait_finished(&g.unwrap(), Duration::from_secs(36_000))
        .await
        .unwrap();
    // 4. Sauvegardes : en conflit seulement avec des ressources à impact ; dépôt : toujours autorisé.
    soumettre(&e, "sauvegardes-sync", Value::Null)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(
        soumettre(&e, "cluster-redemarrage", params("grappe", json!({})))
            .await
            .is_ok(),
        "sans impact : autorisé"
    );
    lib(&porte).await;
    e.runs
        .wait_finished(
            &soumettre(&e, "depot-synchronisation", Value::Null)
                .await
                .unwrap(),
            Duration::from_secs(10),
        )
        .await
        .ok();
}

#[tokio::test(start_paused = true)]
async fn conflits_du_redemarrage_utilisent_le_snapshot_valide() {
    let porte = Arc::new(tokio::sync::Notify::new());
    let e = env(
        vec![def("grappe", TROIS)],
        ModeEcriture::Ecriture,
        vec![Arc::new(Bloquante {
            id: "sauvegardes-sync",
            conflits: vec![],
            porte: porte.clone(),
        })],
    );
    let snapshot = e.svc.snapshot_redemarrage("grappe").await.unwrap();
    soumettre(&e, "sauvegardes-sync", Value::Null)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    {
        let mut defs = e.depot.lus.lock().unwrap();
        for r in &mut defs
            .clusters
            .get_mut("grappe")
            .unwrap()
            .membres
            .get_mut("a")
            .unwrap()
            .ressources
        {
            r.impact = None;
        }
    }
    e.svc.rafraichir().await;
    let result = e
        .runs
        .submit_cluster_avec_snapshot(
            Trigger {
                kind: "manual".into(),
                actor: "ludwig".into(),
            },
            params("grappe", json!({"groupes_optionnels": ["database"]})),
            snapshot,
        )
        .await;
    assert!(matches!(result, Err(TaskError::Conflict(_))));
    assert!(actions(&e).is_empty());
    porte.notify_waiters();
}

#[tokio::test]
async fn preparation_step_up_valide_sans_creer_de_tache() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    charger(&e).await;
    let p = params("grappe", json!({}));
    assert_eq!(
        e.runs
            .preparer_action_step_up("cluster-redemarrage", &p)
            .unwrap(),
        p
    );
    let mut sans_mot = p.clone();
    sans_mot.as_object_mut().unwrap().remove("confirmation");
    assert_eq!(
        e.runs
            .preparer_intention_step_up("cluster-redemarrage", &sans_mot)
            .unwrap(),
        sans_mot
    );
    assert!(matches!(
        e.runs
            .preparer_action_step_up("cluster-redemarrage", &sans_mot),
        Err(TaskError::Invalid(_))
    ));
    assert_eq!(
        e.runs
            .preparer_intention_step_up("cluster-redemarrage", &p)
            .unwrap(),
        sans_mot
    );
    assert!(matches!(
        e.runs.preparer_action_step_up(
            "cluster-redemarrage",
            &params("grappe", json!({"confirmation":"incorrecte"}))
        ),
        Err(TaskError::Invalid(_))
    ));
    assert!(matches!(
        e.runs.preparer_action_step_up(
            "cluster-redemarrage",
            &params("grappe", json!({"apercu":true}))
        ),
        Err(TaskError::Forbidden(_))
    ));
    assert!(matches!(
        e.runs
            .preparer_action_step_up("cluster-lecture", &json!({"cluster":"grappe"})),
        Err(TaskError::Forbidden(_))
    ));
    assert!(e.store.0.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn un_seul_redemarrage_par_cluster_mais_deux_clusters_en_parallele() {
    let e = env(
        vec![def("keycloak", KEYCLOAK), def("grappe", TROIS)],
        ModeEcriture::Ecriture,
        vec![],
    );
    let a = soumettre(&e, "cluster-redemarrage", params("keycloak", json!({})))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(matches!(
        soumettre(&e, "cluster-redemarrage", params("keycloak", json!({}))).await,
        Err(TaskError::Busy(_))
    ));
    let b = soumettre(&e, "cluster-redemarrage", params("grappe", json!({})))
        .await
        .unwrap();
    // Les lectures et les aperçus restent parallèles.
    assert!(
        soumettre(&e, "cluster-lecture", json!({"cluster": "keycloak"}))
            .await
            .is_ok()
    );
    for id in [a, b] {
        let r = e
            .runs
            .wait_finished(&id, Duration::from_secs(36_000))
            .await
            .unwrap();
        assert_eq!(r.status, RunStatus::Succeeded);
    }
}

// ---------------------------------------------------------------- surveillance après opération (lecture seule)

const MIN: Duration = Duration::from_secs(60);

#[tokio::test(start_paused = true)]
async fn surveillance_relit_toutes_les_15_min_pendant_2_h_puis_s_arrete() {
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    let r = lancer(&e, params("keycloak", json!({}))).await;
    assert_eq!(r.status, RunStatus::Succeeded);
    let commandes = e.monde.commandes().len();
    tokio::time::sleep(Duration::from_secs(5)).await;
    // Relecture immédiate, puis la suivante seulement 15 min plus tard.
    let s = e.svc.surveillance("keycloak").unwrap();
    assert!(s.active);
    assert_eq!((s.intervalle_min, s.duree_min), (15, 120));
    assert_eq!(s.historique.len(), 1);
    tokio::time::sleep(14 * MIN).await;
    assert_eq!(e.svc.surveillance("keycloak").unwrap().historique.len(), 1);
    tokio::time::sleep(MIN).await;
    assert_eq!(e.svc.surveillance("keycloak").unwrap().historique.len(), 2);
    // 2 h : 0, 15, …, 120 min = 9 relectures, puis arrêt.
    tokio::time::sleep(110 * MIN).await;
    let s = e.svc.surveillance("keycloak").unwrap();
    assert!(!s.active);
    assert_eq!(s.historique.len(), 9, "{:?}", s.historique);
    assert!(s.historique.iter().all(|v| v.ok) && !s.alerte);
    assert_eq!(s.arret.as_deref(), Some("durée de surveillance écoulée"));
    // Lecture seule : aucune commande Coolify supplémentaire, aucun redémarrage automatique.
    assert_eq!(e.monde.commandes().len(), commandes);
}

#[tokio::test(start_paused = true)]
async fn surveillance_alerte_quand_un_controle_echoue_puis_se_retablit() {
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    lancer(&e, params("keycloak", json!({}))).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!e.svc.surveillance("keycloak").unwrap().alerte);
    e.monde.panne(KC_DATA2);
    tokio::time::sleep(15 * MIN).await;
    let s = e.svc.surveillance("keycloak").unwrap();
    assert!(s.alerte, "{:?}", s.historique);
    assert!(!s.historique[0].ok && !s.historique[0].causes.is_empty());
    let audit: Vec<String> = e
        .audit
        .dernieres(50)
        .unwrap()
        .iter()
        .map(|x| format!("{}:{}", x.entree.action, x.entree.resultat))
        .collect();
    assert!(
        audit.contains(&"cluster.surveillance:alerte".to_string()),
        "{audit:?}"
    );
    e.monde.reparer(KC_DATA2);
    tokio::time::sleep(15 * MIN).await;
    let s = e.svc.surveillance("keycloak").unwrap();
    assert!(!s.alerte && s.historique[0].ok);
}

#[tokio::test(start_paused = true)]
async fn surveillance_desactivee_par_duree_zero_et_jamais_apres_un_apercu() {
    let t = KEYCLOAK.replace("seuils:", "surveillance: { duree_min: 0 }\nseuils:");
    let e = env(vec![def("keycloak", &t)], ModeEcriture::Ecriture, vec![]);
    lancer(&e, params("keycloak", json!({}))).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(e.svc.surveillance("keycloak").is_none());
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    lancer(&e, params("keycloak", json!({"apercu": true}))).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(e.svc.surveillance("keycloak").is_none());
}

#[tokio::test(start_paused = true)]
async fn surveillance_personnalisee_et_arretee_par_une_nouvelle_operation() {
    let t = KEYCLOAK.replace(
        "seuils:",
        "surveillance: { intervalle_min: 5, duree_min: 30 }\nseuils:",
    );
    let e = env(vec![def("keycloak", &t)], ModeEcriture::Ecriture, vec![]);
    lancer(&e, params("keycloak", json!({}))).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(e.svc.surveillance("keycloak").unwrap().intervalle_min, 5);
    tokio::time::sleep(6 * MIN).await;
    assert_eq!(e.svc.surveillance("keycloak").unwrap().historique.len(), 2);
    // Une nouvelle opération arrête l'ancienne surveillance, puis en lance une neuve.
    let id = e
        .runs
        .submit(
            "cluster-redemarrage",
            Trigger {
                kind: "manual".into(),
                actor: "ludwig".into(),
            },
            params("keycloak", json!({})),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let s = e.svc.surveillance("keycloak").unwrap();
    assert!(!s.active);
    assert_eq!(s.arret.as_deref(), Some("une nouvelle opération a démarré"));
    e.runs
        .wait_finished(&id, Duration::from_secs(36_000))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let s = e.svc.surveillance("keycloak").unwrap();
    assert!(s.active && s.run_id == id && s.historique.len() == 1);
}

#[tokio::test(start_paused = true)]
async fn apercu_avec_avertissements_est_un_succes_sans_ecriture() {
    // « Automatic Deploy » non vérifiable : avertissement, jamais un échec ; l'aperçu n'écrit rien.
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    for u in ["u-srv/a/web", "u-srv/b/web", "u-srv/c/web"] {
        e.monde.deploiement_auto(u, None);
    }
    let r = lancer(&e, params("grappe", json!({"apercu": true}))).await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    let rep = r.report.unwrap();
    assert!(rep
        .findings
        .iter()
        .any(|f| f.message.contains("Automatic Deploy")));
    assert!(rep.findings.iter().all(|f| f.severity != Severity::Error));
    assert_eq!(rep.result["apercu"], true);
    assert!(actions(&e).is_empty());
}

#[tokio::test(start_paused = true)]
async fn keycloak_groupe_database_exclu_par_defaut_impact_sur_la_primaire_seulement() {
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    // Par défaut : les bases ne sont pas touchées.
    let r = lancer(&e, params("keycloak", json!({}))).await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    assert!(!actions(&e).iter().any(|a| a.contains("database")));
    // Avec le groupe : project (réplique, sans impact) puis data2 (primaire, impact), bases après le service de chaque membre.
    let e = env(
        vec![def("keycloak", KEYCLOAK)],
        ModeEcriture::Ecriture,
        vec![],
    );
    let r = lancer(
        &e,
        params(
            "keycloak",
            json!({"apercu": true, "groupes_optionnels": ["database"]}),
        ),
    )
    .await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    let m = r.report.unwrap().result["membres"].clone();
    assert_eq!(m[0]["id"], "project");
    assert_eq!(
        m[0]["stacks"],
        json!(["project/keycloak/keycloak", "project/keycloak/database"])
    );
    assert!(m[0]["impact"].is_null());
    assert_eq!(m[1]["id"], "data2");
    assert_eq!(m[1]["impact"], true);
}

fn claims_gh() -> deployer_domain::deploy::Claims {
    deployer_domain::deploy::Claims {
        repository: "silvainlud/cloud-infra".into(),
        git_ref: "refs/heads/main".into(),
        environment: "production".into(),
        job_workflow_ref:
            "silvainlud/cloud-infra/.github/workflows/deploy-keycloak.yml@refs/heads/main".into(),
        actor: "ludwig".into(),
        ..Default::default()
    }
}

#[tokio::test(start_paused = true)]
async fn action_github_groupes_au_choix_de_l_appelant_liste_blanche_et_garde_fous() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    charger(&e).await;
    let p = "cluster-redemarrage-github";
    let envoyer = |cl, params| {
        let runs = e.runs.clone();
        async move { runs.submit_github(p, cl, params).await }
    };
    // Garde-fous : confirmation forte exigée, groupe inconnu refusé, workflow hors liste blanche refusé.
    let sans = envoyer(claims_gh(), json!({"cluster": "grappe"})).await;
    assert!(matches!(sans, Err(TaskError::Invalid(_))), "{sans:?}");
    let inconnu = envoyer(
        claims_gh(),
        json!({"cluster": "grappe", "confirmation_forte": true, "groupes_optionnels": ["zzz"]}),
    )
    .await;
    assert!(matches!(inconnu, Err(TaskError::Invalid(_))), "{inconnu:?}");
    let mut autre = claims_gh();
    autre.job_workflow_ref =
        "silvainlud/cloud-infra/.github/workflows/autre.yml@refs/heads/main".into();
    let refus = envoyer(
        autre,
        json!({"cluster": "grappe", "confirmation_forte": true}),
    )
    .await;
    assert!(matches!(refus, Err(TaskError::Forbidden(_))), "{refus:?}");
    // Une tâche d'interface ne peut pas lancer la pipeline GitHub.
    let ui = e
        .runs
        .submit(
            p,
            Trigger {
                kind: "manual".into(),
                actor: "x".into(),
            },
            json!({"cluster": "grappe"}),
        )
        .await;
    assert!(ui.is_err());
    // Sans groupe : bases et caches ne sont pas touchés ; avec « redis » : inclus.
    let id = envoyer(
        claims_gh(),
        json!({"cluster": "grappe", "confirmation_forte": true}),
    )
    .await
    .unwrap();
    let r = e
        .runs
        .wait_finished(&id, Duration::from_secs(36_000))
        .await
        .unwrap();
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    assert!(!actions(&e)
        .iter()
        .any(|a| a.contains("redis") || a.contains("/db")));
    let id = envoyer(
        claims_gh(),
        json!({"cluster": "grappe", "confirmation_forte": true, "groupes_optionnels": ["redis"]}),
    )
    .await
    .unwrap();
    let r = e
        .runs
        .wait_finished(&id, Duration::from_secs(36_000))
        .await
        .unwrap();
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    assert!(actions(&e).iter().any(|a| a.contains("redis")));
    assert!(!actions(&e).iter().any(|a| a.contains("/db")));
}

#[tokio::test(start_paused = true)]
async fn action_github_refusee_hors_mode_ecriture_sans_liste_blanche() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Lecture, vec![]);
    charger(&e).await;
    let r = e
        .runs
        .submit_github(
            "cluster-redemarrage-github",
            claims_gh(),
            json!({"cluster": "grappe", "confirmation_forte": true}),
        )
        .await;
    assert!(matches!(r, Err(TaskError::Forbidden(_))), "{r:?}");
    // L'aperçu reste permis en lecture.
    assert!(e
        .runs
        .submit_github(
            "cluster-redemarrage-github",
            claims_gh(),
            json!({"cluster": "grappe", "apercu": true})
        )
        .await
        .is_ok());
    // Définition sans bloc github : refus.
    let sans = TROIS.replace("github:\n  depots: [silvainlud/cloud-infra]\n  refs: [refs/heads/main]\n  environnements: [production]\n  workflows: [\".github/workflows/deploy-keycloak.yml@refs/heads/main\"]\n", "");
    assert!(!sans.contains("github:"));
    let e = env(vec![def("grappe", &sans)], ModeEcriture::Ecriture, vec![]);
    charger(&e).await;
    let r = e
        .runs
        .submit_github(
            "cluster-redemarrage-github",
            claims_gh(),
            json!({"cluster": "grappe", "confirmation_forte": true}),
        )
        .await;
    assert!(matches!(r, Err(TaskError::Forbidden(_))), "{r:?}");
}

#[tokio::test(start_paused = true)]
async fn redemarrer_redeploie_et_suit_chaque_deploiement_jusqu_a_son_etat_final() {
    let e = env(vec![def("grappe", TROIS)], ModeEcriture::Ecriture, vec![]);
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Succeeded, "{:?}", r.report);
    // Chaque ressource a reçu un déploiement Coolify (jamais un simple restart) et chaque déploiement a été suivi.
    assert!(
        actions(&e).iter().all(|a| a.ends_with(":deployer")),
        "{:?}",
        actions(&e)
    );
    assert!(r
        .events
        .iter()
        .any(|x| x.message.contains("déploiement dep-") || x.message.contains("déploiement")));
    assert!(etape(&r, "Membre c : action Coolify")
        .detail
        .contains("redéployée(s) dans Coolify"));
    // L'audit dit que « redémarrer » redéploie.
    assert!(e
        .audit
        .dernieres(50)
        .unwrap()
        .iter()
        .any(|x| x.entree.action == "cluster.demarrage"
            && x.entree.diff_redige.contains("redéploiement Coolify")));
}

#[tokio::test(start_paused = true)]
async fn deploiement_en_echec_arrete_au_premier_membre_sans_toucher_les_suivants() {
    let (e, r) = echec(ComportementMonde::DeploiementEchoue, "u-srv/b/web").await;
    assert_eq!(r.status, RunStatus::Failed);
    assert!(r.report.unwrap().summary.contains("déploiement failed"));
    // Échec fatal du déploiement : une seule tentative, jamais de relance, les membres suivants ne sont jamais appelés.
    assert_eq!(e.monde.appels("u-srv/b/web"), 1);
    assert_eq!(e.monde.appels("u-srv/a/web"), 0);
}

#[tokio::test(start_paused = true)]
async fn deploiement_trop_long_echoue_au_delai_coolify() {
    let court = TROIS.replace("coolify: 120", "coolify: 5");
    let e = env(vec![def("grappe", &court)], ModeEcriture::Ecriture, vec![]);
    e.monde
        .arret("u-srv/c/web", std::time::Duration::from_secs(600));
    let r = lancer(&e, params("grappe", json!({}))).await;
    assert_eq!(r.status, RunStatus::Failed);
    assert_eq!(e.monde.appels("u-srv/b/web"), 0);
}
