//! Réconciliation Zerobyte (jobs `files`) avec les faux en mémoire : dépôts, volumes, destinations de ping, plannings, anciens plannings.

use deployer_application::backups::fakes::{FakeHealthchecks, FakeZerobyte};
use deployer_application::backups::{action, synchronize, EnvFn, Report, SyncDeps, SyncOptions};
use deployer_domain::backups::{
    FilesPlan, NamespacePlan, Plan, Retention, StoragePlan, VolumePlan, PLAN_VERSION,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const KEY_INFRA: &str = "HCAPI-INFRA-SECRET";
const KEY_MEDIA: &str = "HCAPI-MEDIA-SECRET";
const ZB_KEY: &str = "ZEROBYTE-CLE-SECRET";
const RESTIC_PW: &str = "RESTIC-MDP-SECRET";
const S3_ACCESS: &str = "S3-ACCES-SECRET";
const S3_SECRET: &str = "S3-SECRET-SECRET";
const PING: &str = "https://ping.example.test/ping";

struct Bench {
    zb: FakeZerobyte,
    hc: FakeHealthchecks,
    plan: Plan,
    env: Arc<Mutex<BTreeMap<String, String>>>,
}

#[allow(clippy::too_many_arguments)]
fn files_job(
    key: &str,
    ns: &str,
    name: &str,
    volume: &str,
    machine: &str,
    paths: &[&str],
    cron: &str,
    daily: i32,
    start: bool,
) -> FilesPlan {
    FilesPlan {
        key: key.into(),
        name: name.into(),
        schedule: name.into(),
        namespace: ns.into(),
        storage: "s3-test".into(),
        slug: format!("files-{}", key.trim_end_matches("-fichiers")),
        volume: volume.into(),
        machine: machine.into(),
        include_paths: paths.iter().map(|p| p.to_string()).collect(),
        cron: cron.into(),
        timezone: "Europe/Paris".into(),
        grace_secs: 14400,
        retention: Retention {
            daily,
            ..Default::default()
        },
        start_ping: start,
        ..Default::default()
    }
}

fn bench() -> Bench {
    let plan = Plan {
        version: PLAN_VERSION,
        sha256: "c".repeat(64),
        healthchecks_url: "https://hc.test".into(),
        healthchecks_ping_url: PING.into(),
        zerobyte_url: "https://zerobyte.test".into(),
        namespaces: vec![
            NamespacePlan {
                key: "infra".into(),
                name: "Infra".into(),
                ..Default::default()
            },
            NamespacePlan {
                key: "media".into(),
                name: "Media".into(),
                ..Default::default()
            },
        ],
        storages: vec![StoragePlan {
            key: "s3-test".into(),
            kind: "s3".into(),
            endpoint: "https://s3.example.test".into(),
            region: "us-east-1".into(),
            bucket: "databasus".into(),
            bucket_files: "zerobyte".into(),
            path_style: true,
            ..Default::default()
        }],
        volumes: vec![
            VolumePlan {
                name: "cloud-infra/local/hdd".into(),
                machine: String::new(),
                root: "/mnt/hdd".into(),
                root_id: "hdd".into(),
            },
            VolumePlan {
                name: "cloud-infra/project/app-data".into(),
                machine: "project".into(),
                root: "/srv/app-data".into(),
                root_id: "app-data".into(),
            },
        ],
        files: vec![
            files_job(
                "paperless-fichiers",
                "media",
                "Paperless : documents",
                "cloud-infra/local/hdd",
                "",
                &["paperless/media", "paperless/export", "paperless/data"],
                "30 4 * * *",
                14,
                false,
            ),
            files_job(
                "immich-fichiers",
                "media",
                "Immich : photos",
                "cloud-infra/local/hdd",
                "",
                &["immich/library"],
                "0 5 * * *",
                30,
                true,
            ),
            files_job(
                "headscale-fichiers",
                "infra",
                "Headscale : base SQLite",
                "cloud-infra/project/app-data",
                "project",
                &["headscale"],
                "0 3 * * *",
                7,
                true,
            ),
        ],
        ..Default::default()
    };
    let env: BTreeMap<String, String> = [
        ("HC_API_KEY_INFRA", KEY_INFRA),
        ("HC_API_KEY_MEDIA", KEY_MEDIA),
        ("S3_S3_TEST_ACCESS_KEY", S3_ACCESS),
        ("S3_S3_TEST_SECRET_KEY", S3_SECRET),
        ("ZEROBYTE_API_KEY", ZB_KEY),
        ("RESTIC_S3_TEST_PASSWORD", RESTIC_PW),
        ("ZEROBYTE_CREER_PLANNINGS", "true"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let zb = FakeZerobyte::new(&["https://ping.example.test"]);
    zb.add_machine("agent-1", "project", "online", &[("root-1", "app-data")]);
    Bench {
        zb,
        hc: FakeHealthchecks::new(&[KEY_INFRA, KEY_MEDIA]),
        plan,
        env: Arc::new(Mutex::new(env)),
    }
}

impl Bench {
    fn set(&self, k: &str, v: &str) {
        self.env.lock().unwrap().insert(k.into(), v.into());
    }
    fn unset(&self, k: &str) {
        self.env.lock().unwrap().remove(k);
    }
    fn deps(&self) -> SyncDeps {
        SyncDeps {
            databasus: None,
            zerobyte: Some(Arc::new(self.zb.clone())),
            variables: None,
            hc: Arc::new(self.hc.clone()),
        }
    }
    async fn run(&self, dry: bool, del: bool) -> (Report, Result<(), String>) {
        let env = self.env.clone();
        let f: EnvFn = Arc::new(move |k| env.lock().unwrap().get(k).cloned());
        let mut r = Report::default();
        let res = synchronize(
            &self.plan,
            &self.deps(),
            &SyncOptions {
                dry_run: dry,
                delete_orphans: del,
                env: f,
                op: "op-test".into(),
            },
            &mut r,
        )
        .await;
        (r, res.map_err(|e| e.to_string()))
    }
    /// Application attendue réussie.
    async fn ok(&self, dry: bool, del: bool) -> Report {
        let (r, res) = self.run(dry, del).await;
        res.unwrap_or_else(|e| panic!("{e}\n{:#?}", r.elements));
        r
    }
    async fn failed(&self) -> Report {
        let (r, res) = self.run(false, false).await;
        assert!(
            res.is_err() || r.failures > 0,
            "échec attendu : {:#?}",
            r.elements
        );
        r
    }
    fn schedule(&self, name: &str) -> Option<deployer_application::backups::zerobyte::Schedule> {
        self.zb
            .with(|s| s.schedules.iter().find(|p| p.name == name).cloned())
    }
    fn dest(&self, name: &str) -> bool {
        self.zb
            .with(|s| s.destinations.iter().any(|d| d.name == name))
    }
    fn assignments_of(&self, id: i64) -> usize {
        self.zb
            .with(|s| s.assignments.get(&id).map_or(0, |a| a.len()))
    }
}

fn count(r: &Report, kind: &str, a: &str) -> usize {
    r.elements
        .iter()
        .filter(|e| e.kind == kind && e.action == a)
        .count()
}

fn warnings(r: &Report) -> String {
    r.warnings.join("\n")
}

fn no_secret(r: &Report) {
    let text = serde_json::to_string(r).unwrap();
    for s in [
        ZB_KEY,
        RESTIC_PW,
        S3_ACCESS,
        S3_SECRET,
        KEY_INFRA,
        KEY_MEDIA,
        "hooks.example.test",
    ] {
        assert!(!text.contains(s), "le rapport contient un secret : {s}");
    }
}

#[tokio::test]
async fn simulation_writes_nothing_in_zerobyte() {
    let b = bench();
    let r = b.ok(true, false).await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
    assert_eq!(
        (
            count(&r, "tache", action::SIM_CREATED),
            count(&r, "depot", action::SIM_CREATED)
        ),
        (3, 1)
    );
    assert_eq!(
        (
            count(&r, "volume", action::SIM_CREATED),
            count(&r, "destination", action::SIM_CREATED)
        ),
        (2, 8)
    );
}

#[tokio::test]
async fn apply_then_replay_changes_nothing() {
    let b = bench();
    let r = b.ok(false, false).await;
    assert_eq!(b.zb.counts(), (1, 2, 8, 3));
    // dépôt : secrets reçus, jamais dans le rapport
    let got = b.zb.with(|s| s.secrets_received.clone());
    assert_eq!(got.len(), 1);
    let c = &got[0].config;
    assert_eq!(
        (
            c.access_key_id.as_str(),
            c.secret_access_key.as_str(),
            c.custom_password.as_str()
        ),
        (S3_ACCESS, S3_SECRET, RESTIC_PW)
    );
    assert_eq!(
        (c.endpoint.as_str(), c.bucket.as_str()),
        ("https://s3.example.test", "zerobyte")
    );
    no_secret(&r);
    // volumes : local = managed/directory, agent = filesystem
    let vols = b.zb.with(|s| s.volumes.clone());
    let hdd = vols
        .iter()
        .find(|v| v.name == "cloud-infra/local/hdd")
        .unwrap();
    assert_eq!(
        (hdd.source_kind.as_str(), hdd.config.path.as_str()),
        ("managed", "/mnt/hdd")
    );
    let app = vols
        .iter()
        .find(|v| v.name == "cloud-infra/project/app-data")
        .unwrap();
    assert_eq!(app.source_kind, "filesystem");
    let loc = app.source_location.clone().unwrap();
    assert_eq!(
        (loc.location.as_str(), loc.path.as_str()),
        ("app-data", "app-data")
    );
    // planning : cron tel quel, rétention sans niveau nul
    let pap = b.schedule("Paperless : documents").unwrap();
    assert_eq!(
        (pap.cron_expression.as_str(), pap.include_paths.len()),
        ("30 4 * * *", 3)
    );
    assert_eq!(
        pap.retention_policy,
        Some(serde_json::json!({"keepDaily": 14}))
    );
    // pings : l'URL vise l'uuid du check ; start seulement si voulu
    let uuid_of = |slug: &str| {
        [KEY_MEDIA, KEY_INFRA]
            .iter()
            .flat_map(|k| b.hc.checks(k))
            .find(|c| c.slug == slug)
            .map(|c| c.uuid)
            .unwrap_or_default()
    };
    let (u_pap, u_im) = (uuid_of("files-paperless"), uuid_of("files-immich"));
    assert!(!u_pap.is_empty() && !u_im.is_empty());
    let urls: BTreeMap<String, String> = b.zb.with(|s| {
        s.destinations
            .iter()
            .map(|d| (d.name.clone(), d.config.url.clone()))
            .collect()
    });
    assert_eq!(
        urls["cloud-infra/ping-files-paperless/ok"],
        format!("{PING}/{u_pap}")
    );
    assert_eq!(
        urls["cloud-infra/ping-files-paperless/fail"],
        format!("{PING}/{u_pap}/fail")
    );
    assert!(!urls.contains_key("cloud-infra/ping-files-paperless/start"));
    assert_eq!(
        urls["cloud-infra/ping-files-immich/start"],
        format!("{PING}/{u_im}/start")
    );
    // événement start sur la seule destination /start
    let (names, assigns) = b.zb.with(|s| {
        (
            s.destinations
                .iter()
                .map(|d| (d.id, d.name.clone()))
                .collect::<BTreeMap<_, _>>(),
            s.assignments.clone(),
        )
    });
    for (id, list) in assigns {
        let starts: Vec<_> = list.iter().filter(|a| a.notify_on_start).collect();
        for a in &starts {
            assert!(
                names[&a.destination_id].ends_with("/start")
                    && !a.notify_on_success
                    && !a.notify_on_failure,
                "planning {id}"
            );
        }
        assert_eq!(list.len() == 3, starts.len() == 1, "planning {id}");
    }
    // rejeu
    b.zb.with(|s| s.calls.clear());
    let r2 = b.ok(false, false).await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
    assert!(
        r2.elements.iter().all(|e| e.action == action::UNCHANGED),
        "{:#?}",
        r2.elements
    );
}

#[tokio::test]
async fn targeted_updates_and_orphans() {
    let b = bench();
    b.ok(false, false).await;
    b.zb.with(|s| {
        for p in s
            .schedules
            .iter_mut()
            .filter(|p| p.name == "Immich : photos")
        {
            p.cron_expression = "0 9 * * *".into();
            p.retention_policy = None;
        }
        for d in s
            .destinations
            .iter_mut()
            .filter(|d| d.name == "cloud-infra/ping-files-immich/ok")
        {
            d.config.url = "https://ping.example.test/ping/autre".into();
        }
    });
    let legacy_dest = b.zb.add_legacy_destination("Mon alerte");
    let _ = legacy_dest;
    b.zb.with(|s| {
        s.destinations
            .push(deployer_application::backups::zerobyte::Destination {
                id: 9001,
                name: "cloud-infra/ping-ancien/ok".into(),
                enabled: true,
                kind: "generic".into(),
                config: deployer_application::backups::zerobyte::DestinationConfig {
                    kind: "generic".into(),
                    url: "https://ping.example.test/x".into(),
                    method: "POST".into(),
                    ..Default::default()
                },
            });
    });
    let (orph_short, orph_id) =
        b.zb.add_legacy_schedule("Ancien", "cloud-infra/local/hdd", "r000001", true, &[9001]);
    let _ = orph_short;
    let _ = orph_id;
    b.zb.add_legacy_schedule("Fait main", "volume-perso", "r000001", true, &[]);
    b.zb.with(|s| s.calls.clear());
    let r = b.ok(false, false).await;
    assert_eq!(
        (
            count(&r, "tache", action::UPDATED),
            count(&r, "destination", action::UPDATED)
        ),
        (1, 1)
    );
    let orph: Vec<&str> = r
        .elements
        .iter()
        .filter(|e| e.action == action::ORPHAN)
        .map(|e| e.key.as_str())
        .collect();
    assert!(
        orph.contains(&"Ancien") && orph.contains(&"cloud-infra/ping-ancien/ok"),
        "{orph:?}"
    );
    assert!(
        !orph.contains(&"Fait main") && !orph.contains(&"Mon alerte"),
        "{orph:?}"
    );
    assert!(
        b.zb.writes().iter().all(|w| !w.starts_with("DELETE")),
        "{:?}",
        b.zb.writes()
    );
    // avec l'option : seuls les objets marqués disparaissent
    let r = b.ok(false, true).await;
    assert_eq!(
        (
            count(&r, "tache", action::DELETED),
            count(&r, "destination", action::DELETED)
        ),
        (1, 1)
    );
    assert!(b.schedule("Fait main").is_some() && b.schedule("Ancien").is_none());
}

#[tokio::test]
async fn missing_secrets_and_missing_client_are_refused() {
    let b = bench();
    b.unset("ZEROBYTE_API_KEY");
    b.unset("RESTIC_S3_TEST_PASSWORD");
    let (_, res) = b.run(true, false).await;
    let e = res.unwrap_err();
    assert!(
        e.contains("ZEROBYTE_API_KEY") && e.contains("RESTIC_S3_TEST_PASSWORD"),
        "{e}"
    );
    let b = bench();
    let mut deps = b.deps();
    deps.zerobyte = None;
    let env = b.env.clone();
    let f: EnvFn = Arc::new(move |k| env.lock().unwrap().get(k).cloned());
    let mut r = Report::default();
    let e = synchronize(
        &b.plan,
        &deps,
        &SyncOptions {
            dry_run: true,
            delete_orphans: false,
            env: f,
            op: "o".into(),
        },
        &mut r,
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("Zerobyte"), "{e}");
}

#[tokio::test]
async fn a_refused_key_fails_without_leaking_it() {
    let b = bench();
    b.zb.with(|s| s.key_ok = false);
    let r = b.failed().await;
    assert!(r.failures > 0);
    no_secret(&r);
}

#[tokio::test]
async fn conflicting_volume_and_diverging_repository() {
    let b = bench();
    b.ok(false, false).await;
    b.zb.with(|s| {
        s.volumes[0].config.path = "/ailleurs".into();
        s.repositories[0].config.bucket = "autre-bucket".into();
    });
    let r = b.failed().await;
    assert_eq!(count(&r, "volume", action::FAILED), 1);
    assert_eq!(count(&r, "depot", action::UNCHANGED), 1);
    assert!(warnings(&r).contains("diverge"), "{:?}", r.warnings);
}

fn first_step_checks(b: &Bench, r: &Report) {
    assert_eq!(b.zb.counts(), (1, 0, 0, 0));
    for w in b.zb.writes() {
        assert!(
            w.starts_with("POST repositories"),
            "écriture inattendue : {w}"
        );
    }
    for c in b.zb.calls() {
        for forbidden in ["volumes", "backups", "notifications"] {
            assert!(
                !c.contains(forbidden),
                "appel inattendu en première étape : {c}"
            );
        }
    }
    for k in ["volume", "tache", "destination"] {
        assert!(
            r.elements.iter().all(|e| e.kind != k),
            "élément {k} inattendu"
        );
    }
    // les checks des jobs files existent : le ping est utilisable sans planning
    let slugs: Vec<String> = [KEY_MEDIA, KEY_INFRA]
        .iter()
        .flat_map(|k| b.hc.checks(k))
        .map(|c| c.slug)
        .collect();
    for s in ["files-immich", "files-paperless", "files-headscale"] {
        assert!(
            slugs.iter().any(|x| x == s),
            "check {s} attendu : {slugs:?}"
        );
    }
    assert_eq!(count(r, "depot", action::CREATED), 1);
    let w: Vec<&String> = r
        .warnings
        .iter()
        .filter(|a| a.contains("plannings non créés (ZEROBYTE_CREER_PLANNINGS=false)"))
        .collect();
    assert!(w.len() >= 6, "{:?}", r.warnings);
    let joined = warnings(r);
    for m in [
        "Paperless : documents",
        "cloud-infra/local/hdd",
        "/start, /fail",
    ] {
        assert!(joined.contains(m), "{m} absent : {joined}");
    }
    no_secret(r);
}

#[tokio::test]
async fn first_step_creates_only_the_repository() {
    for v in ["false", "FALSE", "0", ""] {
        let b = bench();
        b.set("ZEROBYTE_CREER_PLANNINGS", v);
        let r = b.ok(false, false).await;
        first_step_checks(&b, &r);
    }
    let b = bench();
    b.unset("ZEROBYTE_CREER_PLANNINGS");
    let r = b.ok(false, false).await;
    first_step_checks(&b, &r);
}

#[tokio::test]
async fn first_step_never_modifies_an_existing_repository() {
    let b = bench();
    b.set("ZEROBYTE_CREER_PLANNINGS", "false");
    b.ok(false, false).await;
    b.zb.with(|s| {
        s.repositories[0].config.bucket = "autre-bucket".into();
        s.calls.clear();
    });
    let r = b.ok(false, true).await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
    assert!(r
        .elements
        .iter()
        .any(|e| e.kind == "depot" && e.detail.contains("bucket")));
}

#[tokio::test]
async fn first_step_simulation_writes_nothing_then_full_run_keeps_the_checks() {
    let b = bench();
    b.set("ZEROBYTE_CREER_PLANNINGS", "false");
    let r = b.ok(true, false).await;
    assert!(b.zb.writes().is_empty());
    assert_eq!(count(&r, "depot", action::SIM_CREATED), 1);
    assert!(b.hc.checks(KEY_MEDIA).is_empty() && b.hc.checks(KEY_INFRA).is_empty());
    b.ok(false, false).await;
    b.set("ZEROBYTE_CREER_PLANNINGS", "true");
    let r = b.ok(false, false).await;
    assert_eq!(b.zb.counts(), (1, 2, 8, 3));
    assert_eq!(
        count(&r, "check", action::CREATED),
        0,
        "les checks de la première étape ne sont pas recréés"
    );
}

#[tokio::test]
async fn an_invalid_switch_is_refused_before_any_write() {
    let b = bench();
    b.set("ZEROBYTE_CREER_PLANNINGS", "peut-être");
    let (_, res) = b.run(false, false).await;
    assert!(res.unwrap_err().contains("ZEROBYTE_CREER_PLANNINGS"));
    assert!(b.zb.writes().is_empty() && b.hc.writes().is_empty());
}

#[tokio::test]
async fn disabling_the_start_ping_removes_its_destination_and_assignment() {
    let b = bench();
    b.ok(false, false).await;
    // le plan est cloné : on désactive /start d'Immich
    let mut b2 = Bench {
        zb: b.zb.clone(),
        hc: b.hc.clone(),
        plan: b.plan.clone(),
        env: b.env.clone(),
    };
    b2.plan
        .files
        .iter_mut()
        .filter(|f| f.key == "immich-fichiers")
        .for_each(|f| f.start_ping = false);
    b2.ok(false, true).await;
    assert_eq!(b2.zb.counts().2, 7);
    let im = b2.schedule("Immich : photos").unwrap();
    assert_eq!(b2.assignments_of(im.id), 2);
    assert!(b2
        .zb
        .with(|s| s.assignments[&im.id].iter().all(|a| !a.notify_on_start)));
}

// ---- ZEROBYTE_RETIRER_ANCIENS ----

/// Synchro complète déjà appliquée, puis des plannings « à la main ».
async fn old_bench() -> (Bench, BTreeMap<&'static str, i64>) {
    let b = bench();
    b.ok(false, false).await;
    let repo = b.zb.with(|s| s.repositories[0].short_id.clone());
    let mut ids = BTreeMap::new();
    let d_own = b.zb.add_legacy_destination("Discord vieux A");
    let d_shared = b.zb.add_legacy_destination("Mail partagé");
    let d_hand =
        b.zb.add_legacy_destination("Mail pour planning géré à la main");
    ids.insert(
        "a1",
        b.zb.add_legacy_schedule("vieux-immich", "vol", &repo, true, &[d_own, d_shared])
            .1,
    );
    ids.insert(
        "a2",
        b.zb.add_legacy_schedule("vieux-paperless", "vol", &repo, true, &[d_shared])
            .1,
    );
    ids.insert(
        "deja",
        b.zb.add_legacy_schedule("[OLD] déjà fait", "vol", &repo, false, &[])
            .1,
    );
    b.zb.add_legacy_schedule("fait main", "vol", &repo, true, &[d_hand]);
    b.zb.add_legacy_schedule(&"é".repeat(125), "vol", &repo, true, &[]);
    (b, ids)
}

#[tokio::test]
async fn remove_old_simulation_and_default_leave_everything() {
    let (b, ids) = old_bench().await;
    b.set("ZEROBYTE_RETIRER_ANCIENS", "true");
    b.zb.with(|s| s.calls.clear());
    let r = b.ok(true, true).await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
    assert_eq!(
        (
            count(&r, "ancien", action::SIM_UPDATED),
            count(&r, "ancien", action::UNCHANGED),
            count(&r, "ancien-destination", action::SIM_UPDATED)
        ),
        (4, 1, 3)
    );
    assert_eq!(b.assignments_of(ids["a1"]), 2);
    b.set("ZEROBYTE_RETIRER_ANCIENS", "false");
    b.ok(false, false).await;
    assert!(b.schedule("vieux-immich").is_some_and(|p| p.enabled));
}

#[tokio::test]
async fn remove_old_applies_and_is_idempotent() {
    let (b, ids) = old_bench().await;
    b.set("ZEROBYTE_RETIRER_ANCIENS", "true");
    let r = b.ok(false, false).await;
    let p = b.schedule("[OLD] vieux-immich").expect("renommé");
    assert!(!p.enabled && b.assignments_of(ids["a1"]) == 0);
    // rétention, essais et délai conservés par le renommage
    assert_eq!(
        p.retention_policy,
        Some(serde_json::json!({"keepLast": 3, "keepDaily": 7, "keepWithinDuration": "30d"}))
    );
    assert_eq!((p.max_retries, p.retry_delay), (3, 20));
    assert!(!p.include_paths.is_empty() && !p.exclude_patterns.is_empty());
    assert!(
        b.schedule("[OLD] vieux-paperless").is_some()
            && b.schedule("[OLD] [OLD] déjà fait").is_none()
    );
    assert!(
        !b.dest("Discord vieux A")
            && !b.dest("Mail partagé")
            && !b.dest("Mail pour planning géré à la main")
    );
    assert!(b.schedule("[OLD] fait main").is_some());
    let long =
        b.zb.with(|s| {
            s.schedules
                .iter()
                .find(|p| p.name.starts_with("[OLD] éé"))
                .cloned()
        })
        .expect("nom long renommé");
    assert!(long.name.encode_utf16().count() <= 128);
    assert!(warnings(&r).contains("tronqué"), "{:?}", r.warnings);
    assert_eq!((b.zb.counts().3, b.zb.counts().2), (3 + 5, 8));
    assert!(b.schedule("Paperless : documents").unwrap().enabled);
    assert_eq!((b.zb.counts().0, b.zb.counts().1), (1, 2));
    no_secret(&r);
    b.zb.with(|s| s.calls.clear());
    let r2 = b.ok(false, false).await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
    assert!(
        r2.elements.iter().all(|e| e.action == action::UNCHANGED),
        "{:#?}",
        r2.elements
    );
}

#[tokio::test]
async fn remove_old_is_refused_without_creation_or_with_a_bad_value() {
    let (b, _) = old_bench().await;
    b.set("ZEROBYTE_RETIRER_ANCIENS", "true");
    b.set("ZEROBYTE_CREER_PLANNINGS", "false");
    b.zb.with(|s| s.calls.clear());
    let (_, res) = b.run(false, false).await;
    assert!(res.unwrap_err().contains("ZEROBYTE_RETIRER_ANCIENS"));
    assert!(b.zb.writes().is_empty());
    b.set("ZEROBYTE_CREER_PLANNINGS", "true");
    b.set("ZEROBYTE_RETIRER_ANCIENS", "peut-être");
    let (_, res) = b.run(false, false).await;
    assert!(res.unwrap_err().contains("ZEROBYTE_RETIRER_ANCIENS"));
}

#[tokio::test]
async fn remove_old_name_already_taken_modifies_nothing_halfway() {
    let (b, _) = old_bench().await;
    let repo = b.zb.with(|s| s.repositories[0].short_id.clone());
    b.zb.add_legacy_schedule("[OLD] vieux-immich", "vol", &repo, false, &[]);
    b.set("ZEROBYTE_RETIRER_ANCIENS", "true");
    let r = b.failed().await;
    assert!(r.failures > 0);
    let p = b.schedule("vieux-immich").unwrap();
    assert!(
        p.enabled && b.assignments_of(p.id) == 2,
        "le planning ne doit pas être modifié à moitié"
    );
    assert!(
        b.dest("Discord vieux A") && b.dest("Mail partagé"),
        "destinations conservées"
    );
}

#[tokio::test]
async fn name_collision_without_remove_old_blocks_before_any_write() {
    let b = bench();
    b.zb.add_legacy_schedule("Paperless : documents", "vol", "dep", true, &[]);
    b.zb.with(|s| s.calls.clear());
    let r = b.failed().await;
    let text = serde_json::to_string(&r).unwrap();
    assert!(
        text.contains("porte déjà le nom") && text.contains("ZEROBYTE_RETIRER_ANCIENS"),
        "{text}"
    );
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
    assert!(b.schedule("Paperless : documents").unwrap().enabled);
}

#[tokio::test]
async fn name_collision_with_remove_old_moves_the_old_one_before_creation() {
    let b = bench();
    b.set("ZEROBYTE_RETIRER_ANCIENS", "true");
    let d = b.zb.add_legacy_destination("Alerte ancienne");
    let (_, id) =
        b.zb.add_legacy_schedule("Paperless : documents", "vol", "dep", true, &[d]);
    b.ok(false, false).await;
    assert!(b.schedule("[OLD] Paperless : documents").is_some() && b.assignments_of(id) == 0);
    assert!(b
        .schedule("Paperless : documents")
        .is_some_and(|p| p.enabled));
    b.zb.with(|s| s.calls.clear());
    b.ok(false, false).await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
}

// ---- dépôts ----

#[tokio::test]
async fn repository_compression_is_the_only_thing_updated() {
    let mut b = bench();
    b.plan
        .storages
        .iter_mut()
        .for_each(|s| s.compression = "max".into());
    b.ok(false, false).await;
    assert_eq!(
        b.zb.with(|s| s.repositories[0].compression_mode.clone()),
        "max"
    );
    b.zb.with(|s| {
        s.repositories[0].compression_mode = "auto".into();
        s.calls.clear();
    });
    let before = b.zb.with(|s| s.repositories[0].config.clone());
    let r = b.ok(false, false).await;
    assert_eq!(
        b.zb.with(|s| s.repositories[0].compression_mode.clone()),
        "max"
    );
    assert_eq!(b.zb.with(|s| s.repositories[0].config.clone()), before);
    assert_eq!(count(&r, "depot", action::UPDATED), 1);
    assert_eq!(b.zb.writes().len(), 1);
    assert!(b.zb.writes()[0].starts_with("PATCH repositories/"));
    // simulation : annoncée, non appliquée
    b.zb.with(|s| {
        s.repositories[0].compression_mode = "auto".into();
        s.calls.clear();
    });
    let r = b.ok(true, false).await;
    assert_eq!(count(&r, "depot", action::SIM_UPDATED), 1);
    assert!(b.zb.writes().is_empty());
}

#[tokio::test]
async fn an_initialized_bucket_is_refused_without_adoption_with_an_actionable_message() {
    let b = bench();
    b.zb.with(|s| s.restic_in_bucket = true);
    let r = b.failed().await;
    let msg = r
        .elements
        .iter()
        .find(|e| e.kind == "depot" && e.action == action::FAILED)
        .unwrap()
        .detail
        .clone();
    for m in [
        "contient déjà un dépôt restic",
        "(1)",
        "(2)",
        "(3)",
        "ZEROBYTE_ADOPTER_DEPOT_EXISTANT",
        "MÊME mot de passe",
        "ne supprime jamais",
    ] {
        assert!(msg.contains(m), "{m} absent de {msg}");
    }
    assert!(!msg.contains(RESTIC_PW));
    assert_eq!(b.zb.counts().0, 0);
    assert!(b.zb.calls().iter().all(|c| !c.starts_with("DELETE")));
}

#[tokio::test]
async fn an_initialized_bucket_is_adopted_on_request_with_the_same_password() {
    let b = bench();
    b.zb.with(|s| {
        s.restic_in_bucket = true;
        s.restic_password = RESTIC_PW.into();
    });
    b.set("ZEROBYTE_ADOPTER_DEPOT_EXISTANT", "true");
    let r = b.ok(false, false).await;
    let got = b.zb.with(|s| s.secrets_received.last().cloned()).unwrap();
    assert!(got.config.is_existing && got.config.custom_password == RESTIC_PW);
    assert!(warnings(&r).contains("adopté tel quel"), "{:?}", r.warnings);
    assert_eq!(b.zb.counts().3, 3);
    b.zb.with(|s| s.calls.clear());
    b.ok(false, false).await;
    assert!(b.zb.writes().is_empty());
}

#[tokio::test]
async fn adoption_with_a_wrong_password_fails_without_leaking_it() {
    let b = bench();
    b.zb.with(|s| {
        s.restic_in_bucket = true;
        s.restic_password = "un-autre-mot-de-passe".into();
    });
    b.set("ZEROBYTE_ADOPTER_DEPOT_EXISTANT", "true");
    let r = b.failed().await;
    let text = serde_json::to_string(&r).unwrap();
    assert!(
        text.contains("adoption du dépôt restic existant")
            && !text.contains("un-autre-mot-de-passe"),
        "{text}"
    );
    no_secret(&r);
    assert_eq!(b.zb.counts().0, 0);
}

#[tokio::test]
async fn adoption_is_off_by_default_and_a_bad_value_is_refused() {
    let b = bench();
    b.zb.with(|s| s.restic_in_bucket = true);
    for v in ["", "false", "0"] {
        b.set("ZEROBYTE_ADOPTER_DEPOT_EXISTANT", v);
        b.failed().await;
    }
    b.set("ZEROBYTE_ADOPTER_DEPOT_EXISTANT", "peut-être");
    let (_, res) = b.run(false, false).await;
    assert!(res.unwrap_err().contains("ZEROBYTE_ADOPTER_DEPOT_EXISTANT"));
}

#[tokio::test]
async fn a_500_after_the_repository_was_recorded_is_reported_and_used() {
    let b = bench();
    b.zb.with(|s| s.fail_500_after_create = true);
    let r = b.ok(false, false).await;
    assert!(
        warnings(&r).contains("l'entrée existe maintenant"),
        "{:?}",
        r.warnings
    );
    assert_eq!((b.zb.counts().0, b.zb.counts().3), (1, 3));
}

#[tokio::test]
async fn an_existing_repository_is_found_by_case_or_by_bucket_and_never_modified() {
    use deployer_application::backups::zerobyte::{RepoConfig, Repository};
    for (name, endpoint) in [
        (" S3-Test ", "https://s3.example.test"),
        ("ancien-depot", "https://s3.example.test/"),
    ] {
        let b = bench();
        b.zb.with(|s| {
            s.repositories.push(Repository {
                id: "x".into(),
                short_id: "histo".into(),
                name: name.into(),
                kind: "s3".into(),
                compression_mode: "off".into(),
                config: RepoConfig {
                    backend: "s3".into(),
                    endpoint: endpoint.into(),
                    bucket: "zerobyte".into(),
                    ..Default::default()
                },
            })
        });
        b.ok(false, false).await;
        assert_eq!(b.zb.counts().0, 1, "{name}");
        assert!(
            b.zb.with(
                |s| s.secrets_received.is_empty() && s.repositories[0].compression_mode == "off"
            ),
            "{name}"
        );
        assert_eq!(b.zb.counts().3, 3, "{name}");
    }
}

#[tokio::test]
async fn zerobyte_never_uses_databasus_bucket_nor_an_undefined_one() {
    let mut b = bench();
    b.plan
        .storages
        .iter_mut()
        .for_each(|s| s.bucket_files = s.bucket.clone());
    b.failed().await;
    assert_eq!(b.zb.counts().0, 0);
    let mut b = bench();
    b.plan
        .storages
        .iter_mut()
        .for_each(|s| s.bucket_files = String::new());
    b.failed().await;
    assert_eq!(b.zb.counts().0, 0);
}

// ---- machines distantes ----

#[tokio::test]
async fn the_agent_is_never_queried_without_an_agent_job() {
    let mut b = bench();
    b.plan.files.retain(|f| f.machine.is_empty());
    b.plan.volumes.retain(|v| v.machine.is_empty());
    b.zb.with(|s| s.machines_disabled = true);
    let r = b.ok(false, false).await;
    assert_eq!(r.failures, 0);
    assert!(b.zb.calls().iter().all(|c| !c.contains("source-machines")));
}

async fn not_synchronized(b: &Bench, motif: &str) {
    let r = b.ok(false, false).await;
    assert_eq!(r.failures, 0);
    let w = warnings(&r);
    assert!(
        w.contains("non synchronisé : volume cloud-infra/project/app-data") && w.contains(motif),
        "{:?}",
        r.warnings
    );
    assert!(b.schedule("Headscale : base SQLite").is_none());
    assert!(
        b.schedule("Paperless : documents").is_some() && b.schedule("Immich : photos").is_some()
    );
}

#[tokio::test]
async fn remote_agent_problems_skip_only_its_jobs() {
    let b = bench();
    b.zb.with(|s| s.machines_disabled = true);
    not_synchronized(&b, "ENABLE_REMOTE_AGENTS=true").await;
    let b = bench();
    b.zb.with(|s| s.machines.clear());
    not_synchronized(&b, "enrôlez la machine").await;
    let b = bench();
    b.zb.with(|s| s.machines[0].status = "offline".into());
    not_synchronized(&b, "hors ligne").await;
}

#[tokio::test]
async fn agent_volume_is_the_trusted_root_itself_and_replays_cleanly() {
    let b = bench();
    b.ok(false, false).await;
    b.zb.with(|s| s.calls.clear());
    b.ok(false, false).await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
}

#[tokio::test]
async fn the_fake_refuses_an_absolute_path_and_normalizes_a_sub_path() {
    use deployer_application::backups::zerobyte::{CreateVolume, ZerobytePort};
    let b = bench();
    let mk = |rel: &str, name: &str| CreateVolume {
        source_kind: "filesystem".into(),
        name: name.into(),
        agent_id: "agent-1".into(),
        trusted_root_id: "root-1".into(),
        relative_path: rel.into(),
        ..Default::default()
    };
    let e = b.zb.create_volume(mk("/", "x")).await.unwrap_err();
    assert!(
        e.to_string()
            .contains("Trusted source path must be relative"),
        "{e}"
    );
    let v =
        b.zb.create_volume(mk("./sous//dossier/", "y"))
            .await
            .unwrap();
    assert_eq!(v.source_location.unwrap().path, "app-data/sous/dossier");
}

// ---- migration du nommage ----

async fn aged(b: &Bench, f: &FilesPlan) -> i64 {
    b.ok(false, false).await;
    b.zb.with(|s| {
        let p = s
            .schedules
            .iter_mut()
            .find(|p| p.name == f.schedule)
            .expect("planning créé");
        p.name = format!("{}/{}", f.namespace, f.schedule);
        p.id
    })
}

#[tokio::test]
async fn name_migration_renames_in_place_without_duplicate() {
    let b = bench();
    let f = b.plan.files[0].clone();
    let old = format!("{}/{}", f.namespace, f.schedule);
    let id = aged(&b, &f).await;
    let r = b.ok(false, false).await;
    assert!(b.schedule(&old).is_none());
    assert_eq!(b.schedule(&f.schedule).map(|p| p.id), Some(id));
    assert_eq!(
        b.zb.with(|s| s.schedules.iter().filter(|p| p.name == f.schedule).count()),
        1
    );
    assert!(
        r.elements
            .iter()
            .any(|e| e.kind == "tache" && e.detail.contains(&format!("renommé de « {old} »"))),
        "{:#?}",
        r.elements
    );
    b.zb.with(|s| s.calls.clear());
    b.ok(false, false).await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
}

#[tokio::test]
async fn name_migration_collision_writes_nothing() {
    let b = bench();
    let f = b.plan.files[0].clone();
    aged(&b, &f).await;
    b.zb.add_legacy_schedule(&f.schedule, "volume-perso", "dep", true, &[]);
    b.zb.with(|s| s.calls.clear());
    b.failed().await;
    assert!(b.zb.writes().is_empty(), "{:?}", b.zb.writes());
}

#[tokio::test]
async fn name_migration_ignores_unknown_namespace_unknown_name_and_unmanaged() {
    let b = bench();
    let f = b.plan.files[0].clone();
    let names = [
        format!("inconnu/{}", f.schedule),
        format!("{}/nom qui ne correspond a aucun job", f.namespace),
        format!("{}/{}", f.namespace, f.schedule),
    ];
    b.zb.add_legacy_schedule(&names[0], "cloud-infra/local/app-data", "dep", true, &[]);
    b.zb.add_legacy_schedule(&names[1], "cloud-infra/local/app-data", "dep", true, &[]);
    b.zb.add_legacy_schedule(&names[2], "volume-perso", "dep", true, &[]); // non géré
    b.ok(false, false).await;
    for n in names {
        assert!(b.schedule(&n).is_some(), "{n} ne doit pas être renommé");
    }
}

#[tokio::test]
async fn name_migration_simulation_writes_nothing() {
    let b = bench();
    let f = b.plan.files[0].clone();
    aged(&b, &f).await;
    b.zb.with(|s| s.calls.clear());
    let r = b.ok(true, false).await;
    assert!(b.zb.writes().is_empty());
    assert!(b
        .schedule(&format!("{}/{}", f.namespace, f.schedule))
        .is_some());
    assert!(!r
        .elements
        .iter()
        .any(|e| e.kind == "tache" && e.key == f.schedule && e.action == action::SIM_CREATED));
}
