use super::ports::*;
use super::*;
use crate::deploy::fakes::ManualClock;
use crate::ports::InfraRepo;
use crate::AppError;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use deployer_domain::docker_images::scan::{
    SbomOutcome, ScanMethod, ScanReport, ScanTarget, VulnSeverity, Vulnerability,
};
use deployer_domain::docker_images::versions::RegistryTag;
use deployer_domain::docker_images::view::{
    ReferenceKind, RepositoryTags, ResolvedImage, TreatmentState,
};
use deployer_domain::docker_images::{
    DockerImageDeclaration, DockerImageUpdatePolicy, ImageUpdateStatus, MinAgeSource,
};
use deployer_domain::{Catalog, NetworkDiagram};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn t0() -> DateTime<Utc> {
    "2026-03-01T12:00:00Z".parse().unwrap()
}

struct Repo(Mutex<Vec<DockerImageDeclaration>>);
#[async_trait]
impl InfraRepo for Repo {
    async fn catalog(&self) -> Result<Catalog, AppError> {
        Ok(Catalog::default())
    }
    async fn diagram(&self) -> Result<NetworkDiagram, AppError> {
        unreachable!()
    }
    async fn docker_images(&self) -> Result<Vec<DockerImageDeclaration>, AppError> {
        Ok(self.0.lock().unwrap().clone())
    }
}

fn decl(stack: &str, service: &str, reference: &str) -> DockerImageDeclaration {
    let parsed = deployer_domain::docker_images::references::parse_reference(reference);
    DockerImageDeclaration {
        stack: stack.into(),
        service: service.into(),
        file: format!("src/{stack}/compose.yaml"),
        min_age_seconds: 2 * 86_400,
        min_age_source: MinAgeSource::BuiltIn,
        scan: true,
        reference: reference.into(),
        repository: parsed.repository,
        current_tag: parsed.tag,
        tag_expression: parsed.tag_expression,
        digest: parsed.digest,
        update_policy: DockerImageUpdatePolicy::Major,
    }
}

#[derive(Default)]
struct Registry {
    tags: Mutex<HashMap<String, Result<RepositoryTags, String>>>,
    digests: Mutex<HashMap<String, Result<ResolvedImage, String>>>,
    tag_calls: AtomicUsize,
}
impl Registry {
    fn set_tags(&self, repository: &str, names: &[(&str, i64)]) {
        let tags = names
            .iter()
            .map(|(name, age_days)| RegistryTag {
                name: (*name).into(),
                published_at: Some(t0() - Duration::days(*age_days)),
            })
            .collect();
        self.tags.lock().unwrap().insert(
            repository.into(),
            Ok(RepositoryTags {
                tags,
                dates_unavailable: None,
            }),
        );
    }
    fn digest(n: u8) -> ResolvedImage {
        ResolvedImage {
            digest: format!("sha256:{}", format!("{n:02x}").repeat(32)),
            platform: "linux/amd64".into(),
        }
    }
}
#[async_trait]
impl DockerImageRegistry for Registry {
    async fn tags(&self, repository: &str) -> Result<RepositoryTags, String> {
        self.tag_calls.fetch_add(1, Ordering::SeqCst);
        self.tags
            .lock()
            .unwrap()
            .get(repository)
            .cloned()
            .unwrap_or_else(|| Err("dépôt inconnu".into()))
    }
    async fn resolve(
        &self,
        repository: &str,
        reference: &str,
        _platform: &str,
    ) -> Result<ResolvedImage, String> {
        self.digests
            .lock()
            .unwrap()
            .get(&format!("{repository}:{reference}"))
            .cloned()
            .unwrap_or_else(|| Err("référence inconnue".into()))
    }
}

