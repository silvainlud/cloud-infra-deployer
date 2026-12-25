//! Gestionnaire Traefik de bout en bout : faux Coolify qui exécute réellement le writer sur des dossiers temporaires.
//! Cas portés de `internal/traefik/{traefik,proxy}_test.go`.

use chrono::{DateTime, TimeZone, Utc};
use deployer_adapters::FakeTraefikCoolify;
use deployer_application::traefik::{
    LotCible, Operation, ProxyRequest, SyncRequest, TraefikCoolify, TraefikError, TraefikManager,
    STATE_FAILED, STATE_RUNNING, STATE_SUCCEEDED,
};
use deployer_domain::traefik::TraefikConfig;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CFG: &str = r#"
version: 1
projet_coolify: "proj12345678"
environnement: production
image: ghcr.io/silvainlud/traefik-writer:v1.0.0
cibles:
  project: { serveur: "srvproject01" }
  data2: { serveur: "srvdata2000" }
depots: [silvainlud/cloud-infra]
refs: [refs/heads/main]
environnements: [infra-traefik]
workflows: [".github/workflows/sync-traefik.yml@refs/heads/main"]
historique: 3
proxy:
  workflows: [".github/workflows/sync-proxy.yml@refs/heads/main"]
  environnements: [infra-proxy]
  ordre: [data2, project]
  cibles:
    data2: { binds_hote: ["/home/ludwig/ca-pc-perso.crt"] }
    project: { ports: ["8080:8080"] }
"#;

const TESTDATA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../legacy-go/internal/traefik/testdata"
);

fn testdata(name: &str) -> String {
    std::fs::read_to_string(format!("{TESTDATA}/{name}")).unwrap()
}

struct Env {
    m: Arc<TraefikManager>,
    f: Arc<FakeTraefikCoolify>,
    state: tempfile::TempDir,
    _root: tempfile::TempDir,
}

fn setup() -> Env {
    setup_with(CFG)
}

fn setup_with(cfg: &str) -> Env {
    let root = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let f = Arc::new(FakeTraefikCoolify::new(root.path(), 3));
    let cfg = TraefikConfig::parse(cfg).unwrap();
    let mut m = TraefikManager::new(cfg, f.clone(), Some(state.path().to_path_buf()));
    m.interval = Duration::from_millis(1);
    m.proxy_timeout = Some(Duration::from_millis(300));
    m.proxy_stability = Some(Duration::from_millis(20));
    Env {
        m: Arc::new(m),
        f,
        state,
        _root: root,
    }
}

