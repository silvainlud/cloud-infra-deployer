use axum::body::Body;
use axum::http::{Request, StatusCode};
use deployer_domain::docker_images::scan::{SbomOutcome, ScanMethod, ScanReport};
use http_body_util::BodyExt;
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tower::ServiceExt;
use trivy_worker::{router, Config, SbomTrust};

const TOKEN: &str = "0123456789abcdef0123456789abcdef-token";

fn digest() -> String {
    format!("sha256:{}", "ab".repeat(32))
}

fn target() -> serde_json::Value {
    json!({"target": {"repository": "docker.io/library/redis", "digest": digest(), "platform": "linux/amd64"}})
}

/// Faux Trivy : consigne ses arguments et son environnement, puis répond selon le sous-commande.
fn fake_trivy(dir: &Path, image_output: &str, exit: i32) -> PathBuf {
    let path = dir.join("trivy");
    let log = dir.join("calls.log");
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> {log}\nenv >> {log}.env\ncase \"$1\" in\n  version) echo '{{\"VulnerabilityDB\":{{\"Version\":2,\"UpdatedAt\":\"2026-03-01T00:00:00Z\"}}}}';;\n  *) cat <<'EOF'\n{image_output}\nEOF\n    exit {exit};;\nesac\n",
        log = log.display(),
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

async fn call(
    app: axum::Router,
    path: &str,
    token: Option<&str>,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let mut request = Request::post(path).header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = app
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(json!(null)),
    )
}

const OUTPUT: &str = r#"{"Results":[{"Vulnerabilities":[{"VulnerabilityID":"CVE-1","PkgName":"openssl","InstalledVersion":"3.0","FixedVersion":"3.1","Severity":"HIGH"}]}]}"#;

#[tokio::test]
async fn refuse_les_appels_non_authentifies_ou_mal_authentifies() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(Config::for_tests(
        TOKEN,
        fake_trivy(dir.path(), OUTPUT, 0),
        dir.path().into(),
    ));
    for token in [None, Some("mauvais"), Some("")] {
        let (status, body) = call(app.clone(), "/v1/image-scan", token, target()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{token:?}");
        assert!(!body.to_string().contains(TOKEN));
    }
    assert!(
        !dir.path().join("calls.log").exists(),
        "Trivy ne doit jamais être lancé sans authentification"
    );
}

#[tokio::test]
async fn refuse_les_parametres_libres_ou_invalides_sans_lancer_trivy() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(Config::for_tests(
        TOKEN,
        fake_trivy(dir.path(), OUTPUT, 0),
        dir.path().into(),
    ));
    for body in [
        json!({"target": {"repository": "docker.io/library/redis", "digest": "latest", "platform": "linux/amd64"}}),
        json!({"target": {"repository": "docker.io/../x", "digest": digest(), "platform": "linux/amd64"}}),
        json!({"target": {"repository": "docker.io/library/redis", "digest": digest(), "platform": "linux/amd64 --scanners secret"}}),
        json!({"target": target()["target"], "args": ["--insecure"]}),
        json!({"commande": "rm -rf /"}),
    ] {
        let (status, _) = call(app.clone(), "/v1/image-scan", Some(TOKEN), body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    assert!(!dir.path().join("calls.log").exists());
}

#[tokio::test]
async fn analyse_l_image_par_digest_sans_socket_docker_ni_environnement_herite() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("SECRET_DU_PROCESSUS", "ne-doit-pas-fuiter");
    let app = router(Config::for_tests(
        TOKEN,
        fake_trivy(dir.path(), OUTPUT, 0),
        dir.path().into(),
    ));
    let (status, body) = call(app, "/v1/image-scan", Some(TOKEN), target()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let report: ScanReport = serde_json::from_value(body).unwrap();
    assert_eq!(report.method, ScanMethod::Image);
    assert_eq!(report.target.digest, digest());
    assert_eq!(report.target.platform, "linux/amd64");
    assert_eq!(report.vulnerabilities.len(), 1);
    assert_eq!(report.counts.values().sum::<usize>(), 1);
    assert_eq!(report.db_version.as_deref(), Some("2"));
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(calls.contains("--image-src remote"), "{calls}");
    assert!(
        calls.contains(&format!("docker.io/library/redis@{}", digest())),
        "{calls}"
    );
    assert!(!calls.contains("docker.sock"));
    let env = std::fs::read_to_string(dir.path().join("calls.log.env")).unwrap();
    assert!(
        !env.contains("SECRET_DU_PROCESSUS") && !env.contains(TOKEN),
        "{env}"
    );
    assert!(!env.contains("DOCKER_HOST"));
}

#[tokio::test]
async fn un_echec_de_trivy_n_est_jamais_un_resultat_vide() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(Config::for_tests(
        TOKEN,
        fake_trivy(dir.path(), "", 1),
        dir.path().into(),
    ));
    let (status, body) = call(app, "/v1/image-scan", Some(TOKEN), target()).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(body["error"].as_str().unwrap().contains("Trivy a échoué"));
    let dir2 = tempfile::tempdir().unwrap();
    let app = router(Config::for_tests(
        TOKEN,
        fake_trivy(dir2.path(), "pas du json", 0),
        dir2.path().into(),
    ));
    let (status, _) = call(app, "/v1/image-scan", Some(TOKEN), target()).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn sans_politique_de_confiance_le_sbom_est_inutilisable_avec_son_motif() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(Config::for_tests(
        TOKEN,
        fake_trivy(dir.path(), OUTPUT, 0),
        dir.path().into(),
    ));
    let (status, body) = call(app, "/v1/sbom-scan", Some(TOKEN), target()).await;
    assert_eq!(status, StatusCode::OK);
    let outcome: SbomOutcome = serde_json::from_value(body).unwrap();
    assert!(
        matches!(outcome, SbomOutcome::Unusable { reason } if reason.contains("politique de confiance"))
    );
    assert!(!dir.path().join("calls.log").exists());
}