struct Scanner {
    sbom: Mutex<Result<SbomOutcome, String>>,
    image: Mutex<Result<(), String>>,
    calls: Mutex<Vec<&'static str>>,
}
impl Scanner {
    fn new() -> Self {
        Self {
            sbom: Mutex::new(Ok(SbomOutcome::Unusable {
                reason: "aucun SBOM".into(),
            })),
            image: Mutex::new(Ok(())),
            calls: Mutex::new(vec![]),
        }
    }
    fn report(target: &ScanTarget, method: ScanMethod) -> ScanReport {
        ScanReport {
            target: target.clone(),
            method,
            scanned_at: t0(),
            vulnerabilities: vec![Vulnerability {
                id: "CVE-2026-1".into(),
                package: "openssl".into(),
                installed_version: "3.0".into(),
                fixed_version: Some("3.1".into()),
                severity: VulnSeverity::High,
                title: None,
                url: None,
            }],
            counts: Default::default(),
            db_version: Some("2".into()),
            db_updated_at: None,
            warnings: vec![],
            fallback_reason: None,
        }
    }
}
#[async_trait]
impl ImageScanner for Scanner {
    async fn scan_sbom(&self, target: &ScanTarget) -> Result<SbomOutcome, String> {
        self.calls.lock().unwrap().push("sbom");
        match &*self.sbom.lock().unwrap() {
            Ok(SbomOutcome::Scanned { .. }) => Ok(SbomOutcome::Scanned {
                report: Self::report(target, ScanMethod::Sbom),
            }),
            other => other.clone(),
        }
    }
    async fn scan_image(&self, target: &ScanTarget) -> Result<ScanReport, String> {
        self.calls.lock().unwrap().push("image");
        self.image
            .lock()
            .unwrap()
            .clone()
            .map(|()| Self::report(target, ScanMethod::Image))
    }
}

#[derive(Default)]
struct Vars {
    managed: Mutex<Vec<String>>,
    managed_value: Mutex<Option<VariableLookup>>,
    resource: Mutex<Option<VariableLookup>>,
}
#[async_trait]
impl ImageVariables for Vars {
    async fn managed_applications(
        &self,
        _variable: &str,
    ) -> Result<Vec<ManagedApplication>, String> {
        Ok(self
            .managed
            .lock()
            .unwrap()
            .iter()
            .map(|alias| ManagedApplication {
                alias: alias.clone(),
            })
            .collect())
    }
    async fn managed_value(&self, _application: &str, _variable: &str) -> VariableLookup {
        self.managed_value
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(VariableLookup::Absent)
    }
    async fn resource_value(&self, _stack: &str, _variable: &str) -> VariableLookup {
        self.resource
            .lock()
            .unwrap()
            .clone()
            .unwrap_or(VariableLookup::Absent)
    }
}

struct Fixture {
    service: ImagesService,
    registry: Arc<Registry>,
    scanner: Arc<Scanner>,
    vars: Arc<Vars>,
    cache: Arc<MemoryImageCache>,
    clock: Arc<ManualClock>,
    repo: Arc<Repo>,
}

fn fixture(decls: Vec<DockerImageDeclaration>) -> Fixture {
    let repo = Arc::new(Repo(Mutex::new(decls)));
    let registry = Arc::new(Registry::default());
    let scanner = Arc::new(Scanner::new());
    let vars = Arc::new(Vars::default());
    let cache = Arc::new(MemoryImageCache::new());
    let clock = Arc::new(ManualClock::new(t0()));
    let service = ImagesService::new(
        repo.clone(),
        registry.clone(),
        cache.clone(),
        clock.clone(),
        ImagesConfig::default(),
    )
    .with_scanner(scanner.clone())
    .with_variables(vars.clone());
    Fixture {
        service,
        registry,
        scanner,
        vars,
        cache,
        clock,
        repo,
    }
}

async fn run_all(f: &Fixture, only: Option<&str>) -> Preparation {
    let preparation = f.service.prepare(only).await.unwrap();
    for scan in &preparation.scans {
        let _ = f.service.scan_target(&scan.target).await;
    }
    preparation
}

fn entry<'a>(
    view: &'a deployer_domain::docker_images::view::ImageInventoryView,
    id: &str,
) -> &'a deployer_domain::docker_images::view::ImageEntry {
    view.images
        .iter()
        .find(|e| e.id == id)
        .unwrap_or_else(|| panic!("entrée {id}"))
}

#[tokio::test]
async fn avant_tout_traitement_chaque_entree_est_en_attente_sans_appel_reseau() {
    let f = fixture(vec![decl("data2/db", "pg", "postgres:16.2")]);
    let view = f.service.view().await.unwrap();
    assert_eq!(f.registry.tag_calls.load(Ordering::SeqCst), 0);
    let e = entry(&view, "data2/db/pg");
    assert_eq!(e.versions.state, TreatmentState::Pending);
    assert_eq!(e.status, ImageUpdateStatus::Pending);
    assert_eq!(e.scan_current.report.state, TreatmentState::Pending);
    assert!(!view.busy, "en attente ne veut pas dire en cours");
}

