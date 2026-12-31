//! Résolution de jobs.yaml contre le dépôt de test partagé avec les tests Go (`internal/sauvegardes/testdata`).

use deployer_adapters::FsDepot;
use deployer_domain::backups::depot::{Depot, MemDepot};
use deployer_domain::backups::generate::{check_backups_md, generate, parse_lock, render_serve};
use deployer_domain::backups::jobs::*;
use deployer_domain::backups::resolve::*;
use deployer_domain::backups::JobPlan;
use deployer_domain::domaines::{SourceUrls, UrlService};
use std::collections::BTreeMap;

const TESTDATA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../domain/testdata/sauvegardes"
);

fn depot() -> FsDepot {
    FsDepot::new(format!("{TESTDATA}/depot"))
}

fn jobs_text(modif: &[(&str, &str)]) -> String {
    let mut s = std::fs::read_to_string(format!("{TESTDATA}/jobs.yaml")).unwrap();
    for (a, b) in modif {
        assert!(s.contains(a), "motif absent du fichier de test : {a:?}");
        s = s.replacen(a, b, 1);
    }
    s
}

fn jobs(modif: &[(&str, &str)]) -> JobsFile {
    JobsFile::decode(&jobs_text(modif)).unwrap()
}

/// Domaines Coolify de test : (stack, service) → résultat de la résolution d'URL.
struct Urls(Vec<(&'static str, &'static str, UrlService)>);
impl SourceUrls for Urls {
    fn url_du_service(&self, stack: &str, service: &str) -> UrlService {
        self.0
            .iter()
            .find(|(st, sv, _)| *st == stack && *sv == service)
            .map(|(_, _, u)| u.clone())
            .unwrap_or(UrlService::Introuvable)
    }
}

fn coolify_urls() -> Urls {
    Urls(vec![
        (
            "data2/backups/databasus",
            "databasus",
            UrlService::Trouvee("https://databasus.example.test".into()),
        ),
        (
            "data2/backups/zerobyte",
            "zerobyte",
            UrlService::Trouvee("https://zerobyte.example.test".into()),
        ),
    ])
}

fn run_with(
    f: &JobsFile,
    d: &dyn Depot,
    env: &[(&str, &str)],
    secrets: bool,
    lock: Option<Lock>,
) -> Analysis {
    run_urls(f, d, env, secrets, lock, Some(&coolify_urls()))
}

fn run_urls(
    f: &JobsFile,
    d: &dyn Depot,
    env: &[(&str, &str)],
    secrets: bool,
    lock: Option<Lock>,
    urls: Option<&dyn SourceUrls>,
) -> Analysis {
    let m: BTreeMap<String, String> = env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let lookup = move |k: &str| m.get(k).cloned();
    analyze(
        f,
        &Options {
            depot: d,
            lock,
            env: &lookup,
            verify_secrets: secrets,
            urls,
        },
    )
}

fn run(f: &JobsFile, env: &[(&str, &str)], secrets: bool) -> Analysis {
    run_with(f, &depot(), env, secrets, None)
}

fn job<'a>(r: &'a Analysis, key: &str) -> &'a JobPlan {
    r.plan
        .jobs
        .iter()
        .find(|j| j.key == key)
        .unwrap_or_else(|| panic!("job {key} absent"))
}

#[test]
fn valid_file_gives_the_expected_plan() {
    let r = run(&jobs(&[]), &[], false);
    assert!(r.ok(), "{:?}", r.errors());
    let kp = job(&r, "keycloak-primary");
    assert_eq!(
        (
            kp.path.as_str(),
            kp.host.as_str(),
            kp.port,
            kp.database.as_str(),
            kp.retention.yearly
        ),
        ("reseau", "keycloak-database", 5432, "keycloak", 3)
    );
    let im = job(&r, "immich");
    assert_eq!(
        (im.retention.daily, im.grace_secs, im.database.as_str()),
        (7, 1800, "immich")
    );
    let ks = job(&r, "keycloak-secondary");
    assert_eq!(
        (ks.path.as_str(), ks.host.as_str(), ks.port, ks.grace_secs),
        ("passerelle", "100.64.0.42", 5440, 7200)
    );
    let rb = job(&r, "riftbound-mongodb");
    assert_eq!(
        (rb.kind.as_str(), rb.port, rb.database.as_str()),
        ("mongodb", 5441, "riftbound")
    );
    assert_eq!(r.plan.databasus_url, "https://databasus.example.test");
    assert_eq!(
        r.plan.healthchecks_ping_url,
        "https://ping.hc.example.test/ping"
    );
    assert_eq!(r.plan.healthchecks_url, "https://ping.hc.example.test");
    assert!(r.has(Level::Warning, "5499"), "{:?}", r.diagnostics);
    assert!(r.plan.check().is_ok());
}

