//! Réconciliation Databasus + Healthchecks (jobs `database`) avec les faux en mémoire.

use deployer_application::backups::fakes::{FakeDatabasus, FakeHealthchecks};
use deployer_application::backups::healthchecks::{Check, TAG_CRONS, TAG_MANAGED};
use deployer_application::backups::{action, synchronize, EnvFn, Report, SyncDeps, SyncOptions};
use deployer_domain::backups::{
    AlertChannel, CredentialsPlan, JobPlan, NamespacePlan, Plan, ResourceLink, Retention,
    StoragePlan, PLAN_VERSION,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const TECH_PW: &str = "MDP-TECHNIQUE-SECRET";
const KEY_INFRA: &str = "HCAPI-INFRA-SECRET";
const KEY_MEDIA: &str = "HCAPI-MEDIA-SECRET";
const S3_ACCESS: &str = "S3-ACCES-SECRET";
const S3_SECRET: &str = "S3-SECRET-SECRET";
const ADMIN_PW: &str = "ADMIN-DB-SECRET";
const CHANNEL_ID: &str = "5dff4735-f074-4b4d-857e-acf758def289";

struct Bench {
    db: FakeDatabasus,
    hc: FakeHealthchecks,
    plan: Plan,
    env: Arc<Mutex<BTreeMap<String, String>>>,
}

fn job(key: &str, ns: &str, kind: &str, db: &str, port: u16) -> JobPlan {
    JobPlan {
        key: key.into(),
        name: format!("Sauvegarde {key}"),
        namespace: ns.into(),
        storage: "s3-test".into(),
        slug: format!("db-{key}"),
        kind: kind.into(),
        source: format!("data2/{key}/database#x"),
        path: "reseau".into(),
        host: format!("{key}-db"),
        port,
        database: db.into(),
        cron: "0 2 * * *".into(),
        local_cron: "0 2 * * *".into(),
        timezone: "Europe/Paris".into(),
        grace_secs: 1800,
        credentials: CredentialsPlan {
            user: vec!["POSTGRES_USER".into()],
            password: vec!["POSTGRES_PASSWORD".into()],
            resources: vec![ResourceLink {
                stack: key.into(),
                server: "data2".into(),
                kind: "service".into(),
                uuid: "abcdef1234".into(),
            }],
            ..Default::default()
        },
        channels_defined: true,
        channels: vec![AlertChannel {
            id: CHANNEL_ID.into(),
            name: String::new(),
            kind: "email".into(),
        }],
        retention: Retention {
            hourly: 24,
            daily: 7,
            weekly: 4,
            monthly: 6,
            yearly: 1,
        },
        readonly_account: "creer".into(),
        ..Default::default()
    }
}

fn bench() -> Bench {
    let plan = Plan {
        version: PLAN_VERSION,
        sha256: "a".repeat(64),
        databasus_url: "https://databasus.test".into(),
        healthchecks_url: "https://hc.test".into(),
        healthchecks_ping_url: "https://ping.test/ping".into(),
        healthchecks_site_url: "https://hc.test".into(),
        namespaces: vec![
            NamespacePlan {
                key: "infra".into(),
                name: "Infra".into(),
                workspace: "Silvain.EU | Infra".into(),
                healthchecks_project_id: "00000000-0000-0000-0000-000000000001".into(),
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
            endpoint: "https://s3.test".into(),
            region: "us-east-1".into(),
            bucket: "databasus".into(),
            path_style: true,
            ..Default::default()
        }],
        jobs: vec![
            job("keycloak-primary", "infra", "postgres", "keycloak", 5432),
            job("keycloak-secondary", "infra", "postgres", "keycloak", 5440),
            job("immich", "media", "postgres", "immich", 5432),
            job("riftbound-mongodb", "media", "mongodb", "riftbound", 27017),
        ],
        ..Default::default()
    };
    let mut env = BTreeMap::new();
    for (k, v) in [
        ("DATABASUS_EMAIL", "tech@example.test"),
        ("DATABASUS_PASSWORD", TECH_PW),
        ("HC_API_KEY_INFRA", KEY_INFRA),
        ("HC_API_KEY_MEDIA", KEY_MEDIA),
        ("S3_S3_TEST_ACCESS_KEY", S3_ACCESS),
        ("S3_S3_TEST_SECRET_KEY", S3_SECRET),
    ] {
        env.insert(k.to_string(), v.to_string());
    }
    for j in [
        "KEYCLOAK_PRIMARY",
        "KEYCLOAK_SECONDARY",
        "IMMICH",
        "RIFTBOUND_MONGODB",
    ] {
        env.insert(
            format!("DBADMIN_{j}_USER"),
            format!("admin-{}", j.to_lowercase()),
        );
        env.insert(format!("DBADMIN_{j}_PASSWORD"), ADMIN_PW.to_string());
    }
    let hc = FakeHealthchecks::new(&[KEY_INFRA, KEY_MEDIA]);
    hc.add_channel(KEY_INFRA, CHANNEL_ID, "Mail", "email");
    hc.add_channel(KEY_MEDIA, CHANNEL_ID, "Mail", "email");
    Bench {
        db: FakeDatabasus::new("tech@example.test", TECH_PW),
        hc,
        plan,
        env: Arc::new(Mutex::new(env)),
    }
}

impl Bench {
    fn deps(&self) -> SyncDeps {
        SyncDeps {
            databasus: Some(Arc::new(self.db.clone())),
            zerobyte: None,
            variables: None,
            hc: Arc::new(self.hc.clone()),
        }
    }
    fn opts(&self, dry_run: bool, delete_orphans: bool) -> SyncOptions {
        let env = self.env.clone();
        let f: EnvFn = Arc::new(move |k| env.lock().unwrap().get(k).cloned());
        SyncOptions {
            dry_run,
            delete_orphans,
            env: f,
            op: "op-test".into(),
        }
    }
    async fn run(&self, dry: bool, del: bool) -> (Report, Result<(), String>) {
        let mut r = Report::default();
        let res = synchronize(&self.plan, &self.deps(), &self.opts(dry, del), &mut r).await;
        (r, res.map_err(|e| e.to_string()))
    }
}

fn count(r: &Report, kind: &str, action: &str) -> usize {
    r.elements
        .iter()
        .filter(|e| e.kind == kind && e.action == action)
        .count()
}

#[tokio::test]
async fn simulation_writes_nothing() {
    let b = bench();
    let (r, res) = b.run(true, false).await;
    res.unwrap_or_else(|e| panic!("{e}\n{:#?}", r.elements));
    assert!(r.dry_run);
    assert_eq!(count(&r, "base", action::SIM_CREATED), 4);
    assert_eq!(count(&r, "check", action::SIM_CREATED), 4);
    assert_eq!(count(&r, "espace", action::SIM_CREATED), 2);
    assert!(b.db.writes().is_empty(), "{:?}", b.db.writes());
    assert!(b.hc.writes().is_empty());
}

#[tokio::test]
async fn apply_then_second_run_changes_nothing() {
    let b = bench();
    let (r, res) = b.run(false, false).await;
    res.unwrap_or_else(|e| panic!("{e}\n{:#?}", r.elements));
    assert_eq!(count(&r, "base", action::CREATED), 4);
    assert_eq!(count(&r, "check", action::CREATED), 4);
    assert_eq!(count(&r, "planning", action::CREATED), 4);
    assert_eq!(count(&r, "notifier", action::CREATED), 4);
    assert_eq!(
        count(&r, "stockage", action::CREATED),
        2,
        "un stockage par espace"
    );
    assert_eq!(b.hc.checks(KEY_INFRA).len(), 2);
    assert_eq!(b.hc.checks(KEY_MEDIA).len(), 2);
    // les secrets sont envoyés aux outils, jamais conservés dans le rapport
    assert_eq!(
        b.db.stored_s3_keys("s3-test"),
        Some((S3_ACCESS.into(), S3_SECRET.into()))
    );
    let json = serde_json::to_string(&r).unwrap() + &r.text() + &r.markdown();
    for secret in [
        TECH_PW, KEY_INFRA, KEY_MEDIA, S3_ACCESS, S3_SECRET, ADMIN_PW,
    ] {
        assert!(!json.contains(secret), "{secret} dans le rapport");
    }
    // la base est enregistrée avec un compte en lecture seule généré, jamais l'administrateur
    let dbs = b.db.databases_of("Silvain.EU | Infra");
    assert!(
        dbs.iter()
            .all(|d| d.settings.username.starts_with("limited-")),
        "{dbs:?}"
    );
    // deuxième exécution : tout est inchangé, aucune écriture
    let before = b.db.writes().len();
    let hc_before = b.hc.writes().len();
    let (r2, res2) = b.run(false, false).await;
    res2.unwrap_or_else(|e| panic!("{e}\n{:#?}", r2.elements));
    assert!(
        r2.elements.iter().all(|e| e.action == action::UNCHANGED),
        "{:#?}",
        r2.elements
    );
    assert_eq!(b.db.writes().len(), before);
    assert_eq!(b.hc.writes().len(), hc_before);
}

#[tokio::test]
async fn targeted_modifications_are_named() {
    let mut b = bench();
    b.run(false, false).await.1.unwrap();
    b.plan.jobs[0].grace_secs = 3600;
    b.plan.jobs[0].cron = "30 3 * * *".into();
    b.plan.jobs[0].local_cron = "30 3 * * *".into();
    b.plan.jobs[0].retention.daily = 14;
    b.plan.jobs[1].port = 5441;
    let (r, res) = b.run(false, false).await;
    res.unwrap_or_else(|e| panic!("{e}\n{:#?}", r.elements));
    let detail = |kind: &str, key: &str| {
        r.elements
            .iter()
            .find(|e| e.kind == kind && e.key == key)
            .map(|e| (e.action.clone(), e.detail.clone()))
    };
    assert_eq!(
        detail("check", "db-keycloak-primary"),
        Some((action::UPDATED.into(), "schedule, grace".into()))
    );
    assert_eq!(
        detail("planning", "keycloak-primary"),
        Some((action::UPDATED.into(), "planning, rétention".into()))
    );
    assert_eq!(
        detail("base", "keycloak-secondary"),
        Some((action::UPDATED.into(), "port".into()))
    );
    assert_eq!(count(&r, "base", action::UNCHANGED), 3);
}

#[tokio::test]
async fn orphans_are_listed_and_only_managed_checks_are_deleted() {
    let b = bench();
    b.run(false, false).await.1.unwrap();
    let mk = |slug: &str, tags: &str| Check {
        uuid: format!("u-{slug}"),
        name: slug.into(),
        slug: slug.into(),
        tags: tags.into(),
        grace: 3600,
        ..Default::default()
    };
    b.hc.seed(KEY_INFRA, mk("ancien", TAG_MANAGED));
    b.hc.seed(KEY_INFRA, mk("manuel", "perso"));
    b.hc.seed(
        KEY_INFRA,
        mk("cron-appli", &format!("{TAG_MANAGED} {TAG_CRONS}")),
    );
    b.hc.seed(KEY_INFRA, mk("db-immich", TAG_MANAGED)); // job du namespace media rangé dans le mauvais projet
    let (r, res) = b.run(false, false).await;
    res.unwrap_or_else(|e| panic!("{e}\n{:#?}", r.elements));
    let orphans: Vec<&str> = r
        .elements
        .iter()
        .filter(|e| e.action == action::ORPHAN)
        .map(|e| e.key.as_str())
        .collect();
    assert_eq!(
        orphans,
        ["ancien", "db-immich"],
        "ni les checks non gérés ni ceux des crons"
    );
    assert!(r
        .warnings
        .iter()
        .any(|w| w.contains("mal rangé") || w.contains("sans job")));
    // simulation + suppression demandée : rien n'est supprimé
    let (_, _) = b.run(true, true).await;
    assert_eq!(b.hc.checks(KEY_INFRA).len(), 6);
    let (r, _) = b.run(false, true).await;
    let del: Vec<&str> = r
        .elements
        .iter()
        .filter(|e| e.action == action::DELETED)
        .map(|e| e.key.as_str())
        .collect();
    assert_eq!(
        del,
        ["ancien"],
        "le check mal rangé n'est jamais supprimé automatiquement"
    );
    let left: Vec<String> = b.hc.checks(KEY_INFRA).into_iter().map(|c| c.slug).collect();
    assert!(
        left.contains(&"manuel".to_string())
            && left.contains(&"cron-appli".to_string())
            && !left.contains(&"ancien".to_string())
    );
}

#[tokio::test]
async fn a_check_owned_by_the_crons_is_never_overwritten() {
    let b = bench();
    b.hc.seed(
        KEY_INFRA,
        Check {
            uuid: "u-x".into(),
            slug: "db-keycloak-primary".into(),
            tags: TAG_CRONS.into(),
            grace: 3600,
            ..Default::default()
        },
    );
    let (r, res) = b.run(false, false).await;
    assert!(res.is_err());
    let e = r
        .elements
        .iter()
        .find(|e| e.action == action::FAILED && e.key == "db-keycloak-primary")
        .expect("échec");
    assert!(e.detail.contains(TAG_CRONS), "{}", e.detail);
    assert_eq!(
        count(&r, "base", action::CREATED),
        3,
        "les autres jobs continuent"
    );
}

#[tokio::test]
async fn one_failing_job_does_not_stop_the_others() {
    let b = bench();
    b.env.lock().unwrap().remove("DBADMIN_IMMICH_USER");
    let (r, res) = b.run(false, false).await;
    let err = res.unwrap_err();
    assert!(
        err.starts_with("1 élément(s) en échec : base immich"),
        "{err}"
    );
    let e = r
        .elements
        .iter()
        .find(|e| e.action == action::FAILED)
        .unwrap();
    assert_eq!((e.kind.as_str(), e.key.as_str()), ("base", "immich"));
    assert!(
        e.detail.contains("aucune lecture Coolify configurée"),
        "{}",
        e.detail
    );
    assert_eq!(count(&r, "base", action::CREATED), 3);
}

#[tokio::test]
async fn missing_variables_are_listed_by_name_only() {
    let b = bench();
    b.env.lock().unwrap().remove("HC_API_KEY_MEDIA");
    b.env.lock().unwrap().remove("DATABASUS_PASSWORD");
    let (_, res) = b.run(false, false).await;
    assert_eq!(
        res.unwrap_err(),
        "variables d'environnement absentes : DATABASUS_PASSWORD, HC_API_KEY_MEDIA"
    );
}

#[tokio::test]
async fn one_api_key_for_two_namespaces_is_refused_before_any_write() {
    let b = bench();
    b.env
        .lock()
        .unwrap()
        .insert("HC_API_KEY_MEDIA".into(), KEY_INFRA.into());
    let (_, res) = b.run(false, false).await;
    let e = res.unwrap_err();
    assert!(
        e.contains("HC_API_KEY_INFRA et HC_API_KEY_MEDIA contiennent la même clé"),
        "{e}"
    );
    assert!(!e.contains(KEY_INFRA));
    assert!(b.db.writes().is_empty() && b.hc.writes().is_empty());
}

#[tokio::test]
async fn a_wrong_databasus_password_stops_before_anything_is_written() {
    let b = bench();
    b.env
        .lock()
        .unwrap()
        .insert("DATABASUS_PASSWORD".into(), "mauvais".into());
    let (_, res) = b.run(false, false).await;
    let e = res.unwrap_err();
    assert!(e.contains("401") && !e.contains("mauvais"), "{e}");
    assert!(b.hc.writes().is_empty());
}

#[tokio::test]
async fn the_webhook_follows_the_uuid_of_the_check() {
    let b = bench();
    b.run(false, false).await.1.unwrap();
    let uuid =
        b.hc.checks(KEY_INFRA)
            .into_iter()
            .find(|c| c.slug == "db-keycloak-primary")
            .unwrap()
            .uuid;
    let n =
        b.db.notifiers_of("Silvain.EU | Infra")
            .into_iter()
            .find(|n| n.name == "ping-db-keycloak-primary")
            .unwrap();
    assert_eq!(
        n.settings.webhook_url,
        format!("https://ping.test/ping/{uuid}")
    );
    assert_eq!(n.settings.accepted_categories.len(), 2);
}

#[tokio::test]
async fn the_check_carries_the_resolved_channel_and_marker_tags() {
    let b = bench();
    b.run(false, false).await.1.unwrap();
    let ck =
        b.hc.checks(KEY_INFRA)
            .into_iter()
            .find(|c| c.slug == "db-keycloak-primary")
            .unwrap();
    assert_eq!(ck.channels, CHANNEL_ID);
    assert!(ck.is_managed() && ck.tags.contains("databasus") && ck.tags.contains("infra"));
    assert_eq!(
        (ck.schedule.as_str(), ck.tz.as_str()),
        ("0 2 * * *", "Europe/Paris")
    );
    assert_eq!(ck.methods, "POST");
}

#[tokio::test]
async fn a_missing_channel_is_an_actionable_failure_without_creating_a_silent_check() {
    let b = bench();
    let hc = FakeHealthchecks::new(&[KEY_INFRA, KEY_MEDIA]);
    let b = Bench { hc, ..b }; // aucun canal défini dans les projets
    let (r, res) = b.run(false, false).await;
    assert!(res.is_err());
    let e = r
        .elements
        .iter()
        .find(|e| e.action == action::FAILED && e.kind == "check")
        .unwrap();
    assert!(
        e.detail.contains("introuvable dans le projet")
            || e.detail.contains("clé API du mauvais projet"),
        "{}",
        e.detail
    );
    assert!(b.hc.checks(KEY_INFRA).is_empty());
}

#[tokio::test]
async fn a_databasus_outage_is_reduced_for_the_caller() {
    let b = bench();
    b.db.fail_with(Some(deployer_application::backups::BackupError::Network(
        "databasus : service injoignable".into(),
    )));
    let mut r = Report::default();
    let err = synchronize(&b.plan, &b.deps(), &b.opts(false, false), &mut r)
        .await
        .unwrap_err();
    assert!(err.reduced("op-1").contains("[reseau_indisponible]"));
}

#[tokio::test]
async fn an_existing_account_can_be_kept() {
    let mut b = bench();
    b.plan.jobs.truncate(1);
    b.plan.jobs[0].readonly_account = "utiliser_existant".into();
    b.plan.namespaces.truncate(1);
    let (r, res) = b.run(false, false).await;
    res.unwrap_or_else(|e| panic!("{e}\n{:#?}", r.elements));
    let e = r.elements.iter().find(|e| e.kind == "base").unwrap();
    assert!(
        e.detail.contains("compte administrateur conservé"),
        "{}",
        e.detail
    );
    assert_eq!(
        b.db.databases_of("Silvain.EU | Infra")[0].settings.username,
        "admin-keycloak_primary"
    );
}

#[tokio::test]
async fn the_credential_origin_is_reported_without_values() {
    let b = bench();
    let (r, _) = b.run(false, false).await;
    assert_eq!(r.credentials.len(), 4);
    assert!(r.credentials[0]
        .origin
        .contains("DBADMIN_KEYCLOAK_PRIMARY_*"));
}