/// Faux registre OCI (referrers, manifeste, blob) pour le chemin SBOM.
async fn fake_registry(subject: &str, tamper_blob: bool) -> String {
    use axum::routing::get;
    use sha2::{Digest, Sha256};
    let hex = |b: &[u8]| {
        Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect::<String>()
    };
    let sbom = br#"{"bomFormat":"CycloneDX","components":[]}"#.to_vec();
    let blob_digest = format!("sha256:{}", hex(&sbom));
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "artifactType": "application/vnd.cyclonedx+json",
        "subject": {"digest": subject},
        "layers": [{"digest": blob_digest, "mediaType": "application/vnd.cyclonedx+json", "size": sbom.len()}]
    })).unwrap();
    let manifest_digest = format!("sha256:{}", hex(&manifest));
    let referrers = serde_json::to_vec(&json!({"manifests": [{"artifactType": "application/vnd.cyclonedx+json", "digest": manifest_digest}]})).unwrap();
    let served_blob = if tamper_blob {
        b"{\"bomFormat\":\"falsifie\"}".to_vec()
    } else {
        sbom
    };
    let app = axum::Router::new()
        .route(
            "/v2/library/redis/referrers/{d}",
            get({
                let b = referrers.clone();
                move || {
                    let b = b.clone();
                    async move { b }
                }
            }),
        )
        .route(
            "/v2/library/redis/manifests/{d}",
            get({
                let b = manifest.clone();
                move || {
                    let b = b.clone();
                    async move { b }
                }
            }),
        )
        .route(
            "/v2/library/redis/blobs/{d}",
            get({
                let b = served_blob.clone();
                move || {
                    let b = b.clone();
                    async move { b }
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn sbom_config(dir: &Path, base: String) -> Config {
    let mut config = Config::for_tests(TOKEN, fake_trivy(dir, OUTPUT, 0), dir.into());
    config.sbom_trust = SbomTrust::SubjectDigest;
    config.registry_base_override = Some(base);
    config
}

#[tokio::test]
async fn analyse_le_sbom_rattache_au_digest_et_signale_les_limites() {
    let dir = tempfile::tempdir().unwrap();
    let base = fake_registry(&digest(), false).await;
    let app = router(sbom_config(dir.path(), base));
    let (status, body) = call(app, "/v1/sbom-scan", Some(TOKEN), target()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let SbomOutcome::Scanned { report } = serde_json::from_value(body).unwrap() else {
        panic!("SBOM attendu")
    };
    assert_eq!(report.method, ScanMethod::Sbom);
    assert!(
        report.warnings.iter().any(|w| w.contains("Provenance")),
        "{:?}",
        report.warnings
    );
    let calls = std::fs::read_to_string(dir.path().join("calls.log")).unwrap();
    assert!(calls.contains("sbom --quiet"), "{calls}");
    assert!(
        !calls.contains("image "),
        "aucune couche d'image n'est analysée pour ce SBOM"
    );
}

#[tokio::test]
async fn refuse_un_sbom_d_un_autre_digest_ou_au_contenu_altere() {
    let dir = tempfile::tempdir().unwrap();
    let other = format!("sha256:{}", "cd".repeat(32));
    let base = fake_registry(&other, false).await;
    let (_, body) = call(
        router(sbom_config(dir.path(), base)),
        "/v1/sbom-scan",
        Some(TOKEN),
        target(),
    )
    .await;
    let outcome: SbomOutcome = serde_json::from_value(body).unwrap();
    assert!(
        matches!(outcome, SbomOutcome::Unusable { reason } if reason.contains("ne correspond pas"))
    );
    let dir = tempfile::tempdir().unwrap();
    let base = fake_registry(&digest(), true).await;
    let (_, body) = call(
        router(sbom_config(dir.path(), base)),
        "/v1/sbom-scan",
        Some(TOKEN),
        target(),
    )
    .await;
    let outcome: SbomOutcome = serde_json::from_value(body).unwrap();
    assert!(matches!(outcome, SbomOutcome::Unusable { reason } if reason.contains("intégrité")));
    assert!(
        !dir.path().join("calls.log").exists(),
        "un SBOM non vérifié n'est jamais passé à Trivy"
    );
}

#[test]
fn la_configuration_exige_un_jeton_long_et_des_valeurs_valides() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    assert!(Config::from_env(&env(&[])).is_err());
    assert!(Config::from_env(&env(&[("TRIVY_WORKER_TOKEN", "court")])).is_err());
    let token = "x".repeat(32);
    let ok: &'static [(&str, &str)] = Box::leak(
        vec![(
            "TRIVY_WORKER_TOKEN",
            Box::leak(token.clone().into_boxed_str()) as &str,
        )]
        .into_boxed_slice(),
    );
    assert!(Config::from_env(&env(ok)).is_ok());
    for (k, v) in [
        ("TRIVY_WORKER_MAX_CONCURRENT", "0"),
        ("TRIVY_WORKER_MAX_CONCURRENT", "abc"),
        ("TRIVY_WORKER_TIMEOUT", "10"),
        ("TRIVY_WORKER_SBOM_TRUST", "tout"),
    ] {
        let pairs: &'static [(&str, &str)] = Box::leak(
            vec![
                (
                    "TRIVY_WORKER_TOKEN",
                    Box::leak(token.clone().into_boxed_str()) as &str,
                ),
                (k, v),
            ]
            .into_boxed_slice(),
        );
        assert!(Config::from_env(&env(pairs)).is_err(), "{k}={v}");
    }
}