#[test]
fn coherence_errors_are_reported() {
    let ns_media =
        "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }";
    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, Vec<(String, String)>, &str)> = vec![
        ("service absent", vec![("data2/immich#postgres".into(), "data2/immich#absent".into())], "service \"absent\" absent"),
        ("stack absente", vec![("data2/immich#postgres".into(), "data2/nulle#postgres".into())], "aucun compose.yaml"),
        ("type incohérent", vec![("source: data2/immich#postgres\n      type: postgres".into(), "source: data2/immich#postgres\n      type: mongodb".into())], "incohérent avec l'image"),
        ("autre serveur sans via", vec![("      source: project/riftbound/mongodb#mongodb\n      type: mongodb\n      via: tailscale-db-backup".into(), "      source: project/riftbound/mongodb#mongodb\n      type: mongodb".into())], "précisez via"),
        ("passerelle inconnue", vec![("via: tailscale-db-backup\n      cron: \"30 2".into(), "via: inconnue\n      cron: \"30 2".into())], "n'est pas dans l'agent Tailscale"),
        ("rétention absente", vec![("    retention: { horaires: 24, quotidiennes: 7, hebdomadaires: 4, mensuelles: 3, annuelles: 1 }\n    check".into(), "    check".into())], "rétention absente ou vide"),
        ("rétention vide", vec![("retention: { horaires: 24, quotidiennes: 10, hebdomadaires: 8, mensuelles: 5, annuelles: 3 }".into(), "retention: { horaires: 0 }".into())], "rétention absente ou vide"),
        ("slug en double", vec![("slug: db-immich, grace: 30m".into(), "slug: db-keycloak-primary".into())], "déjà utilisé"),
        ("cron invalide", vec![("\"15 2 * * *\"".into(), "\"75 2 * * *\"".into())], "hors des bornes"),
        ("namespace inconnu", vec![("namespace: media\n      source: data2/immich".into(), "namespace: nulle\n      source: data2/immich".into())], "namespace \"nulle\" non défini"),
        ("stockage inconnu", vec![("stockage: s3-test\n  fuseau".into(), "stockage: autre\n  fuseau".into())], "stockage \"autre\" non défini"),
        ("pas d'alias db-backup", vec![("source: data2/immich#postgres".into(), "source: data2/immich#postgres-isole".into())], "n'a pas d'alias sur le réseau db-backup"),
        ("grâce trop courte", vec![("grace: 30m".into(), "grace: 30s".into())], "inférieure à 1 minute"),
        ("mode physique", vec![("mode: logique".into(), "mode: physique".into())], "defauts.database.mode"),
        ("direct sans hôte", vec![("via: tailscale-db-backup\n      cron: \"30 2".into(), "via: direct\n      cron: \"30 2".into())], "serveurs.project.hote"),
        ("base MongoDB absente", vec![("check: { slug: db-riftbound }\n      base: riftbound\n".into(), "check: { slug: db-riftbound }\n".into())], "base: obligatoire pour MongoDB"),
        ("variable gateway absente", vec![(ns_media.into(), format!("{ns_media}\n  neuf: {{ nom: \"Neuf\" }}"))], "HC_API_KEY_NEUF non déclarée"),
        ("projet_id invalide", vec![(ns_media.into(), "  media: { nom: \"Multimédia\", healthchecks: { projet_id: \"pas-un-uuid\", canaux: [{ nom: \"Email\" }] } }".into())], "UUID attendu"),
        ("canal A_FOURNIR", vec![(ns_media.into(), "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: A_FOURNIR }] } }".into())], "nom exact de l'intégration à fournir"),
        ("canal vide", vec![(ns_media.into(), "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"\" }] } }".into())], "canal : nom d'intégration vide"),
        ("A_FOURNIR", vec![("database: databasus".into(), "database: A_FOURNIR".into())], "A_FOURNIR"),
    ];
    for (name, modif, expected) in cases {
        let m: Vec<(&str, &str)> = modif
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let r = run(&jobs(&m), &[], false);
        assert!(
            !r.ok() && r.has(Level::Error, expected),
            "{name} : erreur {expected:?} attendue, obtenu {:?}",
            r.diagnostics
        );
    }
}

