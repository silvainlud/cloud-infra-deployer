//! Stockage SQLite : migrations, aller-retour complet d'un run, concurrence, purge, importation des anciens JSON.

use chrono::{DateTime, Duration, TimeZone, Utc};
use deployer_adapters::{import_json, SqliteDb, SqliteDeployStateStore, SqliteRunStore};
use deployer_application::deploy::DeployStateStore;
use deployer_application::RunStore;
use deployer_domain::{
    Finding, Level, Report, Run, RunStatus, Severity, StepReport, StepStatus, Trigger,
};
use std::sync::Arc;

fn t(secs: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(1_800_000_000 + secs, 123_456_789)
        .unwrap()
}

fn full_run(id: &str, pipeline: &str, at: DateTime<Utc>) -> Run {
    let mut r = Run::new(
        id.into(),
        pipeline,
        Trigger {
            kind: "github".into(),
            actor: "octocat".into(),
        },
        at,
    );
    r.log(
        at + Duration::seconds(1),
        Level::Info,
        "lecture",
        "dépôt lu",
    );
    r.log(
        at + Duration::seconds(2),
        Level::Warn,
        "coolify",
        "équipe illisible : « x »",
    );
    r.log(at + Duration::seconds(3), Level::Error, "fin", "échec");
    r.status = RunStatus::Failed;
    r.finished_at = Some(at + Duration::seconds(4));
    r.report = Some(Report {
        summary: "1 constat".into(),
        steps: vec![StepReport {
            name: "lecture".into(),
            status: StepStatus::Warning,
            duration_ms: 1500,
            detail: "d".into(),
            ..Default::default()
        }],
        findings: vec![Finding::new(
            "code-x",
            Severity::Warning,
            "data2/immich",
            "message",
        )],
        result: serde_json::json!({"url": "https://example.test/pr/1"}),
    });
    // Entrées de la tâche : relues avec le run.
    r.params = serde_json::json!({"apply": true});
    r
}

#[tokio::test]
async fn a_full_run_round_trips_with_events_report_and_nanoseconds() {
    let store = SqliteRunStore::new(SqliteDb::open_in_memory().unwrap());
    let r = full_run("run-1", "deploiement", t(0));
    store.save(&r).await.unwrap();
    assert_eq!(store.get("run-1").await.unwrap().unwrap(), r);
    assert!(store.get("absent").await.unwrap().is_none());
    // une sauvegarde remplace les traces au lieu de les ajouter
    let mut again = r.clone();
    again.events.truncate(1);
    again.status = RunStatus::Succeeded;
    again.report = None;
    store.save(&again).await.unwrap();
    assert_eq!(store.get("run-1").await.unwrap().unwrap(), again);
    assert_eq!(store.list(10).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_impact_of_a_run_is_stored_sorted_and_unknown_stays_unknown() {
    let store = SqliteRunStore::new(SqliteDb::open_in_memory().unwrap());
    let scoped = full_run("run-impact", "p", t(0)).with_impact(Some(vec![
        "rcl".into(),
        "losc".into(),
        "losc".into(),
    ]));
    store.save(&scoped).await.unwrap();
    assert_eq!(
        store.get("run-impact").await.unwrap().unwrap().impact,
        Some(vec!["losc".to_string(), "rcl".to_string()])
    );
    // aucun impact connu (ou liste vide) : reste inconnu, jamais élargi
    store
        .save(&full_run("run-global", "p", t(1)))
        .await
        .unwrap();
    store
        .save(&full_run("run-vide", "p", t(2)).with_impact(Some(vec![])))
        .await
        .unwrap();
    assert_eq!(store.get("run-global").await.unwrap().unwrap().impact, None);
    assert_eq!(store.get("run-vide").await.unwrap().unwrap().impact, None);
}

#[tokio::test]
async fn the_parent_of_a_child_run_is_stored() {
    let store = SqliteRunStore::new(SqliteDb::open_in_memory().unwrap());
    let child = full_run("enfant", "p", t(1)).with_parent(Some("parent".into()));
    store.save(&child).await.unwrap();
    assert_eq!(
        store
            .get("enfant")
            .await
            .unwrap()
            .unwrap()
            .parent_id
            .as_deref(),
        Some("parent")
    );
}

#[tokio::test]
async fn list_is_newest_first_and_limited() {
    let store = SqliteRunStore::new(SqliteDb::open_in_memory().unwrap());
    for (i, id) in ["a", "b", "c"].iter().enumerate() {
        store
            .save(&full_run(id, "p", t(i as i64 * 10)))
            .await
            .unwrap();
    }
    let ids: Vec<String> = store
        .list(2)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, ["c", "b"]);
}

#[tokio::test]
async fn concurrent_saves_from_many_tasks_are_all_kept() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteRunStore::new(
        SqliteDb::open(dir.path().join("d.db")).unwrap(),
    ));
    let mut tasks = vec![];
    for i in 0..40 {
        let s = store.clone();
        tasks.push(tokio::spawn(async move {
            s.save(&full_run(&format!("run-{i}"), "p", t(i))).await
        }));
    }
    for j in tasks {
        j.await.unwrap().unwrap();
    }
    assert_eq!(store.list(100).await.unwrap().len(), 40);
}

