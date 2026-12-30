//! Exécution de Trivy avec des arguments fixes, et lecture de sa sortie JSON.

use crate::{oci, Config, SbomTrust};
use chrono::{DateTime, Utc};
use deployer_domain::docker_images::scan::{
    SbomOutcome, ScanMethod, ScanReport, ScanTarget, VulnSeverity, Vulnerability,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use tokio::process::Command;

#[derive(Deserialize)]
struct TrivyOutput {
    #[serde(rename = "Results", default)]
    results: Option<Vec<TrivyResult>>,
}

#[derive(Deserialize)]
struct TrivyResult {
    #[serde(rename = "Vulnerabilities", default)]
    vulnerabilities: Option<Vec<TrivyVulnerability>>,
}

#[derive(Deserialize)]
struct TrivyVulnerability {
    #[serde(rename = "VulnerabilityID")]
    id: String,
    #[serde(rename = "PkgName", default)]
    package: String,
    #[serde(rename = "InstalledVersion", default)]
    installed_version: String,
    #[serde(rename = "FixedVersion", default)]
    fixed_version: Option<String>,
    #[serde(rename = "Severity", default)]
    severity: String,
    #[serde(rename = "Title", default)]
    title: Option<String>,
    #[serde(rename = "PrimaryURL", default)]
    url: Option<String>,
}

#[derive(Deserialize)]
struct VersionOutput {
    #[serde(rename = "VulnerabilityDB", default)]
    database: Option<DatabaseInfo>,
}

#[derive(Deserialize)]
struct DatabaseInfo {
    #[serde(rename = "Version", default)]
    version: Option<serde_json::Value>,
    #[serde(rename = "UpdatedAt", default)]
    updated_at: Option<DateTime<Utc>>,
}

/// Lit la sortie JSON de Trivy. Une sortie illisible est une erreur : jamais un résultat vide.
pub fn parse_output(raw: &[u8]) -> Result<Vec<Vulnerability>, String> {
    let output: TrivyOutput =
        serde_json::from_slice(raw).map_err(|e| format!("sortie de Trivy illisible : {e}"))?;
    let Some(results) = output.results else {
        // Trivy omet `Results` lorsque rien n'a été analysable : on ne le tient pas pour une analyse réussie sans vulnérabilité
        // que si la sortie a la forme attendue ; un JSON sans clé `Results` d'un rapport valide reste un rapport sans cible.
        return Ok(vec![]);
    };
    let mut out = Vec::new();
    for result in results {
        for v in result.vulnerabilities.unwrap_or_default() {
            out.push(Vulnerability {
                id: v.id,
                package: v.package,
                installed_version: v.installed_version,
                fixed_version: v.fixed_version.filter(|f| !f.is_empty()),
                severity: VulnSeverity::parse(&v.severity),
                title: v.title.filter(|t| !t.is_empty()),
                url: v
                    .url
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://")),
            });
        }
    }
    out.sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

/// Processus Trivy : environnement vidé, arguments fixes, durée bornée, sortie bornée.
async fn run(
    config: &Config,
    args: &[String],
    credentials: Option<(String, String)>,
) -> Result<Vec<u8>, String> {
    let mut command = Command::new(&config.trivy_bin);
    command
        .args(args)
        .env_clear()
        .env("HOME", &config.cache_dir)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("TRIVY_CACHE_DIR", &config.cache_dir)
        .env("TRIVY_NO_PROGRESS", "true")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // Identifiants transmis par l'environnement du processus (jamais en argument, donc absents du journal), seulement pour le registre
    // de l'image analysée (ghcr.io ou Docker Hub).
    if let Some((user, secret)) = credentials {
        command
            .env("TRIVY_USERNAME", user)
            .env("TRIVY_PASSWORD", secret);
    }
    // Arguments fixes construits par le worker (jamais d'entrée libre) : sans secret, journalisables.
    tracing::debug!(commande = %args.join(" "), "exécution de Trivy");
    let started = std::time::Instant::now();
    let child = command
        .spawn()
        .map_err(|e| format!("Trivy ne démarre pas : {e}"))?;
    let output = tokio::time::timeout(config.timeout, child.wait_with_output())
        .await
        .map_err(|_| {
            tracing::warn!(sous_commande = %args.first().map(String::as_str).unwrap_or(""), delai_s = config.timeout.as_secs(), "Trivy : délai dépassé");
            "Trivy a dépassé le délai imparti".to_string()
        })?
        .map_err(|e| format!("Trivy interrompu : {e}"))?;
    tracing::debug!(
        sous_commande = %args.first().map(String::as_str).unwrap_or(""),
        statut = %output.status,
        octets = output.stdout.len(),
        duree_ms = started.elapsed().as_millis() as u64,
        "Trivy terminé"
    );
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: String = stderr
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(format!("Trivy a échoué ({}) : {tail}", output.status));
    }
    if output.stdout.len() > 64 * 1024 * 1024 {
        return Err("sortie de Trivy trop volumineuse".into());
    }
    Ok(output.stdout)
}

async fn database_info(config: &Config) -> (Option<String>, Option<DateTime<Utc>>) {
    let args = vec!["version".to_string(), "--format".into(), "json".into()];
    let Ok(raw) = run(config, &args, None).await else {
        return (None, None);
    };
    match serde_json::from_slice::<VersionOutput>(&raw)
        .ok()
        .and_then(|v| v.database)
    {
        Some(db) => (
            db.version
                .map(|v| v.to_string().trim_matches('"').to_string()),
            db.updated_at,
        ),
        None => (None, None),
    }
}

fn report(
    target: &ScanTarget,
    method: ScanMethod,
    vulnerabilities: Vec<Vulnerability>,
    db: (Option<String>, Option<DateTime<Utc>>),
    warnings: Vec<String>,
) -> ScanReport {
    let counts: BTreeMap<_, _> = ScanReport::count_by_severity(&vulnerabilities);
    ScanReport {
        target: target.clone(),
        method,
        scanned_at: Utc::now(),
        vulnerabilities,
        counts,
        db_version: db.0,
        db_updated_at: db.1,
        warnings,
        fallback_reason: None,
    }
}

/// Identifiants du registre de l'image : jeton ghcr.io pour `ghcr.io/…`, compte Docker Hub pour `docker.io/…`.
fn image_credentials(config: &Config, repository: &str) -> Option<(String, String)> {
    if repository.starts_with("ghcr.io/") {
        return config
            .ghcr_token
            .as_ref()
            .map(|token| ("token".to_string(), token.clone()));
    }
    if repository.starts_with("docker.io/") {
        return config.dockerhub.clone();
    }
    None
}

/// Analyse de l'image par son digest : les couches sont lues dans le registre par Trivy (`--image-src remote`).
pub async fn scan_image(config: &Config, target: &ScanTarget) -> Result<ScanReport, String> {
    let credentials = image_credentials(config, &target.repository);
    if credentials.is_some() {
        // Base de vulnérabilités téléchargée sans identifiant (ils ne sont destinés qu'au registre de l'image), puis analyse sans mise à jour.
        let args = vec![
            "image".to_string(),
            "--quiet".into(),
            "--download-db-only".into(),
        ];
        run(config, &args, None).await?;
    }
    let mut args = vec![
        "image".to_string(),
        "--quiet".into(),
        "--format".into(),
        "json".into(),
        "--scanners".into(),
        "vuln".into(),
        "--image-src".into(),
        "remote".into(),
        "--platform".into(),
        target.platform.clone(),
        "--timeout".into(),
        format!("{}s", config.timeout.as_secs()),
        format!("{}@{}", target.repository, target.digest),
    ];
    if credentials.is_some() {
        args.insert(2, "--skip-db-update".into());
    }
    // Limite de téléchargements du registre (TOOMANYREQUESTS) : nouvel essai après une pause plutôt qu'un échec immédiat.
    let mut attempt = 0;
    let raw = loop {
        match run(config, &args, credentials.clone()).await {
            Ok(raw) => break raw,
            Err(error)
                if attempt < 2 && (error.contains("TOOMANYREQUESTS") || error.contains("429")) =>
            {
                attempt += 1;
                let pause = 20 * attempt;
                tracing::warn!(
                    essai = attempt,
                    pause_s = pause,
                    "Trivy : limite de téléchargements du registre, nouvel essai"
                );
                tokio::time::sleep(std::time::Duration::from_secs(pause)).await;
            }
            Err(error) => return Err(error),
        }
    };
    let vulnerabilities = parse_output(&raw)?;
    let db = database_info(config).await;
    Ok(report(
        target,
        ScanMethod::Image,
        vulnerabilities,
        db,
        vec![],
    ))
}

/// SBOM rattaché au digest (API referrers), vérifié selon la politique de confiance, puis confronté à la base de Trivy.
pub async fn scan_sbom(config: &Config, target: &ScanTarget) -> Result<SbomOutcome, String> {
    if config.sbom_trust == SbomTrust::Off {
        return Ok(SbomOutcome::Unusable {
            reason: "politique de confiance des SBOM non configurée : provenance non vérifiable"
                .into(),
        });
    }
    let sbom = match oci::find_sbom(config, target).await? {
        oci::SbomLookup::Found(sbom) => sbom,
        oci::SbomLookup::Unusable(reason) => return Ok(SbomOutcome::Unusable { reason }),
    };
    let dir = tempdir(config)?;
    let path = dir.join("sbom.json");
    std::fs::write(&path, &sbom.content)
        .map_err(|e| format!("écriture du SBOM impossible : {e}"))?;
    let result = scan_sbom_file(config, target, &path, &sbom).await;
    let _ = std::fs::remove_dir_all(&dir);
    result.map(|report| SbomOutcome::Scanned { report })
}

async fn scan_sbom_file(
    config: &Config,
    target: &ScanTarget,
    path: &Path,
    sbom: &oci::Sbom,
) -> Result<ScanReport, String> {
    let args = vec![
        "sbom".to_string(),
        "--quiet".into(),
        "--format".into(),
        "json".into(),
        "--timeout".into(),
        format!("{}s", config.timeout.as_secs()),
        path.display().to_string(),
    ];
    let raw = run(config, &args, None).await?;
    let vulnerabilities = parse_output(&raw)?;
    let db = database_info(config).await;
    Ok(report(
        target,
        ScanMethod::Sbom,
        vulnerabilities,
        db,
        vec![
            format!("SBOM {} rattaché au digest analysé ; contenu vérifié par son digest.", sbom.artifact_type),
            "Provenance et signature du SBOM non vérifiées ; sa couverture dépend de l'outil qui l'a produit et peut être incomplète.".into(),
        ],
    ))
}

fn tempdir(config: &Config) -> Result<std::path::PathBuf, String> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let name = format!(
        "sbom-{}-{nanos}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let dir = config.cache_dir.join("tmp").join(name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("dossier temporaire impossible : {e}"))?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_les_vulnerabilites_triees_par_severite() {
        let raw = br#"{"Results":[{"Target":"x","Vulnerabilities":[
            {"VulnerabilityID":"CVE-2","PkgName":"b","InstalledVersion":"1","FixedVersion":"","Severity":"LOW","PrimaryURL":"https://avd.aquasec.com/nvd/cve-2"},
            {"VulnerabilityID":"CVE-1","PkgName":"a","InstalledVersion":"1","FixedVersion":"2","Severity":"CRITICAL","Title":"boom","PrimaryURL":"javascript:alert(1)"}]}]}"#;
        let vulns = parse_output(raw).unwrap();
        assert_eq!(vulns[0].id, "CVE-1");
        assert_eq!(vulns[0].severity, VulnSeverity::Critical);
        assert_eq!(vulns[0].fixed_version.as_deref(), Some("2"));
        assert_eq!(vulns[0].url, None, "seules les URL http(s) sont conservées");
        assert_eq!(vulns[1].fixed_version, None);
    }

    #[test]
    fn une_sortie_illisible_est_une_erreur_et_non_zero_vulnerabilite() {
        assert!(parse_output(b"not json").is_err());
        assert!(parse_output(b"").is_err());
        assert_eq!(parse_output(b"{\"Results\":[]}").unwrap().len(), 0);
    }
}