#[test]
fn a_gateway_that_is_not_a_tailscale_node_is_refused() {
    let r = run(
        &jobs(&[(
            "service: tailscale-db-backup, serveur",
            "service: headscale, serveur",
        )]),
        &[],
        false,
    );
    assert!(
        r.has(Level::Error, "n'est pas un nœud Tailscale"),
        "{:?}",
        r.diagnostics
    );
}

#[test]
fn direct_path_and_detour_warning() {
    let with_server = (
        "passerelles:",
        "serveurs:\n  project: { hote: project.example.test }\npasserelles:",
    );
    let r = run(
        &jobs(&[
            (
                "via: tailscale-db-backup\n      cron: \"30 2",
                "via: direct\n      cron: \"30 2",
            ),
            with_server,
        ]),
        &[],
        false,
    );
    assert!(r.ok(), "{:?}", r.errors());
    let j = job(&r, "keycloak-secondary");
    assert_eq!(
        (j.path.as_str(), j.host.as_str(), j.port),
        ("direct", "project.example.test", 54930)
    );
    let r = run(
        &jobs(&[
            (
                "via: tailscale-db-backup\n      cron: \"15 3",
                "via: direct\n      cron: \"15 3",
            ),
            with_server,
        ]),
        &[],
        false,
    );
    assert!(
        r.has(Level::Error, "ne publie pas le port 27017"),
        "{:?}",
        r.diagnostics
    );
    let r = run(
        &jobs(&[(
            "source: data2/immich#postgres\n      type: postgres",
            "source: data2/immich#postgres\n      type: postgres\n      via: tailscale-db-backup",
        )]),
        &[],
        false,
    );
    assert!(
        r.has(
            Level::Error,
            "est sur le serveur \"project\", la source sur \"data2\""
        ),
        "{:?}",
        r.diagnostics
    );
}

#[test]
fn secrets_are_checked_by_name_and_never_shown() {
    let f = jobs(&[]);
    let r = run(&f, &[], true);
    for v in [
        "DATABASUS_EMAIL",
        "HC_API_KEY_INFRA",
        "HC_API_KEY_MEDIA",
        "S3_S3_TEST_ACCESS_KEY",
        "S3_S3_TEST_SECRET_KEY",
        "ZEROBYTE_API_KEY",
        "RESTIC_S3_TEST_PASSWORD",
    ] {
        assert!(
            r.has(Level::Error, &format!("{v} absente")),
            "{v} doit être signalée : {:?}",
            r.errors()
        );
    }
    let all = [
        ("DATABASUS_EMAIL", "x"),
        ("DATABASUS_PASSWORD", "x"),
        ("S3_S3_TEST_ACCESS_KEY", "x"),
        ("S3_S3_TEST_SECRET_KEY", "x"),
        ("ZEROBYTE_API_KEY", "x"),
        ("RESTIC_S3_TEST_PASSWORD", "x"),
        ("HC_API_KEY_INFRA", "x"),
        ("HC_API_KEY_MEDIA", "x"),
    ];
    assert!(
        run(&f, &all, true).ok(),
        "{:?}",
        run(&f, &all, true).errors()
    );
}

#[test]
fn unknown_keys_are_refused() {
    assert!(JobsFile::decode("version: 2\nport: 5432\n").is_err());
}

#[test]
fn lock_wins_and_serve_json_is_stable() {
    let f = jobs(&[]);
    let r1 = run(&f, &[], false);
    assert_eq!(
        r1.lock.gateways["tailscale-db-backup"]["keycloak-secondary"],
        5440
    );
    let lock = Lock {
        version: 1,
        gateways: BTreeMap::from([(
            "tailscale-db-backup".to_string(),
            BTreeMap::from([("riftbound-mongodb".to_string(), 5440u16)]),
        )]),
    };
    let r3 = run_with(&f, &depot(), &[], false, Some(lock));
    assert_eq!(job(&r3, "riftbound-mongodb").port, 5440);
    assert_ne!(job(&r3, "keycloak-secondary").port, 5440);
    let p = &r1.plan.gateways[0];
    let existing = depot().read(&p.serve_file).unwrap();
    let a = render_serve(&existing, p).unwrap();
    assert_eq!(render_serve(&a, p).unwrap(), a, "rendu non idempotent");
    for v in [
        r#""5440": { "TCPForward": "keycloak-postgres:5432" }"#,
        r#""5441": { "TCPForward": "riftbound-database:27017" }"#,
        r#""5499": { "TCPForward": "autre:1234" }"#,
    ] {
        assert!(a.contains(v), "{v} absent de :\n{a}");
    }
    // génération : verrou + serve.json, changement détecté
    let g = generate(&r1, &depot(), "jobs.lock.yaml", "").unwrap();
    assert_eq!(g.len(), 2);
    assert!(g.iter().all(|x| x.changed));
    assert_eq!(parse_lock(&g[0].content).unwrap(), r1.lock);
    assert!(render_serve("pas du json", p).is_err());
}

