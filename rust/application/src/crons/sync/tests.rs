use super::*;
use crate::backups::fakes::FakeHealthchecks;
use crate::backups::HealthchecksFactory;
use deployer_domain::crons::{validate, CronsFile, Options as ValidateOptions};

const KEY: &str = "HC-KEY";
const EMAIL: &str = "11111111-0000-4000-8000-000000000001";

const TWO: &str = "
version: 1
ressource: batch
crons:
  prices:
    nom: Prix
    cron: \"0 6 * * *\"
    grace: 2h
  news:
    nom: Actualités
    periode: 1h
    grace: 30m
";

struct Bench {
    fake: FakeHealthchecks,
    hc: std::sync::Arc<dyn HealthchecksPort>,
}

fn bench() -> Bench {
    let fake = FakeHealthchecks::new(&[KEY]);
    fake.add_channel(KEY, EMAIL, "Email", "email");
    let hc = fake.client(KEY);
    Bench { fake, hc }
}

fn plan(y: &str) -> Plan {
    let r = validate(&CronsFile::parse(y).unwrap(), &ValidateOptions::default());
    assert!(r.ok(), "plan de test invalide : {:?}", r.diagnostics);
    r.plan.unwrap()
}

impl Bench {
    async fn sync(
        &self,
        p: &Plan,
        dry: bool,
        delete: bool,
    ) -> (CronsReport, Result<(), BackupError>) {
        let o = SyncOptions {
            dry_run: dry,
            delete_orphans: delete,
            ping_base: "https://ping.example/ping".into(),
            maximum: 20,
            op: "op1".into(),
        };
        let mut r = CronsReport::default();
        let res = synchronize(&*self.hc, p, &o, &mut r).await;
        (r, res)
    }
    fn checks(&self) -> Vec<crate::backups::Check> {
        self.fake.checks(KEY)
    }
}

fn states(r: &CronsReport) -> String {
    r.elements
        .iter()
        .map(|e| format!("{}={}", e.key, e.state))
        .collect::<Vec<_>>()
        .join(" ")
}

fn spec(name: &str, slug: &str, tags: &str) -> Spec {
    Spec {
        name: name.into(),
        slug: slug.into(),
        tags: tags.into(),
        timeout_secs: 3600,
        grace_secs: 600,
        ..Default::default()
    }
}

fn with_nom(y: &str, nom: &str, extra: &str) -> String {
    y.replacen(
        &format!("    nom: {nom}\n"),
        &format!("    nom: {nom}\n{extra}"),
        1,
    )
}

#[tokio::test]
async fn creation_dry_run_and_idempotence() {
    let b = bench();
    let p = plan(TWO);
    let (r, res) = b.sync(&p, true, true).await;
    assert!(res.is_ok());
    assert_eq!(states(&r), "news=cree prices=cree");
    assert!(b.checks().is_empty());
    assert!(
        r.elements.iter().all(|e| e.ping_url.is_empty()),
        "pas d'URL en simulation"
    );
    let (r, res) = b.sync(&p, false, true).await;
    assert!(res.is_ok());
    assert_eq!(states(&r), "news=cree prices=cree");
    let cks = b.checks();
    assert_eq!(cks.len(), 2);
    let by = |s: &str| cks.iter().find(|c| c.slug == s).cloned().unwrap();
    let (prices, news) = (by("batch-prices"), by("batch-news"));
    assert_eq!(
        (
            prices.schedule.as_str(),
            prices.tz.as_str(),
            prices.grace,
            prices.tags.as_str(),
            prices.name.as_str()
        ),
        (
            "0 6 * * *",
            "UTC",
            7200,
            "cloud-infra-crons cron-source:batch",
            "Prix"
        )
    );
    assert_eq!(
        (news.timeout, news.schedule.as_str(), news.grace),
        (3600, "", 1800)
    );
    assert_eq!(
        prices.channels, EMAIL,
        "canaux par défaut = tous ceux du projet"
    );
    assert_eq!(prices.channels, news.channels);
    assert!(r.elements.iter().all(|e| e
        .ping_url
        .starts_with("https://ping.example/ping/00000000-0000-0000-0000-")));
    let (r2, res) = b.sync(&p, false, true).await;
    assert!(res.is_ok());
    assert_eq!(states(&r2), "news=inchange prices=inchange");
    assert_eq!(
        r.elements.iter().map(|e| &e.ping_url).collect::<Vec<_>>(),
        r2.elements.iter().map(|e| &e.ping_url).collect::<Vec<_>>(),
        "URL stable"
    );
    let p2 = plan(&TWO.replacen("grace: 2h", "grace: 3h", 1));
    let (r3, res) = b.sync(&p2, false, true).await;
    assert!(res.is_ok());
    assert_eq!(states(&r3), "news=inchange prices=mis_a_jour");
    assert_eq!(r3.elements[1].detail, "grace");
    assert_eq!(b.checks().len(), 2);
    assert_eq!(
        r3.elements[1].ping_url, r.elements[1].ping_url,
        "UUID stable à la mise à jour"
    );
}