#[tokio::test]
async fn les_resultats_arrivent_entree_par_entree_et_une_erreur_n_en_bloque_pas_une_autre() {
    let f = fixture(vec![
        decl("a", "pg", "postgres:16.2"),
        decl("b", "x", "docker.io/o/broken:1.0.0"),
    ]);
    f.registry.set_tags(
        "docker.io/library/postgres",
        &[("16.2", 90), ("16.4", 30), ("17.0", 30)],
    );
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/postgres:16.2".into(),
        Ok(Registry::digest(1)),
    );
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/postgres:17.0".into(),
        Ok(Registry::digest(2)),
    );
    let preparation = run_all(&f, None).await;
    assert!(preparation.failures >= 1);
    let view = f.service.view().await.unwrap();
    let pg = entry(&view, "a/pg");
    assert_eq!(pg.versions.state, TreatmentState::Available);
    assert_eq!(pg.status, ImageUpdateStatus::UpdateAvailable);
    let suggested = pg
        .versions
        .result
        .as_ref()
        .unwrap()
        .selection
        .suggested
        .as_ref()
        .unwrap();
    assert_eq!(suggested.tag, "17.0");
    assert_eq!(pg.scan_current.report.state, TreatmentState::Available);
    assert_eq!(
        pg.scan_suggested.as_ref().unwrap().report.state,
        TreatmentState::Available,
        "la suggestion est analysée séparément"
    );
    let broken = entry(&view, "b/x");
    assert_eq!(broken.versions.state, TreatmentState::Error);
    assert_eq!(broken.status, ImageUpdateStatus::RegistryUnavailable);
}

#[tokio::test]
async fn plusieurs_services_partagent_un_depot_mais_gardent_leur_entree_et_relance_ciblee() {
    let f = fixture(vec![
        decl("a", "one", "postgres:16.2"),
        decl("b", "two", "postgres:16.2"),
    ]);
    f.registry
        .set_tags("docker.io/library/postgres", &[("16.2", 90), ("16.3", 30)]);
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/postgres:16.2".into(),
        Ok(Registry::digest(1)),
    );
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/postgres:16.3".into(),
        Ok(Registry::digest(3)),
    );
    let preparation = run_all(&f, None).await;
    assert_eq!(
        f.registry.tag_calls.load(Ordering::SeqCst),
        1,
        "une recherche pour le dépôt partagé"
    );
    assert_eq!(
        preparation.scans.len(),
        2,
        "deux images distinctes (courante, suggérée) mutualisées entre les deux entrées"
    );
    assert!(preparation.scans.iter().all(|s| s.entries.len() == 2));
    let view = f.service.view().await.unwrap();
    assert_eq!(view.images.len(), 2);
    // Relance ciblée : seule l'entrée demandée est retraitée.
    f.registry.tag_calls.store(0, Ordering::SeqCst);
    let again = f.service.prepare(Some("a/one")).await.unwrap();
    assert_eq!(again.entries, 1);
    assert!(again
        .scans
        .iter()
        .all(|s| s.entries == vec!["a/one".to_string()]));
    assert!(f.service.prepare(Some("zzz/none")).await.is_err());
}

#[tokio::test]
async fn un_echec_de_reactualisation_conserve_l_ancien_resultat_signale_perime() {
    let f = fixture(vec![decl("a", "pg", "postgres:16.2")]);
    f.registry
        .set_tags("docker.io/library/postgres", &[("16.2", 90), ("16.4", 30)]);
    run_all(&f, None).await;
    f.clock.advance(Duration::hours(2));
    f.registry.tags.lock().unwrap().insert(
        "docker.io/library/postgres".into(),
        Err("registre HS".into()),
    );
    f.service.prepare(None).await.unwrap();
    let view = f.service.view().await.unwrap();
    let e = entry(&view, "a/pg");
    assert_eq!(e.versions.state, TreatmentState::Stale);
    assert!(
        e.versions.result.is_some(),
        "l'ancien résultat reste affiché"
    );
    assert_eq!(e.versions.computed_at, Some(t0()));
    assert_eq!(e.versions.error.as_ref().unwrap().message, "registre HS");
    assert!(e.warnings.iter().any(|w| w.code == "registry_error"));
}

#[tokio::test]
async fn un_resultat_plus_ancien_que_la_frequence_est_perime() {
    let f = fixture(vec![decl("a", "pg", "postgres:16.2")]);
    f.registry
        .set_tags("docker.io/library/postgres", &[("16.2", 90)]);
    run_all(&f, None).await;
    f.clock.advance(Duration::hours(25));
    let view = f.service.view().await.unwrap();
    assert_eq!(entry(&view, "a/pg").versions.state, TreatmentState::Stale);
}