#[test]
fn backups_md_is_cross_checked() {
    let f = jobs(&[]);
    let mut r = run(&f, &[], false);
    check_backups_md(&mut r, &f, &depot());
    assert!(r.has(Level::Warning, "db-autre"), "{:?}", r.diagnostics);
    assert!(
        r.has(Level::Warning, "db-keycloak-secondary"),
        "{:?}",
        r.diagnostics
    );
}

#[test]
fn a_replica_alone_is_flagged_but_not_with_a_primary() {
    let head = "## data2.silvain.eu\n\n| Stack | Chemin | Contenu | Type | Outil | Cron | Rétention | Check | Manque |\n|---|---|---|---|---|---|---|---|---|\n";
    let primary = "| keycloak/database | `/a` | primaire | base de données | DB | `0 2 * * *` | 7 | `db-keycloak-primary` | |\n";
    let replica = "| keycloak/database | `/b` | réplique | base de données (réplique) | DB via la passerelle | `30 2 * * *` | 7 | `db-keycloak-secondary` | |\n";
    for (name, lines, flagged) in [
        ("seule", replica.to_string(), true),
        ("avec primaire", format!("{primary}{replica}"), false),
    ] {
        let d = MemDepot::default().with("BACKUPS.md", &format!("{head}{lines}"));
        let f = jobs(&[]);
        let mut r = run(&f, &[], false);
        check_backups_md(&mut r, &f, &d);
        assert_eq!(
            r.has(Level::Warning, "réplique déclarée comme seule sauvegarde"),
            flagged,
            "{name} : {:?}",
            r.diagnostics
        );
    }
}

#[test]
fn database_name_differing_from_compose_is_a_warning() {
    let r = run(
        &jobs(&[(
            "check: { slug: db-immich, grace: 30m }\n      base: immich",
            "check: { slug: db-immich, grace: 30m }\n      base: autre",
        )]),
        &[],
        false,
    );
    assert!(
        r.ok()
            && r.has(
                Level::Warning,
                "base: \"autre\" diffère du nom trouvé dans le compose (\"immich\")"
            ),
        "{:?}",
        r.diagnostics
    );
    let r = run(
        &jobs(&[(
            "check: { slug: db-immich, grace: 30m }\n      base: immich",
            "check: { slug: db-immich, grace: 30m }",
        )]),
        &[],
        false,
    );
    assert!(r.ok());
    assert_eq!(job(&r, "immich").database, "postgres");
    assert!(r.has(
        Level::Warning,
        "base: \"postgres\" diffère du nom trouvé dans le compose (\"immich\")"
    ));
}

#[test]
fn namespaces_channels_and_variable_lines() {
    let f = jobs(&[("  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }", "  media: { nom: \"Multimédia\", healthchecks: { projet: \"HC Media\", canaux: [{ nom: \"Astreinte\", type: email }] }, databasus: { workspace: \"Photos\" } }")]);
    let r = run(&f, &[], false);
    assert!(r.ok(), "{:?}", r.diagnostics);
    for n in &r.plan.namespaces {
        if n.key == "media" {
            assert_eq!(
                (n.workspace.as_str(), n.healthchecks_project.as_str()),
                ("Photos", "HC Media")
            );
        }
        if n.key == "infra" {
            assert_eq!(n.workspace, n.name);
        }
    }
    for j in &r.plan.jobs {
        let want = if j.namespace == "media" {
            "Astreinte"
        } else {
            "Email"
        };
        assert_eq!(
            (
                j.channels.len(),
                j.channels[0].name.as_str(),
                j.channels[0].kind.as_str()
            ),
            (1, want, "email"),
            "{}",
            j.key
        );
    }
    assert!(
        r.has(
            Level::Info,
            "variables attendues : HC_API_KEY_MEDIA ; canaux d'alerte : « Astreinte » (email)"
        ),
        "{:?}",
        r.diagnostics
    );
    let r = run(&f, &[("HC_API_KEY_MEDIA", "valeur-secrete")], true);
    assert!(r.has(Level::Info, "HC_API_KEY_INFRA : absente"));
    assert!(r
        .diagnostics
        .iter()
        .all(|d| !d.message.contains("valeur-secrete")));
}