#[test]
fn migrations_apply_on_an_empty_database_and_are_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.db");
    assert_eq!(SqliteDb::open(&path).unwrap().schema_version().unwrap(), 17);
    assert_eq!(SqliteDb::open(&path).unwrap().schema_version().unwrap(), 17);
    let c = rusqlite::Connection::open(&path).unwrap();
    let n: i64 = c
        .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 17);
    let mode: String = c
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[tokio::test]
async fn a_version_1_database_is_upgraded_and_keeps_its_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.db");
    {
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(include_str!("../migrations/0001_runs.sql"))
            .unwrap();
        c.execute_batch("CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL) STRICT; INSERT INTO schema_migrations VALUES (1, 'runs', '2026-01-01T00:00:00Z');").unwrap();
        c.execute(
            "INSERT INTO runs (id, pipeline, trigger_kind, trigger_actor, status, started_at) VALUES ('old', 'p', 'manual', 'a', 'succeeded', '2026-01-01T00:00:00.000000000Z')",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO runs (id, pipeline, trigger_kind, trigger_actor, status, started_at) VALUES ('ancien-deploiement', 'deploiement-application', 'manual', 'a', 'succeeded', '2026-01-01T00:00:00.000000000Z')",
            [],
        )
        .unwrap();
    }
    let db = SqliteDb::open(&path).unwrap();
    assert_eq!(db.schema_version().unwrap(), 17);
    let store = SqliteRunStore::new(db);
    // Fusion des pipelines de déploiement : l'historique de la page Applications passe sous `deploiement`.
    let fusionne = store.get("ancien-deploiement").await.unwrap().unwrap();
    assert_eq!(fusionne.pipeline, "deploiement");
    let r = store.get("old").await.unwrap().unwrap();
    assert_eq!(
        (r.status, r.trigger.actor.as_str()),
        (RunStatus::Succeeded, "a")
    );
}

#[test]
fn a_database_from_the_future_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.db");
    SqliteDb::open(&path).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO schema_migrations VALUES (99, 'futur', 'x')",
            [],
        )
        .unwrap();
    let e = SqliteDb::open(&path).err().unwrap().to_string();
    assert!(e.contains("plus récente"), "{e}");
}

#[tokio::test]
async fn purge_removes_old_runs_with_their_events_and_stale_deploy_state() {
    let db = SqliteDb::open_in_memory().unwrap();
    let store = SqliteRunStore::new(db.clone());
    let now = t(0) + Duration::days(200);
    store
        .save(&full_run("vieux", "p", now - Duration::days(91)))
        .await
        .unwrap();
    store
        .save(&full_run("recent", "p", now - Duration::days(89)))
        .await
        .unwrap();
    assert_eq!(db.purge(now, 90).unwrap(), 1);
    let ids: Vec<String> = store
        .list(10)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, ["recent"]);
    let orphans: i64 = db
        .lock_for_tests()
        .query_row(
            "SELECT COUNT(*) FROM run_events WHERE run_id = 'vieux'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(orphans, 0, "les traces suivent le run (ON DELETE CASCADE)");
    // état des déploiements : conservé 24 h
    let state = SqliteDeployStateStore::new(db.clone());
    state.save("{\"records\":{}}");
    db.purge(Utc::now() + Duration::hours(23), 90).unwrap();
    assert!(state.load().unwrap().is_some());
    db.purge(Utc::now() + Duration::hours(25), 90).unwrap();
    assert_eq!(state.load().unwrap(), None);
}