#[tokio::test]
async fn apres_vidage_du_cache_les_resultats_sont_absents_puis_reconstruits() {
    let f = fixture(vec![decl("a", "pg", "postgres:16.2")]);
    f.registry
        .set_tags("docker.io/library/postgres", &[("16.2", 90), ("16.4", 30)]);
    run_all(&f, None).await;
    f.cache.flush();
    let view = f.service.view().await.unwrap();
    let e = entry(&view, "a/pg");
    assert_eq!(e.versions.state, TreatmentState::Pending);
    assert!(e.versions.result.is_none());
    run_all(&f, None).await;
    assert_eq!(
        entry(&f.service.view().await.unwrap(), "a/pg")
            .versions
            .state,
        TreatmentState::Available
    );
}

#[tokio::test]
async fn un_cache_indisponible_n_est_jamais_presente_comme_un_resultat_valide() {
    let f = fixture(vec![decl("a", "pg", "postgres:16.2")]);
    f.registry
        .set_tags("docker.io/library/postgres", &[("16.2", 90)]);
    run_all(&f, None).await;
    f.cache.fail_with(Some("connexion refusée"));
    let view = f.service.view().await.unwrap();
    assert!(!view.cache.available);
    assert_eq!(view.cache.error.as_deref(), Some("connexion refusée"));
    let e = entry(&view, "a/pg");
    assert!(e.versions.result.is_none());
    assert_ne!(e.status, ImageUpdateStatus::UpToDate);
}

#[tokio::test]
async fn une_entree_sans_traitement_possible_ne_laisse_pas_l_inventaire_en_cours() {
    let f = fixture(vec![
        decl("a", "excluded", "ghcr.io/o/app:1.0.0"),
        decl("a", "variable", "docker.io/o/app:${TAG}"),
    ]);
    let view = f.service.view().await.unwrap();
    assert!(
        !view.busy,
        "rien à attendre : ni recherche ni analyse possibles"
    );
}

#[tokio::test]
async fn les_registres_autres_que_docker_hub_sont_exclus() {
    let f = fixture(vec![
        decl("a", "hub", "docker.io/o/app:1.0.0"),
        decl("a", "ghcr", "ghcr.io/o/app:1.0.0"),
    ]);
    f.registry
        .set_tags("docker.io/o/app", &[("1.0.0", 20), ("1.1.0", 20)]);
    run_all(&f, None).await;
    let view = f.service.view().await.unwrap();
    let excluded = entry(&view, "a/ghcr");
    assert_eq!(excluded.status, ImageUpdateStatus::RegistryExcluded);
    assert!(excluded.warnings.iter().any(|w| w.code == "registre_exclu"));
    assert!(excluded.versions.result.is_none());
    assert_eq!(
        entry(&view, "a/hub").status,
        ImageUpdateStatus::UpdateAvailable
    );
}

#[tokio::test]
async fn latest_est_a_jour_par_convention_avec_avertissement_et_suggestion_numerique() {
    let f = fixture(vec![
        decl("a", "plain", "docker.io/o/app:latest"),
        decl("a", "alp", "docker.io/o/app:alpine-latest"),
        decl("a", "arch", "docker.io/o/app:latest-amd64"),
    ]);
    f.registry.set_tags(
        "docker.io/o/app",
        &[
            ("1.4.0", 20),
            ("alpine-1.5.2", 20),
            ("1.6.0-amd64", 20),
            ("1.9.9", 0),
        ],
    );
    run_all(&f, None).await;
    let view = f.service.view().await.unwrap();
    for (id, expected) in [
        ("a/plain", "1.4.0"),
        ("a/alp", "alpine-1.5.2"),
        ("a/arch", "1.6.0-amd64"),
    ] {
        let e = entry(&view, id);
        assert_eq!(e.kind, ReferenceKind::Latest, "{id}");
        assert_eq!(e.status, ImageUpdateStatus::LatestByConvention, "{id}");
        assert!(e.warnings.iter().any(|w| w.code == "latest"));
        let selection = &e.versions.result.as_ref().unwrap().selection;
        assert_eq!(selection.suggested.as_ref().unwrap().tag, expected, "{id}");
    }
    // 1.9.9 publié aujourd'hui est trop récent : jamais suggéré pour `latest` seul.
    let plain = entry(&view, "a/plain");
    let best = plain
        .versions
        .result
        .as_ref()
        .unwrap()
        .selection
        .best_overall
        .as_ref()
        .unwrap();
    assert_eq!(best.tag, "1.9.9");
    assert!(plain.warnings.iter().any(|w| w.code == "too_recent"));
}

