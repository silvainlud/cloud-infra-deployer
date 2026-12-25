//! Lot de fichiers à poser dans le dossier surveillé par Traefik : noms plats, YAML valide, certificats PEM, références cohérentes.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
use x509_parser::pem::Pem;

pub const MAX_FILES: usize = 32;
pub const MAX_FILE_BYTES: usize = 64 * 1024;
pub const MAX_TOTAL_BYTES: usize = 256 * 1024;
/// Chemin du dossier vu par le conteneur du proxy Coolify.
pub const TRAEFIK_PATH: &str = "/traefik/dynamic/";
pub const MANIFEST_NAME: &str = ".gere-par-deployer.json";
pub const TEMP_EXTENSION: &str = ".tmp";

fn re_name() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[a-z0-9][a-z0-9._-]{0,63}\.(ya?ml|crt)$").unwrap())
}

/// Octets en base64 dans le JSON (comme `[]byte` en Go).
pub mod b64_map {
    use super::*;
    use base64::Engine;

    pub fn serialize<S: Serializer>(
        m: &BTreeMap<String, Vec<u8>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_map(
            m.iter()
                .map(|(k, v)| (k, base64::engine::general_purpose::STANDARD.encode(v))),
        )
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<BTreeMap<String, Vec<u8>>, D::Error> {
        let raw: BTreeMap<String, String> = BTreeMap::deserialize(d)?;
        raw.into_iter()
            .map(|(k, v)| {
                base64::engine::general_purpose::STANDARD
                    .decode(v.as_bytes())
                    .map(|b| (k, b))
                    .map_err(serde::de::Error::custom)
            })
            .collect()
    }
}

/// Contenu à poser : nom de fichier → octets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    #[serde(default)]
    pub commit: String,
    #[serde(rename = "fichiers", default, with = "b64_map")]
    pub files: BTreeMap<String, Vec<u8>>,
}

impl Batch {
    pub fn new(commit: &str, files: &[(&str, &str)]) -> Self {
        Self {
            commit: commit.into(),
            files: files
                .iter()
                .map(|(k, v)| (k.to_string(), v.as_bytes().to_vec()))
                .collect(),
        }
    }
}

/// Le nom est-il un nom plat autorisé ?
pub fn valid_name(name: &str) -> bool {
    re_name().is_match(name) && !name.contains("..") && !name.contains('/')
}

/// Contrôle un lot complet. `existing` : noms déjà présents dans le dossier cible (références `caFiles` vers des fichiers déjà posés).
pub fn validate(b: &Batch, existing: &BTreeSet<String>) -> Result<(), String> {
    if b.files.is_empty() {
        return Err("lot vide".into());
    }
    if b.files.len() > MAX_FILES {
        return Err(format!(
            "trop de fichiers ({} > {MAX_FILES})",
            b.files.len()
        ));
    }
    let mut total = 0;
    for (name, content) in &b.files {
        if !valid_name(name) {
            return Err(format!("nom de fichier refusé : {name:?}"));
        }
        if content.is_empty() {
            return Err(format!("{name} : fichier vide"));
        }
        if content.len() > MAX_FILE_BYTES {
            return Err(format!("{name} : trop gros ({} octets)", content.len()));
        }
        total += content.len();
        if content.windows(11).any(|w| w == b"PRIVATE KEY") {
            return Err(format!("{name} : clé privée refusée"));
        }
        if name.ends_with(".crt") {
            validate_certificate(content).map_err(|e| format!("{name} : {e}"))?;
        } else {
            validate_yaml(name, content, &b.files, existing)?;
        }
    }
    if total > MAX_TOTAL_BYTES {
        return Err(format!("lot trop gros ({total} octets)"));
    }
    Ok(())
}

fn validate_certificate(b: &[u8]) -> Result<(), String> {
    let mut n = 0;
    let mut rest = b;
    loop {
        let trimmed = rest
            .iter()
            .position(|c| !c.is_ascii_whitespace())
            .map_or(&rest[rest.len()..], |i| &rest[i..]);
        if trimmed.is_empty() {
            break;
        }
        if !trimmed.starts_with(b"-----BEGIN ") {
            return Err(if n == 0 {
                "aucun certificat PEM".into()
            } else {
                "contenu inattendu après les certificats".into()
            });
        }
        let (pem, used) = read_pem(trimmed)?;
        if pem.label != "CERTIFICATE" {
            return Err(format!("bloc PEM {:?} refusé", pem.label));
        }
        pem.parse_x509()
            .map_err(|e| format!("certificat invalide : {e}"))?;
        n += 1;
        rest = &trimmed[used..];
    }
    if n == 0 {
        return Err("aucun certificat PEM".into());
    }
    Ok(())
}

