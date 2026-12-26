//! Deux processus (interface et proxy) sur la même base SQLite : ouverture et migration concurrentes, lecture pendant une écriture,
//! opérations et runs visibles de l'autre côté, interruption détectée sans réécriture, reprise limitée à SES lignes, verrous à bail.
//! Chaque `SqliteDb` a sa propre connexion au fichier : c'est le même cas qu'avec deux processus.

use chrono::{Duration, Utc};
use deployer_adapters::{SqliteDb, SqliteOperationStore, SqliteRunStore};
use deployer_application::operations::OperationStore;
use deployer_application::RunStore;
use deployer_domain::{Run, RunStatus, Trigger};

fn file() -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("deployer.db");
    (d, p)
}

fn open(p: &std::path::Path, instance: &str) -> SqliteDb {
    SqliteDb::open(p).unwrap().with_instance(instance)
}

fn running_run(id: &str) -> Run {
    Run::new(
        id.into(),
        "deploiement",
        Trigger {
            kind: "github".into(),
            actor: "o".into(),
        },
        Utc::now(),
    )
}

fn op_json(id: &str, state: &str) -> String {
    format!(
        r#"{{"id":"{id}","type":"synchronisation","etat":"{state}","debut":"{}","cibles":{{"data2":{{"etat":"{state}","erreur":"","service_supprime":false}}}}}}"#,
        Utc::now().to_rfc3339()
    )
}

#[test]
fn concurrent_opens_migrate_once_and_all_succeed() {
    let (_d, p) = file();
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let p = p.clone();
            std::thread::spawn(move || open(&p, &format!("p{i}")).schema_version().unwrap())
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap(), 10);
    }
}

#[test]
fn a_database_newer_than_the_binary_is_refused_clearly() {
    let (_d, p) = file();
    let db = open(&p, "a");
    db.lock_for_tests()
        .execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (99, 'futur', 'x')",
            [],
        )
        .unwrap();
    drop(db);
    let e = SqliteDb::open(&p).err().expect("refus").to_string();
    assert!(
        e.contains("version 99") && e.contains("plus récente"),
        "{e}"
    );
}

#[test]
fn reads_succeed_while_the_other_process_writes() {
    let (_d, p) = file();
    let writer = open(&p, "gateway");
    let reader = open(&p, "ui");
    let ws = SqliteOperationStore::new(writer);
    let rs = SqliteOperationStore::new(reader);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let s2 = stop.clone();
    let h = std::thread::spawn(move || {
        let mut i = 0;
        while !s2.load(std::sync::atomic::Ordering::Relaxed) {
            ws.save(
                "traefik",
                &format!("op{}", i % 50),
                Utc::now(),
                &op_json("x", "reussi"),
            );
            i += 1;
        }
        i
    });
    for _ in 0..200 {
        let _ = rs.load_view("traefik", 100);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(h.join().unwrap() > 0);
    assert!(!rs.load_view("traefik", 100).is_empty());
}

#[test]
fn an_operation_of_the_other_process_is_visible_and_foreign() {
    let (_d, p) = file();
    let gateway = SqliteOperationStore::new(open(&p, "gateway"));
    let ui = SqliteOperationStore::new(open(&p, "ui"));
    gateway.save("traefik", "t1", Utc::now(), &op_json("t1", "en_cours"));
    let seen = ui.load_view("traefik", 10);
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0].contains(r#""etat":"en_cours""#),
        "vivante : inchangée"
    );
    assert!(ui.is_foreign("traefik", "t1"));
    assert!(!gateway.is_foreign("traefik", "t1"));
}