#[tokio::test]
async fn urls_are_removed_from_the_sanitized_report() {
    let b = bench();
    let (r, _) = b.sync(&plan(TWO), false, true).await;
    assert!(!r.counts().contains("ping"));
    assert!(r
        .without_urls()
        .elements
        .iter()
        .all(|e| e.ping_url.is_empty()));
    assert!(
        !r.elements[0].ping_url.is_empty(),
        "l'original garde ses URL"
    );
}

#[tokio::test]
async fn purge_is_bounded_by_both_ownership_tags() {
    let b = bench();
    let three = format!("{TWO}  trois:\n    nom: Trois\n    periode: 2h\n  quatre:\n    nom: Quatre\n    periode: 3h\n");
    assert!(b.sync(&plan(&three), false, true).await.1.is_ok());
    for s in [
        Spec {
            schedule: "0 2 * * *".into(),
            tz: "UTC".into(),
            timeout_secs: 0,
            ..spec("db", "db-keycloak", "cloud-infra-deployer databasus infra")
        },
        spec("autre", "autre-x", "cloud-infra-crons cron-source:autre"),
        spec("main", "main", "perso"),
        spec("sans slug", "", ""),
    ] {
        b.hc.upsert(&s).await.unwrap();
    }
    let before = b.checks().len();
    let reduced = three.replacen("  quatre:\n    nom: Quatre\n    periode: 3h\n", "", 1);
    let (r, res) = b.sync(&plan(&reduced), true, true).await;
    assert!(res.is_ok());
    assert!(states(&r).contains("quatre=orphelin") && b.checks().len() == before);
    assert_eq!(
        r.elements.last().unwrap().detail,
        "absent de crons.yaml : serait supprimé"
    );
    let (r, res) = b.sync(&plan(&reduced), false, true).await;
    assert!(res.is_ok());
    assert!(
        states(&r).contains("quatre=supprime") && b.checks().len() == before - 1,
        "{}",
        states(&r)
    );
    for s in ["db-keycloak", "autre-x", "main"] {
        assert!(
            b.checks().iter().any(|c| c.slug == s),
            "{s} ne doit jamais être supprimé"
        );
    }
    let less = reduced.replacen("  trois:\n    nom: Trois\n    periode: 2h\n", "", 1);
    let n = b.checks().len();
    let (r, res) = b.sync(&plan(&less), false, false).await;
    assert!(res.is_ok());
    assert!(states(&r).contains("trois=orphelin") && b.checks().len() == n);
    let only = "version: 1\nressource: batch\ncrons:\n  prices:\n    nom: Prix\n    cron: '0 6 * * *'\n    grace: 2h\n";
    let (_, res) = b.sync(&plan(only), false, true).await;
    assert!(res.unwrap_err().to_string().contains("plus de la moitié"));
    assert_eq!(b.checks().len(), n);
}