#[test]
fn deploy_state_round_trips_and_is_replaced() {
    let state = SqliteDeployStateStore::new(SqliteDb::open_in_memory().unwrap());
    assert_eq!(state.load().unwrap(), None);
    state.save("{\"a\":1}");
    state.save("{\"a\":2}");
    assert_eq!(state.load().unwrap().as_deref(), Some("{\"a\":2}"));
}

#[tokio::test]
async fn legacy_json_is_imported_once() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("runs")).unwrap();
    let r = full_run("legacy-1", "p", t(0));
    std::fs::write(
        dir.path().join("runs/legacy-1.json"),
        serde_json::to_vec_pretty(&r).unwrap(),
    )
    .unwrap();
    std::fs::write(dir.path().join("runs/casse.json"), b"{pas du json").unwrap();
    std::fs::write(dir.path().join("etat.json"), b"{\"records\":{}}").unwrap();
    let db = SqliteDb::open_in_memory().unwrap();
    let rep = import_json(&db, dir.path()).unwrap();
    assert_eq!((rep.runs, rep.skipped, rep.state), (1, 1, true));
    assert_eq!(
        SqliteRunStore::new(db.clone())
            .get("legacy-1")
            .await
            .unwrap()
            .unwrap(),
        r
    );
    assert_eq!(
        SqliteDeployStateStore::new(db.clone())
            .load()
            .unwrap()
            .as_deref(),
        Some("{\"records\":{}}")
    );
    // deuxième passage : rien (même si on ajoute un fichier ou si le run a été purgé entre-temps)
    std::fs::write(
        dir.path().join("runs/legacy-2.json"),
        serde_json::to_vec(&full_run("legacy-2", "p", t(5))).unwrap(),
    )
    .unwrap();
    assert_eq!(import_json(&db, dir.path()).unwrap(), Default::default());
    assert!(SqliteRunStore::new(db)
        .get("legacy-2")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn an_existing_run_is_not_overwritten_by_the_import() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("runs")).unwrap();
    let old = full_run("same", "p", t(0));
    std::fs::write(
        dir.path().join("runs/same.json"),
        serde_json::to_vec(&old).unwrap(),
    )
    .unwrap();
    let db = SqliteDb::open_in_memory().unwrap();
    let store = SqliteRunStore::new(db.clone());
    let mut newer = old.clone();
    newer.status = RunStatus::Succeeded;
    store.save(&newer).await.unwrap();
    assert_eq!(import_json(&db, dir.path()).unwrap().runs, 0);
    assert_eq!(
        store.get("same").await.unwrap().unwrap().status,
        RunStatus::Succeeded
    );
}

#[test]
fn backup_gives_a_consistent_copy_that_opens() {
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDb::open(dir.path().join("d.db")).unwrap();
    SqliteDeployStateStore::new(db.clone()).save("{\"x\":1}");
    let copy = dir.path().join("copie.db");
    db.backup_to(&copy).unwrap();
    assert_eq!(
        SqliteDeployStateStore::new(SqliteDb::open(&copy).unwrap())
            .load()
            .unwrap()
            .as_deref(),
        Some("{\"x\":1}")
    );
    assert!(db.backup_to(&copy).is_err(), "pas d'écrasement");
}