#[test]
fn a_running_operation_without_heartbeat_is_shown_interrupted_without_being_rewritten() {
    let (_d, p) = file();
    let gdb = open(&p, "gateway");
    let gateway = SqliteOperationStore::new(gdb.clone());
    let ui = SqliteOperationStore::new(open(&p, "ui"));
    gateway.save("traefik", "t1", Utc::now(), &op_json("t1", "en_cours"));
    let old = (Utc::now() - Duration::minutes(3)).to_rfc3339();
    gdb.lock_for_tests()
        .execute("UPDATE operations SET updated_at = ?1", [&old])
        .unwrap();
    let v: serde_json::Value = serde_json::from_str(&ui.load_view("traefik", 1)[0]).unwrap();
    assert_eq!(v["etat"], "echec");
    assert_eq!(v["cibles"]["data2"]["etat"], "echec");
    assert!(v["erreur"].as_str().unwrap().contains("interrompu"));
    // Le lecteur n'a rien réécrit.
    assert!(ui.load("traefik", 1)[0].contains(r#""etat":"en_cours""#));
    // Le battement du propriétaire la rend à nouveau vivante.
    assert_eq!(gdb.touch_alive(Utc::now()).unwrap(), 1);
    assert!(ui.load_view("traefik", 1)[0].contains(r#""etat":"en_cours""#));
}

#[tokio::test]
async fn a_running_run_of_the_other_process_is_listed_then_detected_interrupted() {
    let (_d, p) = file();
    let gdb = open(&p, "gateway");
    let gateway = SqliteRunStore::new(gdb.clone());
    let ui = SqliteRunStore::new(open(&p, "ui"));
    gateway.save(&running_run("run-1")).await.unwrap();
    let live = ui.get("run-1").await.unwrap().unwrap();
    assert_eq!(live.status, RunStatus::Running);
    let old = (Utc::now() - Duration::minutes(3)).to_rfc3339();
    gdb.lock_for_tests()
        .execute("UPDATE runs SET updated_at = ?1", [&old])
        .unwrap();
    let stale = ui.list(10).await.unwrap().remove(0);
    assert_eq!(stale.status, RunStatus::Interrupted);
    assert!(stale.events.last().unwrap().message.contains("interrompu"));
    let raw: String = gdb
        .lock_for_tests()
        .query_row("SELECT status FROM runs WHERE id = 'run-1'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(raw, "running", "le lecteur ne réécrit pas");
}

#[tokio::test]
async fn a_late_running_snapshot_never_overwrites_a_finished_run() {
    let (_d, p) = file();
    let store = SqliteRunStore::new(open(&p, "gateway"));
    let mut done = running_run("run-2");
    done.status = RunStatus::Succeeded;
    store.save(&done).await.unwrap();
    store.save(&running_run("run-2")).await.unwrap();
    assert_eq!(
        store.get("run-2").await.unwrap().unwrap().status,
        RunStatus::Succeeded
    );
}

#[tokio::test]
async fn recovery_at_startup_fails_only_the_runs_of_the_restarting_process() {
    let (_d, p) = file();
    let gdb = open(&p, "gateway");
    let udb = open(&p, "ui");
    SqliteRunStore::new(gdb.clone())
        .save(&running_run("run-g"))
        .await
        .unwrap();
    SqliteRunStore::new(udb.clone())
        .save(&running_run("run-u"))
        .await
        .unwrap();
    // L'interface redémarre.
    let udb2 = open(&p, "ui");
    assert_eq!(udb2.recover_own(Utc::now()).unwrap(), 1);
    let store = SqliteRunStore::new(udb2);
    let u = store.get("run-u").await.unwrap().unwrap();
    assert_eq!(u.status, RunStatus::Interrupted);
    assert!(u.events.last().unwrap().message.contains("redémarré"));
    assert_eq!(
        store.get("run-g").await.unwrap().unwrap().status,
        RunStatus::Running,
        "le run du proxy est intact"
    );
}

#[test]
fn named_locks_exclude_the_other_process_until_released_or_expired() {
    let (_d, p) = file();
    let g = SqliteOperationStore::new(open(&p, "gateway"));
    let u = SqliteOperationStore::new(open(&p, "ui"));
    g.acquire("sauvegardes", "op-1", 600).unwrap();
    let e = u.acquire("sauvegardes", "run-1", 600).unwrap_err();
    assert!(e.contains("déjà en cours") && e.contains("gateway"), "{e}");
    u.release("sauvegardes", "run-1"); // pas le détenteur : sans effet
    assert!(u.acquire("sauvegardes", "run-1", 600).is_err());
    g.release("sauvegardes", "op-1");
    u.acquire("sauvegardes", "run-1", 600).unwrap();
    u.release("sauvegardes", "run-1");
    // Bail expiré (processus mort sans libération) : repris.
    let gdb = open(&p, "gateway");
    gdb.try_lock_named("sauvegardes", "mort", Duration::seconds(-1), Utc::now())
        .unwrap();
    u.acquire("sauvegardes", "run-2", 600).unwrap();
}