#[test]
fn optional_channels_keep_absent_versus_empty() {
    let r = run(
        &jobs(&[(
            "description: \"Infra\", healthchecks: { canaux: [{ nom: \"Email\" }] } }",
            "description: \"Infra\" }",
        )]),
        &[],
        false,
    );
    assert!(
        r.ok()
            && r.has(
                Level::Warning,
                "aucun canal d'alerte : les échecs ne seront pas notifiés"
            ),
        "{:?}",
        r.diagnostics
    );
    for j in &r.plan.jobs {
        if j.namespace == "infra" {
            assert!(!j.channels_defined && j.channels.is_empty(), "{}", j.key);
        }
        if j.namespace == "media" {
            assert!(j.channels_defined && j.channels.len() == 1);
        }
    }
    let r = run(
        &jobs(&[(
            "description: \"Infra\", healthchecks: { canaux: [{ nom: \"Email\" }] } }",
            "description: \"Infra\", healthchecks: { canaux: [] } }",
        )]),
        &[],
        false,
    );
    assert!(
        r.ok()
            && r.has(
                Level::Warning,
                "liste vide : les canaux du check seront retirés"
            )
    );
    assert!(r
        .plan
        .jobs
        .iter()
        .filter(|j| j.namespace == "infra")
        .all(|j| j.channels_defined && j.channels.is_empty()));
}

#[test]
fn channel_id_validation() {
    const ID: &str = "5dff4735-f074-4b4d-857e-acf758def289";
    let media = "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }";
    let with = |c: &str| {
        run(
            &jobs(&[(
                media,
                &format!("  media: {{ nom: \"Multimédia\", healthchecks: {{ canaux: [{c}] }} }}"),
            )]),
            &[],
            false,
        )
    };
    assert!(!with(&format!("{{ id: {ID}, type: email }}")).has(Level::Error, "canal"));
    assert!(with("{ id: pas-un-uuid, type: email }").has(Level::Error, "UUID attendu"));
    let f = jobs(&[
        (
            media,
            &format!(
                "  media: {{ nom: \"Multimédia\", healthchecks: {{ canaux: [{{ id: {ID} }}] }} }}"
            ),
        ),
        (
            "healthchecks: { canaux: [{ nom: \"Email\" }] } }",
            &format!("healthchecks: {{ canaux: [{{ id: {ID} }}] }} }}"),
        ),
    ]);
    assert!(run(&f, &[], false).has(Level::Error, "un seul projet"));
}

#[test]
fn credentials_follow_the_engine_convention_and_overrides() {
    let r = run(&jobs(&[]), &[], false);
    assert!(r.ok(), "{:?}", r.errors());
    for j in &r.plan.jobs {
        let id = &j.credentials;
        assert!(!id.user.is_empty() && !id.password.is_empty(), "{}", j.key);
        match j.kind.as_str() {
            "postgres" => assert!(
                id.user[0] == "POSTGRES_USER" && !id.declared_user.is_empty(),
                "{}: {id:?}",
                j.key
            ),
            "mongodb" => assert!(
                id.user[0] == "MONGO_INITDB_ROOT_USERNAME"
                    && id.password[0] == "MONGO_INITDB_ROOT_PASSWORD"
            ),
            _ => {}
        }
    }
    let mut f = jobs(&[]);
    f.jobs.database.get_mut("immich").unwrap().credentials = Some(Credentials {
        user: "MON_USER".into(),
        password: "MON_MDP".into(),
        also: vec![],
    });
    let r = run(&f, &[], false);
    let p = job(&r, "immich");
    assert_eq!(
        (p.credentials.user.clone(), p.credentials.password.clone()),
        (vec!["MON_USER".to_string()], vec!["MON_MDP".to_string()])
    );
    f.jobs.database.get_mut("immich").unwrap().credentials = Some(Credentials {
        user: "mauvais nom".into(),
        ..Default::default()
    });
    assert!(!run(&f, &[], false).ok());
}