/// Premier bloc PEM de `b` et nombre d'octets consommés.
fn read_pem(b: &[u8]) -> Result<(Pem, usize), String> {
    let end_marker = b"-----END ";
    let start = b
        .windows(end_marker.len())
        .position(|w| w == end_marker)
        .ok_or("bloc PEM non terminé")?;
    let line_end = b[start..]
        .iter()
        .position(|c| *c == b'\n')
        .map_or(b.len(), |i| start + i + 1);
    let (pem, _) = Pem::read(std::io::Cursor::new(&b[..line_end]))
        .map_err(|e| format!("PEM invalide : {e}"))?;
    Ok((pem, line_end))
}

fn validate_yaml(
    name: &str,
    content: &[u8],
    batch: &BTreeMap<String, Vec<u8>>,
    existing: &BTreeSet<String>,
) -> Result<(), String> {
    let doc: serde_yaml::Value =
        serde_yaml::from_slice(content).map_err(|e| format!("{name} : YAML invalide : {e}"))?;
    if doc.is_null() {
        return Err(format!("{name} : document vide"));
    }
    let mut refs = vec![];
    collect_files(&doc, &mut refs);
    for r in refs {
        let Some(target) = r.strip_prefix(TRAEFIK_PATH) else {
            return Err(format!("{name} : chemin {r:?} hors de {TRAEFIK_PATH}"));
        };
        if !valid_name(target) {
            return Err(format!("{name} : référence {r:?} invalide"));
        }
        if !batch.contains_key(target) && !existing.contains(target) {
            return Err(format!("{name} : fichier référencé absent : {target}"));
        }
    }
    Ok(())
}

/// Valeurs des clés `caFiles`, `certFile` et `keyFile` (listes ou chaînes), à n'importe quelle profondeur.
fn collect_files(v: &serde_yaml::Value, out: &mut Vec<String>) {
    match v {
        serde_yaml::Value::Mapping(m) => {
            for (k, val) in m {
                match k.as_str() {
                    Some("caFiles") => {
                        if let Some(l) = val.as_sequence() {
                            out.extend(l.iter().filter_map(|e| e.as_str().map(String::from)));
                        }
                    }
                    Some("certFile") | Some("keyFile") => {
                        if let Some(s) = val.as_str() {
                            out.push(s.into());
                        }
                    }
                    _ => {}
                }
                collect_files(val, out);
            }
        }
        serde_yaml::Value::Sequence(l) => l.iter().for_each(|e| collect_files(e, out)),
        _ => {}
    }
}

/// Ligne JSON finale du conteneur.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriterResult {
    pub ok: bool,
    #[serde(rename = "erreur", default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(rename = "ecrits", default, skip_serializing_if = "Vec::is_empty")]
    pub written: Vec<String>,
    #[serde(rename = "supprimes", default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<String>,
    #[serde(rename = "inchanges", default, skip_serializing_if = "Vec::is_empty")]
    pub unchanged: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    #[serde(
        rename = "sauvegarde",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub backup: String,
    #[serde(
        rename = "premiere",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub first: bool,
}

/// Dernière ligne JSON de résultat dans des logs (préfixes d'horodatage tolérés).
pub fn extract_result(logs: &str) -> Option<WriterResult> {
    for line in logs.lines().rev() {
        let Some(j) = line.find("{\"") else { continue };
        if !line.contains("\"ok\"") {
            continue;
        }
        let mut de = serde_json::Deserializer::from_str(&line[j..]);
        if let Ok(r) = WriterResult::deserialize(&mut de) {
            return Some(r);
        }
    }
    None
}

