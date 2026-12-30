//! Résultats d'analyse de vulnérabilités (Trivy) et contrat entre le deployer et le worker (spec section 6).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VulnSeverity {
    Unknown,
    Low,
    Medium,
    High,
    Critical,
}

impl VulnSeverity {
    pub fn parse(raw: &str) -> Self {
        match raw.to_ascii_uppercase().as_str() {
            "CRITICAL" => Self::Critical,
            "HIGH" => Self::High,
            "MEDIUM" => Self::Medium,
            "LOW" => Self::Low,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vulnerability {
    pub id: String,
    pub package: String,
    pub installed_version: String,
    pub fixed_version: Option<String>,
    pub severity: VulnSeverity,
    pub title: Option<String>,
    pub url: Option<String>,
}

/// Méthode effectivement utilisée pour produire le résultat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanMethod {
    /// SBOM associé au digest, confronté à la base de vulnérabilités.
    Sbom,
    /// Analyse de l'image (couches téléchargées par le worker).
    Image,
}

/// Image à analyser : un digest **de manifeste de plateforme** (jamais un tag mutable) et sa plateforme.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ScanTarget {
    /// Dépôt normalisé (`docker.io/library/postgres`).
    pub repository: String,
    /// `sha256:…` du manifeste de la plateforme analysée.
    pub digest: String,
    /// `linux/amd64`.
    pub platform: String,
}

impl ScanTarget {
    /// Clé de cache et de mutualisation : le contenu est identifié par son digest et sa plateforme.
    pub fn cache_key(&self) -> String {
        format!("{}@{}#{}", self.repository, self.digest, self.platform)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanReport {
    pub target: ScanTarget,
    pub method: ScanMethod,
    pub scanned_at: DateTime<Utc>,
    pub vulnerabilities: Vec<Vulnerability>,
    /// Compte par sévérité (dérivé, conservé pour l'affichage sans recalcul).
    pub counts: BTreeMap<VulnSeverity, usize>,
    pub db_version: Option<String>,
    pub db_updated_at: Option<DateTime<Utc>>,
    /// Limites et avertissements connus (SBOM tiers, provenance non vérifiée…).
    pub warnings: Vec<String>,
    /// Motif du repli sur l'image quand le SBOM n'a pas pu servir.
    pub fallback_reason: Option<String>,
}

impl ScanReport {
    pub fn count_by_severity(vulnerabilities: &[Vulnerability]) -> BTreeMap<VulnSeverity, usize> {
        let mut counts = BTreeMap::new();
        for vulnerability in vulnerabilities {
            *counts.entry(vulnerability.severity).or_insert(0) += 1;
        }
        counts
    }
}

/// Réponse du worker à une demande d'analyse de SBOM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SbomOutcome {
    Scanned {
        report: ScanReport,
    },
    /// Aucun SBOM exploitable (absent, non corrélé, non vérifiable, politique de confiance) : le motif est affiché.
    Unusable {
        reason: String,
    },
}

/// Corps des appels du worker : seuls des paramètres validés, jamais de commande ni d'argument libre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerScanRequest {
    pub target: ScanTarget,
}

/// Valide un digest OCI `sha256:` et une plateforme `os/arch[/variant]`, et un dépôt : bornes strictes du worker.
pub fn validate_target(target: &ScanTarget) -> Result<(), String> {
    let digest_ok = target.digest.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    });
    if !digest_ok {
        return Err("digest invalide (sha256:<64 hexadécimaux> attendu)".into());
    }
    let platform_ok = {
        let parts: Vec<&str> = target.platform.split('/').collect();
        (2..=3).contains(&parts.len())
            && parts.iter().all(|p| {
                !p.is_empty()
                    && p.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
    };
    if !platform_ok {
        return Err("plateforme invalide (os/arch[/variante] attendu)".into());
    }
    let mut segments = target.repository.split('/');
    let registry = segments.next().unwrap_or_default();
    let registry_ok = registry.starts_with(|c: char| c.is_ascii_alphanumeric())
        && registry.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b':')
        });
    let path: Vec<&str> = segments.collect();
    let path_ok = !path.is_empty()
        && path.iter().all(|s| {
            !s.is_empty()
                && *s != "."
                && *s != ".."
                && s.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
                })
        });
    if !registry_ok || !path_ok {
        return Err("dépôt d'image invalide".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(digest: &str, platform: &str, repository: &str) -> ScanTarget {
        ScanTarget {
            repository: repository.into(),
            digest: digest.into(),
            platform: platform.into(),
        }
    }

    #[test]
    fn valide_les_parametres_du_worker_strictement() {
        let good = format!("sha256:{}", "a".repeat(64));
        assert!(
            validate_target(&target(&good, "linux/amd64", "docker.io/library/postgres")).is_ok()
        );
        assert!(validate_target(&target(&good, "linux/arm/v7", "ghcr.io/a/b")).is_ok());
        for (digest, platform, repo) in [
            ("sha256:zz", "linux/amd64", "docker.io/library/postgres"),
            (good.as_str(), "linux", "docker.io/library/postgres"),
            (
                good.as_str(),
                "linux/amd64; rm -rf /",
                "docker.io/library/postgres",
            ),
            (good.as_str(), "linux/amd64", "docker.io/../x"),
            (good.as_str(), "linux/amd64", "docker.io/Library/Postgres"),
            (good.as_str(), "linux/amd64", "docker.io"),
            (good.as_str(), "linux/amd64", "--flag/x"),
        ] {
            assert!(
                validate_target(&target(digest, platform, repo)).is_err(),
                "{digest} {platform} {repo}"
            );
        }
    }

    #[test]
    fn compte_les_vulnerabilites_par_severite() {
        let v = |severity| Vulnerability {
            id: "CVE-1".into(),
            package: "p".into(),
            installed_version: "1".into(),
            fixed_version: None,
            severity,
            title: None,
            url: None,
        };
        let counts = ScanReport::count_by_severity(&[
            v(VulnSeverity::High),
            v(VulnSeverity::High),
            v(VulnSeverity::Low),
        ]);
        assert_eq!(counts[&VulnSeverity::High], 2);
        assert_eq!(counts[&VulnSeverity::Low], 1);
    }
}