#[test]
fn coolify_links_are_attached_to_each_job() {
    let r = run(&jobs(&[]), &[], false);
    for j in &r.plan.jobs {
        assert!(
            j.credentials.resources.len() == 1
                && j.credentials.resources[0].uuid.starts_with("test-uuid-"),
            "{}: {:?}",
            j.key,
            j.credentials.resources
        );
    }
}

#[test]
fn files_plan() {
    let r = run(&jobs(&[]), &[], false);
    assert!(r.ok(), "{:?}", r.errors());
    assert_eq!(r.plan.zerobyte_url, "https://zerobyte.example.test");
    let by: BTreeMap<_, _> = r.plan.files.iter().map(|f| (f.key.as_str(), f)).collect();
    let p = by["paperless"];
    assert_eq!(
        (
            p.schedule.as_str(),
            p.volume.as_str(),
            p.sources.len(),
            p.include_paths.len()
        ),
        ("Paperless : documents", "cloud-infra/local/hdd", 3, 3)
    );
    assert_eq!(
        (p.retention.daily, p.retention.weekly, p.grace_secs),
        (14, 0, 14400)
    );
    let im = by["immich-fichiers"];
    assert_eq!(
        (
            im.retention.daily,
            im.retention.weekly,
            im.include_paths[0].as_str()
        ),
        (7, 4, "app-data/immich/library")
    );
    assert_eq!(r.plan.storages.len(), 1);
    assert_eq!(r.plan.storages[0].compression, "max");
    assert!(im.start_ping && !p.start_ping);
    let hs = by["headscale"];
    assert_eq!(
        (hs.machine.as_str(), hs.volume.as_str(), hs.before.as_str()),
        ("project", "cloud-infra/project/app-data", "sqlite")
    );
    assert_eq!(r.plan.volumes.len(), 2);
    assert!(
        r.has(Level::Warning, "project/backups-agent"),
        "{:?}",
        r.diagnostics
    );
    assert!(!r.has(Level::Warning, "RACINE du bucket"));
    assert_eq!(
        (
            r.plan.storages[0].bucket.as_str(),
            r.plan.storages[0].bucket_files.as_str()
        ),
        ("databasus", "zerobyte")
    );
    assert!(r.plan.check().is_ok());
}

#[test]
fn files_errors() {
    let cases: Vec<(&str, &str, &str, &str)> = vec![
        (
            "deux racines",
            r#"        - "data2/paperless#webserver:/usr/src/paperless/export""#,
            r#"        - "data2/paperless#autre-disque:/x""#,
            "scindez le job",
        ),
        (
            "volume nommé",
            "data2/immich#immich-server:/usr/src/app/upload",
            "data2/immich#immich-server:/cache",
            "volume",
        ),
        (
            "source non montée",
            "data2/immich#immich-server:/usr/src/app/upload",
            "data2/orphelin#app:/data",
            "/srv/donnees",
        ),
        (
            "service inconnu",
            "data2/immich#immich-server:/usr/src/app/upload",
            "data2/immich#fantome:/x",
            "fantome",
        ),
        (
            "chemin hors montage",
            "data2/immich#immich-server:/usr/src/app/upload",
            "data2/immich#immich-server:/ailleurs",
            "ailleurs",
        ),
        (
            "racine entière",
            "data2/immich#immich-server:/usr/src/app/upload",
            "data2/orphelin#app:/data",
            "",
        ),
        (
            "cron invalide",
            r#"cron: "0 4 * * *""#,
            r#"cron: "pas un cron""#,
            "cron",
        ),
        (
            "slug en double",
            "slug: files-paperless, grace: 4h",
            "slug: files-immich, grace: 4h",
            "files-immich",
        ),
        ("nom absent", "      nom: \"Immich : photos\"\n", "", "nom"),
        (
            "nom en double",
            "nom: \"Paperless : documents\"",
            "nom: \"Immich : photos\"",
            "Immich : photos",
        ),
        (
            "avant inconnu",
            "      avant: sqlite",
            "      avant: zip",
            "avant",
        ),
        (
            "agent inconnu",
            "      agent: project",
            "      agent: lune",
            "lune",
        ),
        (
            "stockage inconnu",
            r#"      cron: "30 4 * * *""#,
            "      cron: \"30 4 * * *\"\n      stockage: nulle-part",
            "nulle-part",
        ),
        (
            "rétention vide",
            "      retention: { quotidiennes: 14 }",
            "      retention: { quotidiennes: 0 }",
            "rétention",
        ),
    ];
    for (name, from, to, expected) in cases {
        let r = run(&jobs(&[(from, to)]), &[], false);
        assert!(
            !r.ok(),
            "{name} : une erreur était attendue : {:?}",
            r.diagnostics
        );
        if !expected.is_empty() {
            assert!(
                r.has(Level::Error, expected),
                "{name} : erreur {expected:?} attendue, obtenu {:?}",
                r.errors()
            );
        }
    }
}

