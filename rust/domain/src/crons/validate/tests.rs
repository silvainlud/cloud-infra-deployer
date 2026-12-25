use super::*;
use crate::crons::targets::targets;
use std::collections::BTreeMap;

const EXAMPLE: &str = r#"
version: 1
ressource: riftbound-batch
defauts:
  fuseau: UTC
  grace: 2h
destinations:
  spring:
    fichier: src/main/resources/application.properties
    format: properties
    valeur: uuid
  env:
    fichier: .env.prod
    format: dotenv
crons:
  prices:
    nom: "Prix"
    cron: "0 6 * * *"
    adopter: 05712BF6-23b8-4713-ac4d-ff3aec11f734
    chemins: { spring: app.job.prices.healthcheck-uuid, env: HC_PRICES }
    tags: [batch]
  sync-news:
    nom: "Actualités"
    periode: 1h
    grace: 30m
    canaux: [Email]
    actif: false
"#;

struct Files(Vec<&'static str>);
impl DestinationCheck for Files {
    fn check(&self, relative: &str) -> Result<(), String> {
        if relative == "lien" {
            return Err("sort du dépôt".into());
        }
        if self.0.contains(&relative) {
            Ok(())
        } else {
            Err("introuvable".into())
        }
    }
}

fn run(y: &str, o: &Options) -> Validation {
    validate(&CronsFile::parse(y).unwrap(), o)
}

fn messages(r: &Validation) -> String {
    r.diagnostics
        .iter()
        .map(|d| d.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn valid_plan() {
    let files = Files(vec![
        "src/main/resources/application.properties",
        ".env.prod",
    ]);
    let r = run(
        EXAMPLE,
        &Options {
            destinations: Some(&files),
            resource: "riftbound-batch".into(),
            maximum: 0,
        },
    );
    assert!(r.ok(), "{}", messages(&r));
    let p = r.plan.clone().unwrap();
    assert_eq!(p.crons.len(), 2);
    assert_eq!(
        (p.crons[0].key.as_str(), p.crons[1].key.as_str()),
        ("prices", "sync-news")
    );
    let (a, b) = (&p.crons[0], &p.crons[1]);
    assert_eq!(
        (
            a.slug.as_str(),
            a.timezone.as_str(),
            a.grace_secs,
            a.cron.as_str(),
            a.active
        ),
        ("riftbound-batch-prices", "UTC", 7200, "0 6 * * *", true)
    );
    assert_eq!(a.adopt, "05712bf6-23b8-4713-ac4d-ff3aec11f734");
    assert_eq!(
        (
            b.period_secs,
            b.cron.as_str(),
            b.timezone.as_str(),
            b.grace_secs,
            b.active,
            b.channels.len()
        ),
        (3600, "", "", 1800, false, 1)
    );
    assert_eq!(
        a.check_tags("riftbound-batch"),
        "cloud-infra-crons cron-source:riftbound-batch batch"
    );
    assert_eq!(
        p.check(20),
        Ok(()),
        "le plan produit doit passer le contrôle de la gateway"
    );
    let p2 = run(EXAMPLE, &Options::default()).plan.unwrap();
    assert_eq!(p2.sha256, p.sha256, "empreinte stable");
    let p3 = run(
        &EXAMPLE.replace("\"Prix\"", "\"Prix 2\""),
        &Options::default(),
    )
    .plan
    .unwrap();
    assert_ne!(p3.sha256, p.sha256, "empreinte sensible au contenu");
}

#[test]
fn default_timezone_and_grace() {
    let r = run("version: 1\nressource: riftbound-batch\ncrons:\n  a-b:\n    nom: X\n    cron: '0 6 * * *'\n", &Options::default());
    assert!(r.ok(), "{}", messages(&r));
    let c = &r.plan.unwrap().crons[0];
    assert_eq!((c.timezone.as_str(), c.grace_secs), ("UTC", 3600));
}

#[test]
fn refusals() {
    let base = |c: &str| {
        format!("version: 1\nressource: riftbound-batch\ndestinations:\n  d:\n    fichier: .env.prod\n    format: dotenv\ncrons:\n{c}")
    };
    let cases: Vec<(&str, String, &str)> = vec![
        ("cron et periode", base("  ab:\n    nom: X\n    cron: '0 6 * * *'\n    periode: 1h\n"), "exclusifs"),
        ("ni cron ni periode", base("  ab:\n    nom: X\n"), "cron ou periode obligatoire"),
        ("quatre champs", base("  ab:\n    nom: X\n    cron: '0 6 * *'\n"), "cinq champs"),
        ("six champs", base("  ab:\n    nom: X\n    cron: '0 0 6 * * *'\n"), "cinq champs"),
        ("minute hors bornes", base("  ab:\n    nom: X\n    cron: '60 6 * * *'\n"), "hors de 0-59"),
        ("fuseau inconnu", base("  ab:\n    nom: X\n    cron: '0 6 * * *'\n    fuseau: Mars/Olympus\n"), "inconnu"),
        ("fuseau avec periode", base("  ab:\n    nom: X\n    periode: 1h\n    fuseau: UTC\n"), "fuseau n'a pas de sens"),
        ("grace trop courte", base("  ab:\n    nom: X\n    periode: 1h\n    grace: 10s\n"), "entre 1 minute et 7 jours"),
        ("grace trop longue", base("  ab:\n    nom: X\n    periode: 1h\n    grace: 8j\n"), "entre 1 minute et 7 jours"),
        ("clé invalide", base("  A_b:\n    nom: X\n    periode: 1h\n"), "clé invalide"),
        ("destination inconnue", base("  ab:\n    nom: X\n    periode: 1h\n    chemins: { zzz: A }\n"), "destination \"zzz\" inconnue"),
        ("chemin dotenv invalide", base("  ab:\n    nom: X\n    periode: 1h\n    chemins: { d: 'a.b' }\n"), "nom de variable invalide"),
        ("chemin dupliqué", base("  ab:\n    nom: X\n    periode: 1h\n    chemins: { d: A }\n  cd:\n    nom: Y\n    periode: 1h\n    chemins: { d: A }\n"), "déjà utilisé"),
        ("nom dupliqué", base("  ab:\n    nom: X\n    periode: 1h\n  cd:\n    nom: X\n    periode: 1h\n"), "nom déjà utilisé"),
        ("tag réservé", base("  ab:\n    nom: X\n    periode: 1h\n    tags: [cloud-infra-deployer]\n"), "réservé"),
        ("tag source", base("  ab:\n    nom: X\n    periode: 1h\n    tags: ['cron-source:autre']\n"), "réservé"),
        ("URL dans la description", base("  ab:\n    nom: X\n    periode: 1h\n    description: 'voir https://x.y'\n"), "pas d'URL"),
        ("adopter invalide", base("  ab:\n    nom: X\n    periode: 1h\n    adopter: abc\n"), "uuid invalide"),
        ("ressource différente", base("  ab:\n    nom: X\n    periode: 1h\n"), "l'action est configurée"),
    ];
    for (name, y, expected) in cases {
        let o = Options {
            resource: if name == "ressource différente" {
                "autre-ressource".into()
            } else {
                String::new()
            },
            ..Default::default()
        };
        let r = run(&y, &o);
        assert!(!r.ok() && r.plan.is_none(), "{name} : refus attendu");
        assert!(
            messages(&r).contains(expected),
            "{name} : « {expected} » attendu dans\n{}",
            messages(&r)
        );
    }
}

#[test]
fn strict_schema() {
    for (name, y) in [
        ("clé inconnue", "version: 1\nressource: riftbound-batch\nextra: 1\n"),
        ("clé inconnue cron", "version: 1\nressource: riftbound-batch\ncrons:\n  ab:\n    nom: X\n    webhook: https://x\n"),
        ("deux documents", "version: 1\n---\nversion: 1\n"),
        ("vide", ""),
    ] {
        assert!(CronsFile::parse(y).is_err(), "{name} : refus attendu");
    }
}

#[test]
fn destinations() {
    let files = Files(vec![".env.prod"]);
    let y = |dest: &str| {
        format!("version: 1\nressource: riftbound-batch\ndestinations:\n{dest}crons:\n  ab:\n    nom: X\n    periode: 1h\n")
    };
    for (file, expected) in [
        ("absent.properties", "introuvable"),
        ("/etc/passwd", "absolu"),
        ("../x", ".."),
        ("a/../b", "non normalisé"),
        ("lien", "sort du dépôt"),
    ] {
        let r = run(
            &y(&format!("  d:\n    fichier: {file}\n    format: dotenv\n")),
            &Options {
                destinations: Some(&files),
                ..Default::default()
            },
        );
        assert!(
            !r.ok() && messages(&r).contains(expected),
            "{file} : {expected:?} attendu dans {}",
            messages(&r)
        );
    }
    let six: String = (0..6)
        .map(|i| {
            format!(
                "  d{}:\n    fichier: .env.prod\n    format: dotenv\n",
                (b'a' + i) as char
            )
        })
        .collect();
    let r = run(&y(&six), &Options::default());
    assert!(
        !r.ok() && messages(&r).contains("5 au plus"),
        "{}",
        messages(&r)
    );
    let r = run(
        &y("  d:\n    fichier: .env.prod\n    format: dotenv\n"),
        &Options {
            destinations: Some(&files),
            ..Default::default()
        },
    );
    assert!(
        r.ok() && messages(&r).contains("aucun cron ne l'utilise"),
        "{}",
        messages(&r)
    );
    assert!(run(
        "version: 1\nressource: riftbound-batch\ncrons:\n  ab:\n    nom: X\n    periode: 1h\n",
        &Options::default()
    )
    .ok());
}

#[test]
fn check_rejects_a_tampered_plan() {
    let plan = run(EXAMPLE, &Options::default()).plan.unwrap();
    let tamper = |f: &dyn Fn(&mut Plan)| {
        let mut p = plan.clone();
        f(&mut p);
        p.sha256 = p.compute(); // empreinte recalculée : seul le contenu est en cause
        p.check(20)
    };
    type Tamper = Box<dyn Fn(&mut Plan)>;
    let cases: Vec<(&str, Tamper)> = vec![
        (
            "slug d'une autre ressource",
            Box::new(|p| p.crons[0].slug = "db-keycloak".into()),
        ),
        (
            "tag réservé",
            Box::new(|p| p.crons[0].tags = vec!["cloud-infra-deployer".into()]),
        ),
        (
            "cron à six champs",
            Box::new(|p| p.crons[0].cron = "0 0 6 * * *".into()),
        ),
        (
            "url dans le nom",
            Box::new(|p| p.crons[0].name = "http://x".into()),
        ),
        ("grâce nulle", Box::new(|p| p.crons[0].grace_secs = 0)),
        ("cron et période", Box::new(|p| p.crons[0].period_secs = 60)),
        (
            "fuseau inconnu",
            Box::new(|p| p.crons[0].timezone = "Nulle/Part".into()),
        ),
        (
            "maximum dépassé",
            Box::new(|p| {
                let c = p.crons.clone();
                p.crons.extend(c)
            }),
        ),
        (
            "canal libre",
            Box::new(|p| p.crons[0].channels = vec!["a;b".into()]),
        ),
    ];
    for (name, f) in &cases {
        assert!(tamper(f.as_ref()).is_err(), "{name} : refus attendu");
    }
    let mut p = plan.clone();
    p.resource = "autre-ressource".into();
    assert!(p.check(20).is_err(), "empreinte incorrecte : refus attendu");
    assert_eq!(tamper(&|p| p.crons.truncate(1)), Ok(()));
    assert!(plan.check(1).unwrap_err().contains("maximum"));
}

#[test]
fn targets_per_destination() {
    let f = CronsFile::parse(EXAMPLE).unwrap();
    let urls: BTreeMap<String, String> = [
        (
            "prices",
            "https://ping.example/ping/05712bf6-23b8-4713-ac4d-ff3aec11f734",
        ),
        ("sync-news", "https://ping.example/ping/aaaa"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let t = targets(&f, &urls);
    assert_eq!(t.len(), 2);
    assert_eq!(t[0].id, "env");
    assert_eq!(t[1].id, "spring");
    assert_eq!(
        (t[0].writes[0].path.as_str(), t[0].writes[0].value.as_str()),
        ("HC_PRICES", urls["prices"].as_str())
    );
    assert_eq!(
        (t[1].writes[0].path.as_str(), t[1].writes[0].value.as_str()),
        (
            "app.job.prices.healthcheck-uuid",
            "05712bf6-23b8-4713-ac4d-ff3aec11f734"
        )
    );
}