#[test]
fn operations_are_stored_listed_newest_first_and_purged() {
    use chrono::{Duration, Utc};
    use deployer_adapters::SqliteOperationStore;
    use deployer_application::operations::OperationStore;
    let db = SqliteDb::open_in_memory().unwrap();
    let s = SqliteOperationStore::new(db.clone());
    let now = Utc::now();
    s.save("crons", "a", now - Duration::days(100), "{\"v\":1}");
    s.save("crons", "b", now, "{\"v\":2}");
    s.save("traefik", "c", now, "{\"v\":3}");
    s.save("crons", "b", now, "{\"v\":4}");
    assert_eq!(s.load("crons", 10), vec!["{\"v\":4}", "{\"v\":1}"]);
    assert_eq!(s.load("crons", 1), vec!["{\"v\":4}"]);
    assert_eq!(s.load("traefik", 10).len(), 1);
    assert_eq!(db.schema_version().unwrap(), 17);
    db.purge(now, 90).unwrap();
    assert_eq!(s.load("crons", 10), vec!["{\"v\":4}"]);
}

#[test]
fn confirmation_drafts_persist_replace_and_get_attached_to_a_pull_request() {
    use deployer_application::confirmations::DraftStore;
    use deployer_domain::confirmations::Decision;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("d.db");
    let at = chrono::Utc::now();
    {
        let s = deployer_adapters::SqliteDraftStore::new(SqliteDb::open(&path).unwrap());
        s.set(
            "flux:a:0",
            "diagrammes/reseau.yaml",
            Some(Decision::Confirme),
            "ludwig",
            at,
        )
        .unwrap();
        s.set(
            "mention:b:0",
            "BACKUPS.md",
            Some(Decision::Infirme),
            "ludwig",
            at,
        )
        .unwrap();
        s.mark_proposed(&["flux:a:0".into()], "https://github.com/o/r/pull/1")
            .unwrap();
    }
    // Un autre processus rouvre la même base.
    let s = deployer_adapters::SqliteDraftStore::new(SqliteDb::open(&path).unwrap());
    let rows = s.list().unwrap();
    assert_eq!(rows.len(), 2);
    let flux = rows.iter().find(|r| r.item_id == "flux:a:0").unwrap();
    assert_eq!(
        flux.pr_url.as_deref(),
        Some("https://github.com/o/r/pull/1")
    );
    assert_eq!(flux.decision, Decision::Confirme);
    // Changer d'avis remplace la décision et la détache de la pull request ; `None` la supprime.
    s.set(
        "flux:a:0",
        "diagrammes/reseau.yaml",
        Some(Decision::Infirme),
        "autre",
        at,
    )
    .unwrap();
    let flux = s
        .list()
        .unwrap()
        .into_iter()
        .find(|r| r.item_id == "flux:a:0")
        .unwrap();
    assert_eq!(
        (flux.decision, flux.decided_by.as_str(), flux.pr_url),
        (Decision::Infirme, "autre", None)
    );
    s.set("mention:b:0", "BACKUPS.md", None, "x", at).unwrap();
    assert_eq!(s.list().unwrap().len(), 1);
}