fn files_job(name: &str, ns: &str, source: &str, cron: &str, before: &str, slug: &str) -> FilesJob {
    FilesJob {
        name: name.into(),
        namespace: ns.into(),
        sources: vec![source.into()],
        cron: cron.into(),
        before: before.into(),
        check: CheckJob {
            slug: slug.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn sidecar_snapshots_hot_copy_and_inactive_jobs() {
    let mut f = jobs(&[]);
    f.jobs.files.insert(
        "garage".into(),
        files_job(
            "Garage",
            "infra",
            "data2/garage#garage:/var/lib/garage/meta",
            "0 5 * * *",
            "garage-meta",
            "files-garage",
        ),
    );
    assert!(
        run(&f, &[], false).ok(),
        "{:?}",
        run(&f, &[], false).errors()
    );
    let mut f = jobs(&[]);
    f.jobs.files.insert(
        "pg".into(),
        files_job(
            "PG brut",
            "media",
            "data2/immich#postgres:/var/lib/postgresql/data",
            "0 6 * * *",
            "",
            "files-pg",
        ),
    );
    assert!(run(&f, &[], false).has(Level::Warning, "a_chaud"));
    f.jobs.files.get_mut("pg").unwrap().hot = true;
    assert!(!run(&f, &[], false).has(Level::Warning, "a_chaud"));
    let mut w = files_job(
        "Warpgate",
        "infra",
        "data2/warpgate#warpgate:/data",
        "0 7 * * *",
        "sqlite",
        "files-warpgate",
    );
    w.active = Some(false);
    f.jobs.files.insert("warpgate".into(), w);
    assert!(run(&f, &[], false)
        .plan
        .files
        .iter()
        .all(|p| p.key != "warpgate"));
}

#[test]
fn container_timezone_must_match_the_defaults() {
    let r = run(
        &jobs(&[("fuseau: UTC", "fuseau: Europe/Paris")]),
        &[],
        false,
    );
    assert!(r.has(Level::Error, "TZ=UTC"), "{:?}", r.diagnostics);
}

#[test]
fn start_ping_defaults_and_overrides() {
    let r = run(
        &jobs(&[
            ("    ping: { debut: true }\n", ""),
            ("      ping: { debut: false }\n", ""),
        ]),
        &[],
        false,
    );
    assert!(r.ok(), "{:?}", r.errors());
    assert!(r.plan.files.iter().all(|f| f.start_ping));
    let r = run(
        &jobs(&[
            ("    ping: { debut: true }", "    ping: { debut: false }"),
            (
                "      ping: { debut: false }",
                "      ping: { debut: true }",
            ),
        ]),
        &[],
        false,
    );
    for f in &r.plan.files {
        assert_eq!(f.start_ping, f.key == "paperless", "{}", f.key);
    }
}

#[test]
fn schedule_switches_are_parsed() {
    for (val, set, create, error) in [
        ("", false, false, false),
        ("false", true, false, false),
        ("FALSE", true, false, false),
        ("0", true, false, false),
        ("true", true, true, false),
        ("True", true, true, false),
        ("1", true, true, false),
        ("oui", true, false, true),
        ("vrai", true, false, true),
    ] {
        let env: Vec<(&str, &str)> = if set {
            vec![("ZEROBYTE_CREER_PLANNINGS", val)]
        } else {
            vec![]
        };
        let r = run(&jobs(&[]), &env, false);
        if error {
            assert!(
                !r.ok() && r.has(Level::Error, "ZEROBYTE_CREER_PLANNINGS"),
                "{val}: {:?}",
                r.diagnostics
            );
        } else {
            assert!(r.ok(), "{val}: {:?}", r.errors());
            assert_eq!(r.has(Level::Info, "première étape"), !create, "{val}");
        }
    }
    let r = run(
        &jobs(&[]),
        &[
            ("ZEROBYTE_RETIRER_ANCIENS", "true"),
            ("ZEROBYTE_CREER_PLANNINGS", "false"),
        ],
        false,
    );
    assert!(r.has(Level::Error, "refusé"), "{:?}", r.diagnostics);
}

#[test]
fn tailnet_ips_are_controlled() {
    let cases = [
        ("  git-db: 100.64.0.42\n", ""),
        ("  git-db: A_FOURNIR\n", "à fournir"),
        ("", "absent de la section noeuds"),
        ("  git-db: 192.168.1.5\n", "n'est pas dans 100.64.0.0/10"),
        ("  git-db: pas-une-ip\n", "n'est pas une adresse IPv4"),
        ("  git-db: 100.64.0.23\n", "déjà l'IP du serveur data2"),
        (
            "  git-db: 100.64.0.42\n  autre: 100.64.0.42\n",
            "déjà l'IP du nœud autre",
        ),
    ];
    for (nodes, error) in cases {
        let d = MemDepot::default().with(
            "commun/headscale/ips-tailnet.yaml",
            &format!("serveurs:\n  data2: 100.64.0.23\n  project: 100.64.0.13\nnoeuds:\n{nodes}"),
        );
        let res = tailnet_ip(&d, "git-db");
        match (error.is_empty(), res) {
            (true, Ok(ip)) => assert_eq!(ip, "100.64.0.42", "{nodes:?}"),
            (false, Err(e)) => assert!(
                e.contains(error),
                "{nodes:?} : {error:?} attendu, obtenu {e}"
            ),
            (_, other) => panic!("{nodes:?} : {other:?}"),
        }
    }
    let r = run(&jobs(&[(", ip_cle: git-db", "")]), &[], false);
    assert!(
        r.ok() && r.has(Level::Warning, "ne résout pas"),
        "{:?}",
        r.diagnostics
    );
}

#[test]
fn database_cron_stay_utc_whatever_the_files_timezone() {
    // `defauts.fuseau` est celui des jobs `files` (Zerobyte, TZ du conteneur) ; Databasus lit toujours ses cron en UTC.
    let mut f = jobs(&[("fuseau: UTC", "fuseau: Europe/Paris")]);
    f.jobs.files.clear();
    let r = run(&f, &[], false);
    assert!(r.ok(), "{:?}", r.errors());
    let j = job(&r, "keycloak-primary");
    assert_eq!(
        (j.local_cron.as_str(), j.cron.as_str(), j.timezone.as_str()),
        ("0 2 * * *", "0 2 * * *", "UTC")
    );
    assert!(!r.has(Level::Warning, "changement d'heure"));
}

#[test]
fn database_timezone_other_than_utc_is_refused() {
    let mut f = jobs(&[(
        "  database:\n    mode: logique",
        "  database:\n    fuseau: Europe/Paris\n    mode: logique",
    )]);
    f.jobs.files.clear();
    let r = run(&f, &[], false);
    assert!(
        r.has(Level::Error, "Databasus lit ses cron en UTC"),
        "{:?}",
        r.diagnostics
    );
}

#[test]
fn urls_come_from_unambiguous_coolify_domains_never_from_markdown() {
    let f = jobs(&[]);
    let d = depot();
    // Ambiguïté : aucune URL choisie, diagnostic explicite.
    let amb = Urls(vec![
        (
            "data2/backups/databasus",
            "databasus",
            UrlService::Ambigue(vec!["https://a.test".into(), "https://b.test".into()]),
        ),
        (
            "data2/backups/zerobyte",
            "zerobyte",
            UrlService::NonVerifiable("équipe Coolify illisible".into()),
        ),
    ]);
    let r = run_urls(&f, &d, &[], false, None, Some(&amb));
    assert_eq!(
        (r.plan.databasus_url.as_str(), r.plan.zerobyte_url.as_str()),
        ("", "")
    );
    assert!(
        r.has(Level::Warning, "plusieurs domaines Coolify"),
        "{:?}",
        r.diagnostics
    );
    assert!(
        r.has(Level::Warning, "non vérifiable"),
        "{:?}",
        r.diagnostics
    );
    // Hors ligne (aucune lecture Coolify) : pas d'URL inventée, information claire.
    let r = run_urls(&f, &d, &[], false, None, None);
    assert_eq!(r.plan.databasus_url, "");
    assert!(
        r.has(Level::Info, "aucune lecture Coolify"),
        "{:?}",
        r.diagnostics
    );
    // Une URL explicite (databasus.url) prime sur Coolify.
    let mut f2 = f.clone();
    f2.databasus.url = "https://explicite.test".into();
    let r = run_urls(&f2, &d, &[], false, None, Some(&coolify_urls()));
    assert_eq!(r.plan.databasus_url, "https://explicite.test");
}