#[tokio::test]
async fn an_empty_plan_needs_purge_complete() {
    let b = bench();
    assert!(b.sync(&plan(TWO), false, true).await.1.is_ok());
    let empty = "version: 1\nressource: batch\n";
    let n = b.checks().len();
    let (_, res) = b.sync(&plan(empty), false, true).await;
    assert!(res.unwrap_err().to_string().contains("plan vide"));
    assert_eq!(b.checks().len(), n);
    assert!(
        b.sync(&plan(empty), true, true).await.1.is_err(),
        "refus aussi en simulation"
    );
    let (r, res) = b
        .sync(
            &plan(&format!("{empty}purge_complete: true\n")),
            false,
            true,
        )
        .await;
    assert!(res.is_ok());
    assert_eq!(states(&r), "news=supprime prices=supprime");
    assert!(b.checks().is_empty());
    assert!(
        b.sync(&plan(empty), false, true).await.1.is_ok(),
        "rien à purger"
    );
}

#[tokio::test]
async fn a_slug_without_the_mark_is_never_overwritten() {
    for tags in [
        "",
        "cloud-infra-deployer",
        "cloud-infra-crons",
        "cloud-infra-crons cron-source:autre",
    ] {
        let b = bench();
        b.hc.upsert(&spec("occupé", "batch-prices", tags))
            .await
            .unwrap();
        let (r, res) = b.sync(&plan(TWO), false, true).await;
        assert!(
            res.is_err() && states(&r).contains("prices=echec") && states(&r).contains("news=cree"),
            "tags {tags:?} : {}",
            states(&r)
        );
        let ck = &b.checks()[0];
        assert_eq!((ck.name.as_str(), ck.tags.as_str()), ("occupé", tags));
    }
}

#[tokio::test]
async fn adoption_takes_over_an_existing_check_by_uuid() {
    let b = bench();
    let (manual, _) =
        b.hc.upsert(&Spec {
            schedule: "0 1 * * *".into(),
            tz: "Europe/Paris".into(),
            timeout_secs: 0,
            grace_secs: 600,
            ..spec("à la main", "", "")
        })
        .await
        .unwrap();
    let y = with_nom(TWO, "Prix", &format!("    adopter: {}\n", manual.uuid));
    let (r, res) = b.sync(&plan(&y), true, true).await;
    assert!(res.is_ok() && states(&r).contains("prices=adopte") && b.checks().len() == 1);
    let (r, res) = b.sync(&plan(&y), false, true).await;
    assert!(
        res.is_ok() && states(&r).contains("prices=adopte"),
        "{}",
        states(&r)
    );
    let prices = b
        .checks()
        .into_iter()
        .find(|c| c.uuid == manual.uuid)
        .unwrap();
    assert_eq!(
        (
            prices.slug.as_str(),
            prices.name.as_str(),
            prices.tz.as_str(),
            prices.tags.as_str(),
            prices.grace
        ),
        (
            "batch-prices",
            "Prix",
            "UTC",
            "cloud-infra-crons cron-source:batch",
            7200
        )
    );
    assert!(r
        .elements
        .iter()
        .find(|e| e.key == "prices")
        .unwrap()
        .ping_url
        .ends_with(&format!("/{}", manual.uuid)));
    let (r, res) = b.sync(&plan(&y), false, true).await;
    assert!(res.is_ok() && states(&r).contains("prices=inchange"));
    let (r, res) = b.sync(&plan(TWO), false, true).await;
    assert!(res.is_ok() && states(&r).contains("prices=inchange") && b.checks().len() == 2);
}