#[test]
fn link_drafts_roundtrip_and_are_marked_proposed() {
    use deployer_application::compliance::{LinkDraft, LinkDraftStore};
    let dir = tempfile::tempdir().unwrap();
    let store = deployer_adapters::sqlite::SqliteLinkDraftStore::new(
        SqliteDb::open(dir.path().join("d.db")).unwrap(),
    );
    let d = LinkDraft {
        fichier: "src/a/.coolify.yaml".into(),
        stacks: vec!["a".into(), "a/b".into()],
        base: None,
        content: "version: 1\n".into(),
        explications: vec!["a : créer".into()],
        by: "alice".into(),
        at: chrono::Utc::now(),
        pr_url: None,
    };
    store.put(&d).unwrap();
    let got = store.list().unwrap();
    assert_eq!(
        (
            got[0].stacks.clone(),
            got[0].base.clone(),
            got[0].pr_url.clone()
        ),
        (d.stacks.clone(), None, None)
    );
    store
        .mark_proposed(&["src/a/.coolify.yaml".into()], "https://x/pull/1")
        .unwrap();
    assert_eq!(
        store.list().unwrap()[0].pr_url.as_deref(),
        Some("https://x/pull/1")
    );
    store.put(&d).unwrap();
    assert!(
        store.list().unwrap()[0].pr_url.is_none(),
        "une nouvelle décision remplace la proposée"
    );
    store.remove("src/a/.coolify.yaml").unwrap();
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn kc_audit_est_append_only_chaine_et_detecte_l_alteration() {
    use deployer_adapters::SqliteKcAudit;
    use deployer_application::keycloak::AuditStore;
    use deployer_domain::keycloak::NouvelleEntree;
    let dir = tempfile::tempdir().unwrap();
    let chemin = dir.path().join("d.db");
    let db = SqliteDb::open(&chemin).unwrap();
    let audit = SqliteKcAudit::new(db);
    let e = |n: &str| NouvelleEntree {
        at: chrono::Utc::now(),
        acteur: "ludwig".into(),
        role: "operateur".into(),
        action: "creer".into(),
        realm: "R".into(),
        client_id: n.into(),
        diff_redige: "publicClient: false → true".into(),
        resultat: "ok".into(),
        plan: "abc".into(),
        ..Default::default()
    };
    for n in ["a", "b", "c"] {
        audit.ajouter(&e(n)).unwrap();
    }
    assert_eq!(audit.verifier().unwrap(), Ok(()));
    assert_eq!(audit.dernieres(2).unwrap()[0].entree.client_id, "c");
    // Entrée d'un autre domaine : champs ajoutés relus à l'identique, chaîne toujours intacte.
    let mut c = e("m");
    c.domaine = "cluster".into();
    c.ip = Some("100.64.0.9".into());
    c.run_id = Some("run-1".into());
    audit.ajouter(&c).unwrap();
    let relue = &audit.dernieres(1).unwrap()[0].entree;
    assert_eq!(relue.domaine, "cluster");
    assert_eq!(relue.ip.as_deref(), Some("100.64.0.9"));
    assert_eq!(relue.run_id.as_deref(), Some("run-1"));
    assert_eq!(audit.verifier().unwrap(), Ok(()));
    assert_eq!(
        audit.dernieres(5).unwrap()[3].entree.domaine,
        "keycloak-client"
    );
    // les triggers refusent toute modification et toute suppression
    let conn = rusqlite::Connection::open(&chemin).unwrap();
    assert!(conn
        .execute("UPDATE kc_audit SET resultat = 'x' WHERE id = 2", [])
        .is_err());
    assert!(conn
        .execute("DELETE FROM kc_audit WHERE id = 2", [])
        .is_err());
    // une altération hors trigger (base ouverte à la main, triggers retirés) est détectée par la chaîne
    conn.execute("DROP TRIGGER kc_audit_pas_de_modification", [])
        .unwrap();
    conn.execute("UPDATE kc_audit SET resultat = 'echec' WHERE id = 2", [])
        .unwrap();
    drop(conn);
    assert_eq!(audit.verifier().unwrap(), Err(2));
}

#[test]
fn kc_plans_garde_le_dernier_plan_et_l_etat_applique_pour_la_meme_empreinte() {
    use deployer_adapters::SqliteKcPlans;
    use deployer_application::keycloak::PlanStore;
    use deployer_domain::keycloak::{planifier, Declarations, Protections};
    let dir = tempfile::tempdir().unwrap();
    let db = SqliteDb::open(dir.path().join("d.db")).unwrap();
    let s = SqliteKcPlans::new(db);
    assert!(s.charger().unwrap().is_none());
    let plan = planifier(
        &[],
        &Default::default(),
        &Protections::default(),
        chrono::Utc::now(),
    );
    let _ = Declarations::default();
    s.enregistrer(&plan).unwrap();
    s.marquer_applique(&plan.empreinte).unwrap();
    let (p, a) = s.charger().unwrap().unwrap();
    assert_eq!(p.empreinte, plan.empreinte);
    assert_eq!(a.as_deref(), Some(plan.empreinte.as_str()));
    // le même plan réenregistré garde l'état ; un autre plan l'efface
    s.enregistrer(&plan).unwrap();
    assert!(s.charger().unwrap().unwrap().1.is_some());
}