#[tokio::test]
async fn max_update_none_ne_cherche_pas_de_version_mais_le_scan_reste_actif() {
    let mut d = decl("a", "pg", "postgres:16.2");
    d.update_policy = DockerImageUpdatePolicy::None;
    let f = fixture(vec![d]);
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/postgres:16.2".into(),
        Ok(Registry::digest(1)),
    );
    run_all(&f, None).await;
    assert_eq!(f.registry.tag_calls.load(Ordering::SeqCst), 0);
    let view = f.service.view().await.unwrap();
    let e = entry(&view, "a/pg");
    assert_eq!(e.status, ImageUpdateStatus::PolicyDisabled);
    assert_eq!(e.scan_current.report.state, TreatmentState::Available);
}

#[tokio::test]
async fn scan_false_desactive_uniquement_le_scan_de_cette_image() {
    let mut off = decl("a", "off", "postgres:16.2");
    off.scan = false;
    let on = decl("a", "on", "redis:7.2.4");
    let f = fixture(vec![off, on]);
    f.registry
        .set_tags("docker.io/library/postgres", &[("16.2", 90)]);
    f.registry
        .set_tags("docker.io/library/redis", &[("7.2.4", 90)]);
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/redis:7.2.4".into(),
        Ok(Registry::digest(7)),
    );
    let preparation = run_all(&f, None).await;
    assert_eq!(preparation.scans.len(), 1);
    let view = f.service.view().await.unwrap();
    let off = entry(&view, "a/off");
    assert!(!off.scan_current.enabled);
    assert!(off
        .scan_current
        .unavailable_reason
        .as_deref()
        .unwrap()
        .contains("scan: false"));
    assert!(entry(&view, "a/on").scan_current.enabled);
}

#[tokio::test]
async fn le_sbom_est_analyse_en_priorite_puis_l_image_en_repli_avec_le_motif() {
    let f = fixture(vec![decl("a", "r", "redis:7.2.4")]);
    f.registry
        .set_tags("docker.io/library/redis", &[("7.2.4", 90)]);
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/redis:7.2.4".into(),
        Ok(Registry::digest(7)),
    );
    // 1. SBOM exploitable : l'image n'est pas analysée.
    *f.scanner.sbom.lock().unwrap() = Ok(SbomOutcome::Scanned {
        report: Scanner::report(
            &ScanTarget {
                repository: "x".into(),
                digest: "d".into(),
                platform: "p".into(),
            },
            ScanMethod::Sbom,
        ),
    });
    run_all(&f, None).await;
    assert_eq!(*f.scanner.calls.lock().unwrap(), vec!["sbom"]);
    let report = entry(&f.service.view().await.unwrap(), "a/r")
        .scan_current
        .report
        .result
        .clone()
        .unwrap();
    assert_eq!(report.method, ScanMethod::Sbom);
    // 2. SBOM absent : repli sur l'image, motif conservé.
    f.scanner.calls.lock().unwrap().clear();
    *f.scanner.sbom.lock().unwrap() = Ok(SbomOutcome::Unusable {
        reason: "aucun SBOM".into(),
    });
    run_all(&f, None).await;
    assert_eq!(*f.scanner.calls.lock().unwrap(), vec!["sbom", "image"]);
    let report = entry(&f.service.view().await.unwrap(), "a/r")
        .scan_current
        .report
        .result
        .clone()
        .unwrap();
    assert_eq!(report.method, ScanMethod::Image);
    assert!(report.fallback_reason.unwrap().contains("aucun SBOM"));
    // 3. Échec du SBOM : repli aussi.
    f.scanner.calls.lock().unwrap().clear();
    *f.scanner.sbom.lock().unwrap() = Err("trivy a planté".into());
    run_all(&f, None).await;
    assert_eq!(*f.scanner.calls.lock().unwrap(), vec!["sbom", "image"]);
}

#[tokio::test]
async fn si_le_sbom_et_l_image_echouent_aucun_resultat_vide_n_est_presente() {
    let f = fixture(vec![decl("a", "r", "redis:7.2.4")]);
    f.registry
        .set_tags("docker.io/library/redis", &[("7.2.4", 90)]);
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/redis:7.2.4".into(),
        Ok(Registry::digest(7)),
    );
    *f.scanner.sbom.lock().unwrap() = Err("sbom KO".into());
    *f.scanner.image.lock().unwrap() = Err("image KO".into());
    run_all(&f, None).await;
    let view = f.service.view().await.unwrap();
    let slot = &entry(&view, "a/r").scan_current;
    assert_eq!(slot.report.state, TreatmentState::Error);
    assert!(slot.report.result.is_none());
    let message = slot.report.error.as_ref().unwrap().message.clone();
    assert!(
        message.contains("sbom KO") && message.contains("image KO"),
        "{message}"
    );
}