#[tokio::test]
async fn adoption_refusals() {
    let b = bench();
    let unknown = "11111111-2222-4333-8444-555555555555";
    let (r, res) = b
        .sync(
            &plan(&with_nom(TWO, "Prix", &format!("    adopter: {unknown}\n"))),
            false,
            true,
        )
        .await;
    assert!(
        res.is_err()
            && states(&r).contains("prices=echec")
            && r.elements[1].detail.contains("introuvable"),
        "{}",
        states(&r)
    );
    for (name, tags) in [
        ("sauvegardes", "cloud-infra-deployer db"),
        ("autre ressource", "cloud-infra-crons cron-source:autre"),
    ] {
        let b = bench();
        let (ck, _) =
            b.hc.upsert(&spec(name, &format!("x-{}", name.replace(' ', "-")), tags))
                .await
                .unwrap();
        let (r, res) = b
            .sync(
                &plan(&with_nom(
                    TWO,
                    "Prix",
                    &format!("    adopter: {}\n", ck.uuid),
                )),
                false,
                true,
            )
            .await;
        assert!(
            res.is_err() && states(&r).contains("prices=echec"),
            "{name}"
        );
        let got = &b.checks()[0];
        assert_eq!(
            (got.name.as_str(), got.tags.as_str()),
            (name, tags),
            "{name} : ne doit pas être modifié"
        );
    }
    let b = bench();
    b.sync(&plan(TWO), false, true).await.1.unwrap();
    let (other, _) = b.hc.upsert(&spec("main", "main", "")).await.unwrap();
    let (r, res) = b
        .sync(
            &plan(&with_nom(
                TWO,
                "Prix",
                &format!("    adopter: {}\n", other.uuid),
            )),
            false,
            true,
        )
        .await;
    assert!(
        res.is_err() && states(&r).contains("prices=echec"),
        "slug déjà pris : {}",
        states(&r)
    );
}

#[tokio::test]
async fn pause_and_channels() {
    let b = bench();
    let y = with_nom(TWO, "Actualités", "    actif: false\n    canaux: [Email]\n");
    let (r, res) = b.sync(&plan(&y), false, true).await;
    assert!(res.is_ok());
    assert_eq!(states(&r), "news=cree prices=cree");
    for c in b.checks() {
        match c.slug.as_str() {
            "batch-news" => assert!(c.status == "paused" && c.channels == EMAIL, "{c:?}"),
            _ => assert_ne!(c.status, "paused"),
        }
    }
    let (r, _) = b.sync(&plan(&y), false, true).await;
    assert_eq!(states(&r), "news=inchange prices=inchange");
    let b = bench();
    let (r, res) = b
        .sync(
            &plan(&with_nom(TWO, "Actualités", "    canaux: [Slack]\n")),
            false,
            true,
        )
        .await;
    assert!(res.is_err());
    assert_eq!(states(&r), "news=echec prices=cree");
    assert!(r.elements[0].detail.contains("introuvable"));
}

#[tokio::test]
async fn a_failure_postpones_the_purge() {
    let b = bench();
    b.sync(
        &plan(&format!("{TWO}  trois:\n    nom: Trois\n    periode: 2h\n")),
        false,
        true,
    )
    .await
    .1
    .unwrap();
    let n = b.checks().len();
    let (r, res) = b
        .sync(
            &plan(&with_nom(TWO, "Actualités", "    canaux: [Slack]\n")),
            false,
            true,
        )
        .await;
    assert!(res.is_err() && b.checks().len() == n);
    assert!(
        r.elements.last().unwrap().detail.contains("reportée"),
        "{:?}",
        r.elements
    );
}

#[tokio::test]
async fn a_tampered_plan_is_refused() {
    let b = bench();
    let mut p = plan(TWO);
    p.crons[0].slug = "db-keycloak".into();
    p.sha256 = p.compute();
    assert!(b.sync(&p, false, true).await.1.is_err() && b.checks().is_empty());
    let mut p = plan(TWO);
    p.crons[0].tags = vec!["cron-source:autre".into()];
    p.sha256 = p.compute();
    assert!(b.sync(&p, false, true).await.1.is_err());
    let o = SyncOptions {
        dry_run: false,
        delete_orphans: true,
        ping_base: "x".into(),
        maximum: 1,
        op: "op".into(),
    };
    let mut r = CronsReport::default();
    let e = synchronize(&*b.hc, &plan(TWO), &o, &mut r)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("maximum"), "{e}");
}

#[test]
fn the_ownership_tag_matches_the_backups_constant() {
    assert_eq!(TAG_MARK, crate::backups::TAG_CRONS);
}