async fn wait(m: &Arc<TraefikManager>, id: &str) -> Operation {
    for _ in 0..3000 {
        if let Some(o) = m.get(id) {
            if o.state != STATE_RUNNING {
                return o;
            }
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("opération non terminée");
}

fn req(commit: &str, per_target: &[(&str, &[(&str, &str)])]) -> SyncRequest {
    SyncRequest {
        commit: commit.into(),
        targets: per_target
            .iter()
            .map(|(t, files)| {
                (
                    t.to_string(),
                    LotCible {
                        files: files
                            .iter()
                            .map(|(n, c)| (n.to_string(), c.as_bytes().to_vec()))
                            .collect(),
                    },
                )
            })
            .collect(),
    }
}

fn same(commit: &str, files: &[(&str, &str)]) -> SyncRequest {
    req(commit, &[("project", files), ("data2", files)])
}

fn read(p: std::path::PathBuf) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

#[tokio::test]
async fn both_targets_are_synchronized_and_the_service_is_deleted() {
    let e = setup();
    let (op, replay) =
        e.m.synchronize(same("abc1234", &[("a.yml", "http: {}\n")]))
            .unwrap();
    assert!(!replay);
    let o = wait(&e.m, &op.id).await;
    assert_eq!(o.state, STATE_SUCCEEDED, "{o:?}");
    for srv in ["srvproject01", "srvdata2000"] {
        assert_eq!(read(e.f.dirs(srv).0.join("a.yml")), "http: {}\n", "{srv}");
    }
    assert!(e.f.services().is_empty() && e.f.deleted().len() == 2);
    for (n, c) in &o.targets {
        assert!(
            c.service_deleted && c.result.as_ref().is_some_and(|r| r.first),
            "{n}: {c:?}"
        );
    }
}

#[tokio::test]
async fn only_one_operation_at_a_time_and_identical_requests_are_replayed() {
    let e = setup();
    e.f.block_creations();
    let (op, _) =
        e.m.synchronize(same("c1", &[("a.yml", "http: {}\n")]))
            .unwrap();
    let busy =
        e.m.synchronize(same("c2", &[("a.yml", "http: {a: 1}\n")]))
            .unwrap_err();
    assert_eq!(busy, TraefikError::Busy(op.id.clone()));
    assert!(matches!(
        e.m.restore("project", "20261222T100000Z-abc"),
        Err(TraefikError::Busy(_))
    ));
    let st = e.m.lock_state();
    assert_eq!(
        (st["verrou"].as_bool(), st["operation"].as_str()),
        (Some(true), Some(op.id.as_str()))
    );
    let (op2, replay) =
        e.m.synchronize(same("c1", &[("a.yml", "http: {}\n")]))
            .unwrap();
    assert!(replay && op2.id == op.id);
    e.f.unblock();
    wait(&e.m, &op.id).await;
    assert_eq!(e.m.lock_state()["verrou"], false);
    assert!(
        !e.state.path().join("traefik.lock").exists(),
        "fichier de verrou restant"
    );
    let (op3, _) =
        e.m.synchronize(same("c3", &[("a.yml", "http: {b: 2}\n")]))
            .unwrap();
    wait(&e.m, &op3.id).await;
}

#[tokio::test]
async fn the_lock_expires_after_the_lease() {
    let root = tempfile::tempdir().unwrap();
    let f = Arc::new(FakeTraefikCoolify::new(root.path(), 3));
    let now: Arc<Mutex<DateTime<Utc>>> = Arc::new(Mutex::new(
        Utc.with_ymd_and_hms(2026, 12, 22, 10, 0, 0).unwrap(),
    ));
    let clock = now.clone();
    let mut m = TraefikManager::new(TraefikConfig::parse(CFG).unwrap(), f.clone(), None)
        .with_clock(Arc::new(move || *clock.lock().unwrap()));
    m.interval = Duration::from_millis(1);
    let lease = m.sync_lease;
    let m = Arc::new(m);
    f.block_creations();
    let (op1, _) = m
        .synchronize(same("c1", &[("a.yml", "http: {}\n")]))
        .unwrap();
    assert!(m
        .synchronize(same("c2", &[("a.yml", "http: {a: 1}\n")]))
        .is_err());
    *now.lock().unwrap() +=
        chrono::Duration::from_std(lease).unwrap() + chrono::Duration::seconds(1);
    let (op2, _) = m
        .synchronize(same("c2", &[("a.yml", "http: {a: 1}\n")]))
        .expect("bail expiré mais verrou conservé");
    f.unblock();
    wait(&m, &op1.id).await;
    wait(&m, &op2.id).await;
}

#[tokio::test]
async fn a_creation_failure_leaves_no_lock() {
    let e = setup();
    *e.f.fail_create.lock().unwrap() = true;
    let (op, _) =
        e.m.synchronize(same("c1", &[("a.yml", "http: {}\n")]))
            .unwrap();
    let o = wait(&e.m, &op.id).await;
    assert_eq!(o.state, STATE_FAILED);
    assert!(
        o.targets["project"].error.contains("echec_coolify"),
        "{:?}",
        o.targets["project"]
    );
    assert_eq!(e.m.lock_state()["verrou"], false);
}

#[tokio::test]
async fn validation_refuses_before_any_creation() {
    let e = setup();
    for r in [
        same("c", &[("../x.yml", "a: 1\n")]),
        req("c", &[("inconnue", &[("a.yml", "a: 1\n")])]),
        SyncRequest::default(),
        same("c", &[("a.yml", "a: [b")]),
    ] {
        assert!(matches!(
            e.m.synchronize(r),
            Err(TraefikError::BadRequest(_))
        ));
    }
    assert_eq!(e.f.created(), 0);
    assert_eq!(e.m.lock_state()["verrou"], false);
}

#[tokio::test]
async fn limits_from_the_configuration_apply() {
    let e = setup_with(&format!(
        "{CFG}limites: {{ fichiers: 1, octets_par_fichier: 20, octets_total: 30 }}\n"
    ));
    assert!(
        matches!(e.m.synchronize(same("c", &[("a.yml", "http: {}\n"), ("b.yml", "http: {}\n")])), Err(TraefikError::BadRequest(m)) if m.contains("trop de fichiers"))
    );
    assert!(
        matches!(e.m.synchronize(same("c", &[("a.yml", "http: {aaaaaaaaaaaaaaaaaaaaaaaaaaaaa: 1}\n")])), Err(TraefikError::BadRequest(m)) if m.contains("trop gros"))
    );
}

#[tokio::test]
async fn restoration_goes_back_to_an_history_entry() {
    let e = setup();
    for (i, c) in ["c1", "c2"].iter().enumerate() {
        let (op, _) =
            e.m.synchronize(same(c, &[("a.yml", &format!("http: {{v: {}}}\n", i + 1))]))
                .unwrap();
        wait(&e.m, &op.id).await;
    }
    let (target, history) = e.f.dirs("srvproject01");
    let ids = deployer_adapters::FsWriter::new(target.clone(), history, 3)
        .list()
        .unwrap();
    let op = e.m.restore("project", &ids[0]).unwrap();
    let o = wait(&e.m, &op.id).await;
    assert_eq!(o.state, STATE_SUCCEEDED, "{:?}", o.targets["project"]);
    assert_eq!(read(target.join("a.yml")), "http: {v: 1}\n");
    assert!(matches!(
        e.m.restore("inconnue", &ids[0]),
        Err(TraefikError::BadRequest(_))
    ));
}

#[tokio::test]
async fn orphan_services_are_swept_at_startup_and_foreign_ones_are_kept() {
    let e = setup();
    e.f.add_service("orphelin1", "traefik-sync-project-abc");
    e.f.add_service("autre", "headscale");
    std::fs::write(e.state.path().join("traefik.lock"), "{}").unwrap();
    e.m.recover().await.unwrap();
    let names: Vec<String> = e.f.services().into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["headscale"]);
    assert!(!e.state.path().join("traefik.lock").exists());
}

#[tokio::test]
async fn different_batches_per_target_and_targeted_deletions() {
    let e = setup();
    let both = [("private-app.yaml", "http: {p: 1}\n")];
    let (op, _) =
        e.m.synchronize(req(
            "c1",
            &[
                (
                    "project",
                    &[both[0], ("dashboard.yaml", "http: {instance: project}\n")],
                ),
                (
                    "data2",
                    &[
                        both[0],
                        ("dashboard.yaml", "http: {instance: data2}\n"),
                        ("auth.silvain.eu.yml", "http: {auth: 1}\n"),
                    ],
                ),
            ],
        ))
        .unwrap();
    assert_eq!(wait(&e.m, &op.id).await.state, STATE_SUCCEEDED);
    let (cp, cd) = (e.f.dirs("srvproject01").0, e.f.dirs("srvdata2000").0);
    assert_eq!(
        read(cp.join("dashboard.yaml")),
        "http: {instance: project}\n"
    );
    assert_eq!(read(cd.join("dashboard.yaml")), "http: {instance: data2}\n");
    assert!(!cp.join("auth.silvain.eu.yml").exists() && cd.join("auth.silvain.eu.yml").exists());
    // retrait d'un fichier propre à data2 : supprimé sur data2 seulement
    let (op2, _) =
        e.m.synchronize(req(
            "c2",
            &[
                (
                    "project",
                    &[both[0], ("dashboard.yaml", "http: {instance: project}\n")],
                ),
                (
                    "data2",
                    &[both[0], ("dashboard.yaml", "http: {instance: data2}\n")],
                ),
            ],
        ))
        .unwrap();
    let o2 = wait(&e.m, &op2.id).await;
    assert_eq!(
        o2.targets["data2"].result.as_ref().unwrap().deleted.len(),
        1
    );
    assert!(o2.targets["project"]
        .result
        .as_ref()
        .unwrap()
        .deleted
        .is_empty());
    // une cible seule peut être synchronisée sans toucher l'autre
    let (op3, _) =
        e.m.synchronize(req(
            "c3",
            &[("project", &[("private-app.yaml", "http: {p: 2}\n")])],
        ))
        .unwrap();
    let o3 = wait(&e.m, &op3.id).await;
    assert_eq!(o3.targets.len(), 1);
    assert_eq!(read(cd.join("private-app.yaml")), "http: {p: 1}\n");
}

#[tokio::test]
async fn a_writer_failure_is_reported_with_its_message_and_the_service_is_still_deleted() {
    let e = setup();
    // fichier manuel homonyme après une première synchro : le writer refuse
    let (op, _) =
        e.m.synchronize(same("c1", &[("a.yml", "http: {}\n")]))
            .unwrap();
    wait(&e.m, &op.id).await;
    std::fs::write(
        e.f.dirs("srvproject01").0.join("b.yml"),
        "http: {manuel: 1}\n",
    )
    .unwrap();
    let (op2, _) =
        e.m.synchronize(same(
            "c2",
            &[("a.yml", "http: {}\n"), ("b.yml", "http: {depot: 1}\n")],
        ))
        .unwrap();
    let o = wait(&e.m, &op2.id).await;
    assert_eq!(o.state, STATE_FAILED);
    assert!(
        o.targets["project"].error.contains("n'est pas géré"),
        "{:?}",
        o.targets["project"]
    );
    assert_eq!(o.targets["data2"].state, STATE_SUCCEEDED);
    assert!(o.targets["project"].service_deleted && e.f.services().is_empty());
}

#[tokio::test]
async fn a_missing_result_times_out_and_still_deletes_the_service() {
    let root = tempfile::tempdir().unwrap();
    let f = Arc::new(FakeTraefikCoolify::new(root.path(), 3));
    let mut m = TraefikManager::new(TraefikConfig::parse(CFG).unwrap(), f.clone(), None);
    m.interval = Duration::from_millis(1);
    m.target_timeout = Some(Duration::from_millis(50));
    let m = Arc::new(m);
    *f.no_logs.lock().unwrap() = true;
    let (op, _) = m
        .synchronize(same("c1", &[("a.yml", "http: {}\n")]))
        .unwrap();
    let o = wait(&m, &op.id).await;
    assert_eq!(o.state, STATE_FAILED);
    assert!(
        o.targets["project"].error.contains("delai_depasse"),
        "{:?}",
        o.targets["project"]
    );
    assert!(o.targets["project"].service_deleted && f.services().is_empty());
}

// ---- volet proxy ----

fn proxy_env() -> Env {
    let e = setup();
    e.f.set_proxy("srvproject01", &testdata("project.compose.yaml"), "running");
    e.f.set_proxy("srvdata2000", &testdata("data2.compose.yaml"), "running");
    e
}

fn bump(compose: &str) -> String {
    compose.replacen("traefik:v3.8", "traefik:v3.8.1", 1)
}

fn proxy_req(commit: &str, c: &[(&str, String)]) -> ProxyRequest {
    ProxyRequest {
        commit: commit.into(),
        configurations: c
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect::<BTreeMap<_, _>>(),
    }
}

#[test]
fn the_real_proxy_composes_are_valid_and_cross_target_ones_are_refused() {
    let cfg = TraefikConfig::parse(CFG).unwrap();
    let p = cfg.proxy.as_ref().unwrap();
    for c in ["project", "data2"] {
        assert_eq!(
            p.validate_compose(c, &testdata(&format!("{c}.compose.yaml"))),
            Ok(()),
            "{c}"
        );
    }
    assert!(p
        .validate_compose("project", &testdata("data2.compose.yaml"))
        .is_err());
    let with_8080 = testdata("data2.compose.yaml").replacen("#- '8080:8080'", "- '8080:8080'", 1);
    assert!(
        p.validate_compose("data2", &with_8080).is_err(),
        "port 8080 accepté sur data2"
    );
}

#[test]
fn proxy_validation_refusals_on_the_real_compose() {
    let cfg = TraefikConfig::parse(CFG).unwrap();
    let p = cfg.proxy.as_ref().unwrap();
    let base = testdata("project.compose.yaml");
    let cases: Vec<(&str, String)> = vec![
        ("image latest", base.replacen("traefik:v3.8", "traefik:latest", 1)),
        ("autre image", base.replacen("traefik:v3.8", "evil/traefik:v3.8", 1)),
        ("api insecure", base.replacen("--api.insecure=false", "--api.insecure=true", 1)),
        ("sans fournisseur fichier", base.replacen("--providers.file.watch=true", "--providers.file.watch=false", 1)),
        ("port inattendu", base.replacen("- '8080:8080'", "- '2375:2375'", 1)),
        ("volume hôte inconnu", base.replacen("- '/var/run/docker.sock:/var/run/docker.sock:ro'", "- '/var/run/docker.sock:/var/run/docker.sock:ro'\n      - '/:/hote:ro'", 1)),
        ("socket en écriture", base.replacen("docker.sock:ro", "docker.sock", 1)),
        ("privileged", base.replacen("    restart: unless-stopped", "    restart: unless-stopped\n    privileged: true", 1)),
        ("réseau hôte", base.replacen("    restart: unless-stopped", "    restart: unless-stopped\n    network_mode: host", 1)),
        ("secret en clair", base.replacen("- '--api.insecure=false'", "- '--api.insecure=false'\n      - '--certificatesresolvers.x.acme.dnschallenge.token=abc'", 1)),
        ("label traefik", base.replacen("- traefik.enable=false", "- traefik.enable=true", 1)),
        ("deux services", format!("{base}  autre:\n    image: alpine\n")),
        ("nom de projet", base.replacen("name: coolify-proxy", "name: autre", 1)),
        ("yaml cassé", "name: [".into()),
    ];
    for (name, c) in cases {
        assert!(
            p.validate_compose("project", &c).is_err(),
            "{name} : refus attendu"
        );
    }
}

#[tokio::test]
async fn proxy_is_applied_in_order_with_a_backup_then_replay_is_unchanged() {
    let e = proxy_env();
    let new = |c: &str| bump(&testdata(&format!("{c}.compose.yaml")));
    let op =
        e.m.update_proxy(proxy_req(
            "abc1234",
            &[("project", new("project")), ("data2", new("data2"))],
        ))
        .unwrap();
    let o = wait(&e.m, &op.id).await;
    assert_eq!(
        o.state, STATE_SUCCEEDED,
        "{:?} {:?}",
        o.targets["data2"], o.targets["project"]
    );
    let order: Vec<String> = e.f.proxy_writes().into_iter().map(|(s, _)| s).collect();
    assert_eq!(
        order,
        ["srvdata2000", "srvproject01"],
        "data2 d'abord attendu"
    );
    for (n, c) in &o.targets {
        let p = c.proxy.as_ref().unwrap();
        assert!(p.state == "applique" && !p.backup.is_empty(), "{n}: {p:?}");
    }
    let dir = e.state.path().join("proxy-historique/data2");
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    assert_eq!(
        std::fs::read_to_string(files[0].path()).unwrap(),
        testdata("data2.compose.yaml"),
        "la sauvegarde n'est pas l'ancienne configuration"
    );
    // rejeu : identique à l'actuelle → aucune écriture ni redémarrage
    let before = (e.f.proxy_writes().len(), e.f.proxy_restarts().len());
    let op2 =
        e.m.update_proxy(proxy_req("abc1234", &[("data2", new("data2"))]))
            .unwrap();
    let o2 = wait(&e.m, &op2.id).await;
    assert_eq!(
        o2.targets["data2"].proxy.as_ref().unwrap().state,
        "inchange"
    );
    assert_eq!(
        before,
        (e.f.proxy_writes().len(), e.f.proxy_restarts().len())
    );
}

#[tokio::test]
async fn proxy_automatic_rollback_leaves_the_next_target_untouched() {
    let e = proxy_env();
    let old = testdata("data2.compose.yaml");
    let broken = old.replacen("traefik:v3.8", "traefik:v3.9", 1);
    let op =
        e.m.update_proxy(proxy_req(
            "c",
            &[
                ("data2", broken),
                ("project", bump(&testdata("project.compose.yaml"))),
            ],
        ))
        .unwrap();
    let o = wait(&e.m, &op.id).await;
    let d = &o.targets["data2"];
    assert_eq!(o.state, STATE_FAILED);
    assert_eq!(d.proxy.as_ref().unwrap().state, "annule");
    assert!(d.error.contains("restaurée"), "{}", d.error);
    assert_eq!(
        e.f.proxy_configuration("srvdata2000"),
        old,
        "ancienne configuration non restaurée"
    );
    assert!(e.f.proxy_writes().iter().all(|(s, _)| s != "srvproject01"));
    assert!(o.targets["project"].error.contains("non exécuté"));
    assert_eq!(e.m.lock_state()["verrou"], false);
}

#[tokio::test]
async fn proxy_failed_restoration_is_critical_and_keeps_the_backup_name() {
    let e = proxy_env();
    *e.f.fail_restore_write.lock().unwrap() = true;
    e.f.set_proxy("srvdata2000", &testdata("data2.compose.yaml"), "running");
    // une première écriture doit avoir eu lieu pour que le refus vise la restauration : elle précède dans la même opération
    let broken = testdata("data2.compose.yaml").replacen("traefik:v3.8", "traefik:v3.9", 1);
    // le faux ne refuse qu'après une première écriture : on en simule une préalable
    e.f.write_proxy_configuration("srvdata2000", &testdata("data2.compose.yaml"))
        .await
        .unwrap();
    let op =
        e.m.update_proxy(proxy_req("c", &[("data2", broken)]))
            .unwrap();
    let o = wait(&e.m, &op.id).await;
    let d = &o.targets["data2"];
    assert_eq!(d.proxy.as_ref().unwrap().state, "critique");
    assert!(d.error.contains("RESTAURATION IMPOSSIBLE"), "{}", d.error);
    assert!(!d.proxy.as_ref().unwrap().backup.is_empty());
}

#[tokio::test]
async fn proxy_and_files_share_the_global_lock() {
    let e = proxy_env();
    e.f.block_creations();
    let (op, _) =
        e.m.synchronize(same("c1", &[("a.yml", "http: {}\n")]))
            .unwrap();
    let r = e.m.update_proxy(proxy_req(
        "c",
        &[("data2", bump(&testdata("data2.compose.yaml")))],
    ));
    assert!(
        matches!(r, Err(TraefikError::Busy(_))),
        "409 attendu : {r:?}"
    );
    e.f.unblock();
    wait(&e.m, &op.id).await;
}

#[tokio::test]
async fn proxy_part_disabled_without_configuration() {
    let e = setup_with(CFG.split("proxy:").next().unwrap());
    assert!(matches!(
        e.m.update_proxy(proxy_req("c", &[("data2", "x".into())])),
        Err(TraefikError::BadRequest(_))
    ));
}

#[tokio::test]
async fn proxy_with_unreadable_configuration_changes_nothing() {
    let e = proxy_env();
    e.f.set_proxy("srvdata2000", "", "running");
    let op =
        e.m.update_proxy(proxy_req(
            "c",
            &[("data2", bump(&testdata("data2.compose.yaml")))],
        ))
        .unwrap();
    let o = wait(&e.m, &op.id).await;
    assert!(o.targets["data2"].error.contains("read:sensitive"));
    assert!(e.f.proxy_writes().is_empty());
}