#[tokio::test]
async fn un_resultat_pour_une_autre_image_est_rejete() {
    struct Liar;
    #[async_trait]
    impl ImageScanner for Liar {
        async fn scan_sbom(&self, target: &ScanTarget) -> Result<SbomOutcome, String> {
            let mut other = target.clone();
            other.digest = format!("sha256:{}", "f".repeat(64));
            Ok(SbomOutcome::Scanned {
                report: Scanner::report(&other, ScanMethod::Sbom),
            })
        }
        async fn scan_image(&self, target: &ScanTarget) -> Result<ScanReport, String> {
            Ok(Scanner::report(target, ScanMethod::Image))
        }
    }
    let f = fixture(vec![]);
    let service = ImagesService::new(
        f.repo.clone(),
        f.registry.clone(),
        f.cache.clone(),
        f.clock.clone(),
        ImagesConfig::default(),
    )
    .with_scanner(Arc::new(Liar));
    let target = ScanTarget {
        repository: "docker.io/library/redis".into(),
        digest: Registry::digest(1).digest,
        platform: "linux/amd64".into(),
    };
    assert!(service
        .scan_target(&target)
        .await
        .unwrap_err()
        .contains("autre image"));
    assert!(service
        .scan_target(&ScanTarget {
            digest: "latest".into(),
            ..target
        })
        .await
        .is_err());
}

#[tokio::test]
async fn variable_geree_par_le_deployer_sinon_valeur_coolify_sinon_ignoree() {
    let f = fixture(vec![decl(
        "project/app",
        "web",
        "docker.io/o/app:${TAG_VERSION_APP}",
    )]);
    f.registry
        .set_tags("docker.io/o/app", &[("1.2.3", 40), ("1.3.0", 20)]);
    // 1. une application du deployer, sans ambiguïté
    *f.vars.managed.lock().unwrap() = vec!["app".into()];
    *f.vars.managed_value.lock().unwrap() = Some(VariableLookup::Value("1.2.3".into()));
    run_all(&f, None).await;
    let view = f.service.view().await.unwrap();
    let e = entry(&view, "project/app/web");
    assert_eq!(e.effective_tag.as_deref(), Some("1.2.3"));
    assert_eq!(e.status, ImageUpdateStatus::UpdateAvailable);
    assert!(matches!(
        e.resolution.as_ref().unwrap().source,
        Some(deployer_domain::docker_images::view::ResolutionSource::Deployer { .. })
    ));
    // 2. ambiguïté : aucune application choisie, valeur Coolify essayée
    *f.vars.managed.lock().unwrap() = vec!["app".into(), "app-bis".into()];
    *f.vars.resource.lock().unwrap() = Some(VariableLookup::Value("1.3.0".into()));
    run_all(&f, None).await;
    let e = entry(&f.service.view().await.unwrap(), "project/app/web").clone();
    assert_eq!(e.effective_tag.as_deref(), Some("1.3.0"));
    assert!(matches!(
        e.resolution.as_ref().unwrap().source,
        Some(deployer_domain::docker_images::view::ResolutionSource::Coolify { .. })
    ));
    assert!(e.resolution.unwrap().detail.unwrap().contains("Ambiguïté"));
    // 3. valeur masquée : jamais considérée comme résolue
    *f.vars.resource.lock().unwrap() = Some(VariableLookup::Masked);
    run_all(&f, None).await;
    let e = entry(&f.service.view().await.unwrap(), "project/app/web").clone();
    assert_eq!(e.status, ImageUpdateStatus::VariableUnresolved);
    assert_eq!(e.effective_tag, None);
    assert!(e
        .warnings
        .iter()
        .any(|w| w.code == "variable_unresolved" || w.code == "variable"));
    assert!(e.scan_current.unavailable_reason.is_some());
}

#[tokio::test]
async fn une_reference_par_digest_n_est_pas_comparee_mais_reste_analysable() {
    let digest = format!("sha256:{}", "a".repeat(64));
    let f = fixture(vec![decl("a", "pinned", &format!("redis@{digest}"))]);
    f.registry.digests.lock().unwrap().insert(
        format!("docker.io/library/redis:@{digest}"),
        Ok(Registry::digest(9)),
    );
    run_all(&f, None).await;
    let view = f.service.view().await.unwrap();
    let e = entry(&view, "a/pinned");
    assert_eq!(e.kind, ReferenceKind::Digest);
    assert_eq!(e.status, ImageUpdateStatus::NotComparable);
    assert_eq!(e.scan_current.report.state, TreatmentState::Available);
}