#[cfg(test)]
pub(crate) const TEST_CERT: &str = "-----BEGIN CERTIFICATE-----
MIIBdjCCARugAwIBAgIUSvrforg1LOjPmW18qnYSEFpAUgEwCgYIKoZIzj0EAwIw
DzENMAsGA1UEAwwEdGVzdDAgFw0yNjEyMjUxNDUzNDlaGA8yMTI2MTIwMTE0NTM0
OVowDzENMAsGA1UEAwwEdGVzdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABNbW
crThbLUNUq9GR0l9xtEcnGQizXjRlZhcmyk2nX6Q5WC8MXsX4ML+G4SBWbxElOfU
Pj7s3rhK2GZCvrWNALajUzBRMB0GA1UdDgQWBBSwX0Wkr6v+hu7U7q7iwPGdTtv0
2zAfBgNVHSMEGDAWgBSwX0Wkr6v+hu7U7q7iwPGdTtv02zAPBgNVHRMBAf8EBTAD
AQH/MAoGCCqGSM49BAMCA0kAMEYCIQCVcAo2HTg7VT3CjeDXiglEytJaTtomKdmk
RP5DJo6EQgIhANKOK0eYQZVzTwGJbT9nVh+xgzUbfAExXZlk0kJAOgnB
-----END CERTIFICATE-----
";

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "http:\n  middlewares:\n    x:\n      ipAllowList: {}\n";
    const CA: &str = "tls:\n  options:\n    m:\n      clientAuth:\n        caFiles:\n          - /traefik/dynamic/ca.crt\n";

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    #[test]
    fn names_are_flat_and_restricted() {
        for bad in [
            "../x.yml",
            "a/b.yml",
            "A.yml",
            "x.sh",
            ".x.yml",
            "x.key",
            "",
            &format!("{}.yml", "a".repeat(70)),
            "a..b.yml",
        ] {
            assert!(!valid_name(bad), "{bad:?} devrait être refusé");
        }
        for good in ["auth.silvain.eu.yml", "private-app.yaml", "ca-pc-perco.crt"] {
            assert!(valid_name(good), "{good:?} devrait être accepté");
        }
    }

    #[test]
    fn invalid_batches_are_refused() {
        let cases: Vec<(&str, Batch)> = vec![
            ("vide", Batch::default()),
            ("yaml cassé", Batch::new("c", &[("a.yml", "a: [b")])),
            ("clé privée", Batch::new("c", &[("a.yml", &format!("{OK}# -----BEGIN PRIVATE KEY-----"))])),
            ("crt invalide", Batch::new("c", &[("a.crt", "pas un certificat")])),
            ("ca absent", Batch::new("c", &[("a.yml", CA)])),
            ("ca hors dossier", Batch::new("c", &[("a.yml", "tls:\n  options:\n    m:\n      clientAuth:\n        caFiles:\n          - /etc/passwd\n")])),
            ("nom piégé", Batch::new("c", &[("../a.yml", OK)])),
            ("document vide", Batch::new("c", &[("a.yml", "# rien\n")])),
            ("contenu après certificat", Batch::new("c", &[("a.crt", &format!("{TEST_CERT}reste"))])),
        ];
        for (name, b) in cases {
            assert!(validate(&b, &none()).is_err(), "{name} : refus attendu");
        }
        let big = Batch::new(
            "c",
            &[("a.yml", &format!("{OK}{}", "#".repeat(MAX_FILE_BYTES)))],
        );
        assert!(validate(&big, &none()).is_err());
    }

    #[test]
    fn valid_batches_and_references_are_accepted() {
        assert!(validate(&Batch::new("c", &[("a.yml", OK)]), &none()).is_ok());
        let mut b = Batch::new("c", &[("a.yml", CA)]);
        b.files
            .insert("ca.crt".into(), TEST_CERT.as_bytes().to_vec());
        assert!(validate(&b, &none()).is_ok(), "{:?}", validate(&b, &none()));
        // référence satisfaite par un fichier déjà posé
        let existing: BTreeSet<String> = ["ca.crt".to_string()].into();
        assert!(validate(&Batch::new("c", &[("a.yml", CA)]), &existing).is_ok());
        // plusieurs certificats dans un même fichier
        let two = format!("{TEST_CERT}{TEST_CERT}");
        assert!(validate(&Batch::new("c", &[("ca.crt", &two)]), &none()).is_ok());
    }

    #[test]
    fn the_json_form_uses_base64_and_refuses_unknown_keys() {
        let b = Batch::new("abc", &[("a.yml", OK)]);
        let json = serde_json::to_string(&b).unwrap();
        assert!(
            json.contains("\"fichiers\"") || json.contains("\"files\""),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Batch>(&json).unwrap(), b);
        assert!(
            serde_json::from_str::<Batch>("{\"commit\":\"c\",\"fichiers\":{},\"x\":1}").is_err()
        );
    }

    #[test]
    fn the_result_line_is_found_in_prefixed_logs() {
        let logs = "2026-12-25T10:00:00Z début\n2026-12-25T10:00:01Z {\"ok\":true,\"ecrits\":[\"a.yml\"],\"sha256\":\"x\"}\n";
        let r = extract_result(logs).unwrap();
        assert!(r.ok && r.written == ["a.yml"]);
        assert!(extract_result("rien ici\n{\"autre\":1}").is_none());
        assert!(
            !extract_result("{\"ok\":false,\"erreur\":\"boom\"}")
                .unwrap()
                .ok
        );
    }
}