#[tokio::test]
async fn le_rapport_indique_digest_plateforme_et_methode() {
    let f = fixture(vec![decl("a", "r", "redis:7.2.4")]);
    f.registry
        .set_tags("docker.io/library/redis", &[("7.2.4", 90)]);
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/redis:7.2.4".into(),
        Ok(Registry::digest(7)),
    );
    run_all(&f, None).await;
    let view = f.service.view().await.unwrap();
    let report = entry(&view, "a/r")
        .scan_current
        .report
        .result
        .clone()
        .unwrap();
    assert_eq!(report.target.digest, Registry::digest(7).digest);
    assert_eq!(report.target.platform, "linux/amd64");
    assert_eq!(report.counts[&VulnSeverity::High], 1);
    assert_eq!(report.scanned_at, t0());
}

/// Service sans données, pour les tests des pipelines.
pub(crate) fn bare_service() -> ImagesService {
    let f = fixture(vec![]);
    f.service
}

#[tokio::test]
async fn l_actualisation_periodique_est_due_sans_resultat_puis_a_l_echeance_seulement() {
    let f = fixture(vec![decl("a", "pg", "postgres:16.2")]);
    f.registry
        .set_tags("docker.io/library/postgres", &[("16.2", 90), ("16.4", 30)]);
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/postgres:16.2".into(),
        Ok(Registry::digest(1)),
    );
    f.registry.digests.lock().unwrap().insert(
        "docker.io/library/postgres:16.4".into(),
        Ok(Registry::digest(2)),
    );
    assert!(
        f.service.refresh_due().await.unwrap(),
        "aucun résultat : due"
    );
    run_all(&f, None).await;
    assert!(
        !f.service.refresh_due().await.unwrap(),
        "résultats frais : pas due"
    );
    f.clock.advance(Duration::hours(25));
    assert!(
        f.service.refresh_due().await.unwrap(),
        "résultats plus anciens que la fréquence : due"
    );
    // Un échec récent n'est pas réessayé en boucle.
    f.registry
        .tags
        .lock()
        .unwrap()
        .insert("docker.io/library/postgres".into(), Err("HS".into()));
    f.service.prepare(None).await.unwrap();
    for scan in f.service.prepare(None).await.unwrap().scans {
        let _ = f.service.scan_target(&scan.target).await;
    }
    assert!(
        !f.service.refresh_due().await.unwrap(),
        "tentative récente, même en échec"
    );
    f.cache.fail_with(Some("redis HS"));
    assert!(
        !f.service.refresh_due().await.unwrap(),
        "cache indisponible : rien à actualiser"
    );
}

// --- Assistant de pull request ------------------------------------------------------------------------------------

mod wizard {
    use super::*;
    use crate::confirmations::{
        Proposal, ProposedPullRequest, PublishError, PublisherStatus, PullRequestPublisher,
    };
    use crate::images::wizard::{WizardRequest, WizardSelection};

    struct Files(Mutex<HashMap<String, String>>);
    #[async_trait]
    impl ImageFiles for Files {
        async fn read(&self, path: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(path).cloned())
        }
    }

    #[derive(Default)]
    struct Publisher {
        proposals: Mutex<Vec<Proposal>>,
    }
    #[async_trait]
    impl PullRequestPublisher for Publisher {
        fn status(&self) -> PublisherStatus {
            PublisherStatus {
                disponible: true,
                raison: None,
                depot: "o/r".into(),
                base: "main".into(),
            }
        }
        async fn propose(&self, proposal: &Proposal) -> Result<ProposedPullRequest, PublishError> {
            self.proposals.lock().unwrap().push(proposal.clone());
            Ok(ProposedPullRequest {
                url: "https://example.test/pr/1".into(),
                number: 1,
                branch: proposal.branch.clone(),
            })
        }
    }

    const COMPOSE: &str = "# stack\nservices:\n  pg:\n    image: postgres:16  # base\n    restart: always\n  app:\n    image: docker.io/o/app:1.2.3\n";

    async fn setup() -> (Fixture, Arc<Publisher>, Arc<Files>) {
        let mut f = fixture(vec![
            decl("a", "pg", "postgres:16"),
            decl("a", "app", "docker.io/o/app:1.2.3"),
            decl("a", "var", "docker.io/o/x:${V}"),
        ]);
        let files = Arc::new(Files(Mutex::new(HashMap::from([(
            "src/a/compose.yaml".to_string(),
            COMPOSE.to_string(),
        )]))));
        let publisher = Arc::new(Publisher::default());
        f.service = ImagesService::new(
            f.repo.clone(),
            f.registry.clone(),
            f.cache.clone(),
            f.clock.clone(),
            ImagesConfig::default(),
        )
        .with_files(files.clone())
        .with_publisher(publisher.clone());
        f.registry.set_tags(
            "docker.io/library/postgres",
            &[
                ("16", 400),
                ("16.2", 90),
                ("16.4", 30),
                ("16.5", 0),
                ("17", 10),
            ],
        );
        f.registry.set_tags("docker.io/o/app", &[("1.2.3", 90)]);
        f.service.prepare(None).await.unwrap();
        (f, publisher, files)
    }

    fn request(id: &str, tag: &str, confirm: bool) -> WizardRequest {
        WizardRequest {
            selections: vec![WizardSelection {
                id: id.into(),
                tag: tag.into(),
                confirm,
            }],
        }
    }

    #[tokio::test]
    async fn seules_les_entrees_imprecises_sont_modifiables() {
        let (f, _, _) = setup().await;
        let entries = f.service.wizard_entries().await.unwrap();
        let by = |id: &str| entries.iter().find(|e| e.id == id).unwrap();
        assert!(by("a/pg").editable);
        assert!(by("a/pg").candidates.iter().any(|c| c.tag == "16.4"));
        assert!(!by("a/app").editable, "trois composants : exclu");
        assert!(!by("a/var").editable, "variable : jamais remplacée");
    }

    #[tokio::test]
    async fn publie_une_seule_pr_qui_ne_modifie_que_la_ligne_choisie() {
        let (f, publisher, _) = setup().await;
        let preview = f
            .service
            .preview(&request("a/pg", "16.4", false))
            .await
            .unwrap();
        assert!(preview.publishable, "{preview:?}");
        assert!(preview.files[0]
            .diff
            .contains("-    image: postgres:16  # base"));
        assert!(preview.files[0]
            .diff
            .contains("+    image: postgres:16.4  # base"));
        let pr = f
            .service
            .publish(&request("a/pg", "16.4", false))
            .await
            .unwrap();
        assert_eq!(pr.number, 1);
        let proposals = publisher.proposals.lock().unwrap();
        assert_eq!(proposals.len(), 1);
        assert!(proposals[0].branch.starts_with("images-docker/"));
        assert_eq!(proposals[0].changes.len(), 1);
        assert_eq!(
            proposals[0].changes[0].after,
            COMPOSE.replace("postgres:16  #", "postgres:16.4  #")
        );
    }

    #[tokio::test]
    async fn une_version_trop_recente_exige_une_confirmation_explicite() {
        let (f, publisher, _) = setup().await;
        let preview = f
            .service
            .preview(&request("a/pg", "16.5", false))
            .await
            .unwrap();
        assert!(!preview.publishable);
        assert!(preview.selections[0].needs_confirmation.is_some());
        assert!(f
            .service
            .publish(&request("a/pg", "16.5", false))
            .await
            .is_err());
        assert!(publisher.proposals.lock().unwrap().is_empty());
        f.service
            .publish(&request("a/pg", "16.5", true))
            .await
            .unwrap();
        assert_eq!(publisher.proposals.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn refuse_version_inconnue_variable_et_fichier_modifie() {
        let (f, publisher, files) = setup().await;
        let unknown = f
            .service
            .preview(&request("a/pg", "16.99", false))
            .await
            .unwrap();
        assert!(!unknown.publishable);
        let variable = f
            .service
            .preview(&request("a/var", "2", false))
            .await
            .unwrap();
        assert!(!variable.publishable);
        files.0.lock().unwrap().insert(
            "src/a/compose.yaml".into(),
            COMPOSE.replace("postgres:16", "postgres:15"),
        );
        let changed = f
            .service
            .preview(&request("a/pg", "16.4", false))
            .await
            .unwrap();
        assert!(!changed.publishable);
        assert!(changed.selections[0].blocking[0].contains("changé"));
        assert!(f
            .service
            .publish(&request("a/pg", "16.4", false))
            .await
            .is_err());
        assert!(publisher.proposals.lock().unwrap().is_empty());
    }
}
