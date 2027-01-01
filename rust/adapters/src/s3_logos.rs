//! Client S3 minimal (PUT, DELETE, HEAD d'un objet) signé en AWS Signature V4, pour le bucket des logos (Garage). Pas de SDK AWS :
//! trois opérations suffisent. La clé secrète n'est jamais journalisée ni renvoyée (type `Secret`, aucune erreur ne la contient).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_application::logos::BucketLogos;
use deployer_domain::keycloak::Secret;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::time::Duration;

type HmacSha256 = Hmac<Sha256>;

const CACHE_CONTROL: &str = "public, max-age=300";
const CONTENT_TYPE: &str = "image/png";

pub struct S3Logos {
    http: reqwest::Client,
    hote: String,
    base: url::Url,
    region: String,
    bucket: String,
    acces: String,
    secret: Secret,
    style_chemin: bool,
}

impl S3Logos {
    /// `endpoint` : URL de l'API S3 (https ; http seulement en boucle locale, pour les essais).
    pub fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        acces: &str,
        secret: Secret,
        style_chemin: bool,
    ) -> Result<Self, String> {
        let base = url::Url::parse(endpoint.trim())
            .map_err(|_| "DEPLOYER_LOGOS_S3_ENDPOINT illisible (URL attendue)".to_string())?;
        let boucle = matches!(base.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !(base.scheme() == "https" || (base.scheme() == "http" && boucle)) {
            return Err("DEPLOYER_LOGOS_S3_ENDPOINT : https obligatoire".into());
        }
        if base.host_str().is_none()
            || base.query().is_some()
            || base.fragment().is_some()
            || !base.username().is_empty()
            || base.password().is_some()
        {
            return Err(
                "DEPLOYER_LOGOS_S3_ENDPOINT : ni identifiants, ni paramètre, ni fragment".into(),
            );
        }
        if bucket.is_empty() || bucket.contains('/') || region.is_empty() || acces.is_empty() {
            return Err("réglage S3 des logos incomplet ou invalide".into());
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "client HTTP S3".to_string())?;
        let hote = match base.port() {
            Some(p) => format!("{}:{p}", base.host_str().unwrap_or_default()),
            None => base.host_str().unwrap_or_default().to_string(),
        };
        Ok(S3Logos {
            http,
            hote,
            base,
            region: region.into(),
            bucket: bucket.into(),
            acces: acces.into(),
            secret,
            style_chemin,
        })
    }

    pub fn hote(&self) -> &str {
        &self.hote
    }

    /// `(hôte signé, chemin encodé)` de l'objet.
    fn cible(&self, cle: &str) -> (String, String) {
        let objet = encoder_chemin(cle);
        let prefixe = self.base.path().trim_end_matches('/');
        if self.style_chemin {
            (
                self.hote.clone(),
                format!("{prefixe}/{}/{objet}", encoder_segment(&self.bucket)),
            )
        } else {
            (
                format!("{}.{}", self.bucket, self.hote),
                format!("{prefixe}/{objet}"),
            )
        }
    }

    async fn requete(
        &self,
        methode: reqwest::Method,
        cle: &str,
        corps: Option<&[u8]>,
    ) -> Result<reqwest::StatusCode, String> {
        let (hote, chemin) = self.cible(cle);
        let maintenant = Utc::now();
        let hash = hex(&Sha256::digest(corps.unwrap_or_default()));
        let mut entetes: Vec<(String, String)> = vec![
            ("host".into(), hote.clone()),
            ("x-amz-content-sha256".into(), hash.clone()),
            ("x-amz-date".into(), horodatage(maintenant)),
        ];
        if corps.is_some() {
            entetes.push(("cache-control".into(), CACHE_CONTROL.into()));
            entetes.push(("content-type".into(), CONTENT_TYPE.into()));
        }
        let autorisation = autorisation(
            methode.as_str(),
            &chemin,
            &entetes,
            &hash,
            maintenant,
            &self.region,
            &self.acces,
            self.secret.expose(),
        );
        let url = format!("{}://{hote}{chemin}", self.base.scheme());
        let mut r = self.http.request(methode, url);
        for (n, v) in entetes.iter().filter(|(n, _)| n != "host") {
            r = r.header(n.as_str(), v.as_str());
        }
        r = r.header("authorization", autorisation);
        if let Some(c) = corps {
            r = r.body(c.to_vec());
        }
        let rep = r
            .send()
            .await
            .map_err(|e| format!("S3 injoignable ({})", classe_erreur(&e)))?;
        Ok(rep.status())
    }

    /// Existence de l'objet (HEAD).
    pub async fn existe(&self, cle: &str) -> Result<bool, String> {
        controle_cle(cle)?;
        match self.requete(reqwest::Method::HEAD, cle, None).await? {
            s if s.is_success() => Ok(true),
            s if s.as_u16() == 404 => Ok(false),
            s => Err(format!("S3 : HEAD refusé (statut {})", s.as_u16())),
        }
    }
}

fn classe_erreur(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "délai dépassé"
    } else if e.is_connect() {
        "connexion impossible"
    } else {
        "échec de la requête"
    }
}

/// Une clé qui changerait de sens une fois normalisée par l'URL (`.`, `..`, segment vide) n'est jamais demandée.
fn controle_cle(cle: &str) -> Result<(), String> {
    if cle.is_empty()
        || cle
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err("clé d'objet non admise".into());
    }
    Ok(())
}

#[async_trait]
impl BucketLogos for S3Logos {
    async fn deposer(&self, cle: &str, png: &[u8]) -> Result<(), String> {
        controle_cle(cle)?;
        let s = self.requete(reqwest::Method::PUT, cle, Some(png)).await?;
        if s.is_success() {
            Ok(())
        } else {
            Err(format!("S3 : PUT refusé (statut {})", s.as_u16()))
        }
    }

    async fn supprimer(&self, cle: &str) -> Result<(), String> {
        controle_cle(cle)?;
        let s = self.requete(reqwest::Method::DELETE, cle, None).await?;
        if s.is_success() || s.as_u16() == 404 {
            Ok(())
        } else {
            Err(format!("S3 : DELETE refusé (statut {})", s.as_u16()))
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// AWS Signature Version 4
// ---------------------------------------------------------------------------------------------------------------------

fn hex(o: &[u8]) -> String {
    o.iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac(cle: &[u8], donnees: &[u8]) -> Vec<u8> {
    let mut m = HmacSha256::new_from_slice(cle).expect("HMAC accepte toute longueur de clé");
    m.update(donnees);
    m.finalize().into_bytes().to_vec()
}

fn horodatage(t: DateTime<Utc>) -> String {
    t.format("%Y%m%dT%H%M%SZ").to_string()
}

/// Encodage d'un segment : tout sauf `A-Z a-z 0-9 - _ . ~`.
fn encoder_segment(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// Encodage d'une clé : chaque segment, les `/` restent.
fn encoder_chemin(cle: &str) -> String {
    cle.split('/')
        .map(encoder_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// En-tête `Authorization`. `entetes` : noms en minuscules, valeurs déjà nettoyées, `host` compris ; `chemin` déjà encodé.
#[allow(clippy::too_many_arguments)]
fn autorisation(
    methode: &str,
    chemin: &str,
    entetes: &[(String, String)],
    hash_corps: &str,
    t: DateTime<Utc>,
    region: &str,
    acces: &str,
    secret: &str,
) -> String {
    let mut tries: Vec<&(String, String)> = entetes.iter().collect();
    tries.sort_by(|a, b| a.0.cmp(&b.0));
    let canon_entetes: String = tries
        .iter()
        .map(|(n, v)| format!("{n}:{}\n", v.trim()))
        .collect();
    let signes = tries
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join(";");
    let chemin = if chemin.is_empty() { "/" } else { chemin };
    let requete = format!("{methode}\n{chemin}\n\n{canon_entetes}\n{signes}\n{hash_corps}");
    let jour = t.format("%Y%m%d").to_string();
    let portee = format!("{jour}/{region}/s3/aws4_request");
    let a_signer = format!(
        "AWS4-HMAC-SHA256\n{}\n{portee}\n{}",
        horodatage(t),
        hex(&Sha256::digest(requete.as_bytes()))
    );
    let k = hmac(format!("AWS4{secret}").as_bytes(), jour.as_bytes());
    let k = hmac(&k, region.as_bytes());
    let k = hmac(&k, b"s3");
    let k = hmac(&k, b"aws4_request");
    let signature = hex(&hmac(&k, a_signer.as_bytes()));
    format!("AWS4-HMAC-SHA256 Credential={acces}/{portee}, SignedHeaders={signes}, Signature={signature}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Bytes, extract::State, http::HeaderMap, routing::any, Router};
    use std::sync::{Arc, Mutex};

    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    #[test]
    fn signature_de_l_exemple_de_la_documentation_aws() {
        // GET Object (« examplebucket », test.txt, Range) de la documentation AWS « Signature Calculations for the Authorization Header »
        let t = DateTime::parse_from_rfc3339("2013-05-24T00:00:00Z")
            .unwrap()
            .to_utc();
        let entetes = vec![
            (
                "host".to_string(),
                "examplebucket.s3.amazonaws.com".to_string(),
            ),
            ("range".to_string(), "bytes=0-9".to_string()),
            ("x-amz-content-sha256".to_string(), EMPTY.to_string()),
            ("x-amz-date".to_string(), "20130524T000000Z".to_string()),
        ];
        let a = autorisation(
            "GET",
            "/test.txt",
            &entetes,
            EMPTY,
            t,
            "us-east-1",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        );
        assert_eq!(
            a,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn encodage_des_cles_brut_et_segment_par_segment() {
        assert_eq!(
            encoder_chemin("Silvain.Eu/deployer.png"),
            "Silvain.Eu/deployer.png"
        );
        assert_eq!(
            encoder_chemin("r/Mon App/é+x.png"),
            "r/Mon%20App/%C3%A9%2Bx.png"
        );
        assert!(controle_cle("r/../x.png").is_err());
        assert!(controle_cle("r//x.png").is_err());
        assert!(controle_cle("r/x.png").is_ok());
    }

    #[test]
    fn style_chemin_et_style_hote() {
        let f = |chemin| {
            S3Logos::new(
                "https://s3.exemple.eu",
                "garage",
                "keycloak-icon",
                "AK",
                Secret::new("SK"),
                chemin,
            )
            .unwrap()
        };
        assert_eq!(
            f(true).cible("r/c.png"),
            ("s3.exemple.eu".into(), "/keycloak-icon/r/c.png".into())
        );
        assert_eq!(
            f(false).cible("r/c.png"),
            ("keycloak-icon.s3.exemple.eu".into(), "/r/c.png".into())
        );
    }

    #[test]
    fn endpoint_refuse_http_distant_et_identifiants() {
        let e = |u: &str| S3Logos::new(u, "g", "b", "AK", Secret::new("SK"), true).err();
        assert!(e("http://s3.exemple.eu").is_some());
        assert!(e("https://u:p@s3.exemple.eu").is_some());
        assert!(e("https://s3.exemple.eu/?x=1").is_some());
        assert!(e("pas une url").is_some());
        assert!(e("https://s3.exemple.eu").is_none());
        assert!(e("http://127.0.0.1:3900").is_none());
    }

    type Vus = Arc<Mutex<Vec<(String, String, HeaderMap, Vec<u8>)>>>;

    async fn faux_s3(statut: u16) -> (String, Vus) {
        let vus: Vus = Default::default();
        async fn h(
            State((vus, statut)): State<(Vus, u16)>,
            m: axum::http::Method,
            u: axum::http::Uri,
            hd: HeaderMap,
            corps: Bytes,
        ) -> axum::http::StatusCode {
            vus.lock()
                .unwrap()
                .push((m.to_string(), u.path().to_string(), hd, corps.to_vec()));
            axum::http::StatusCode::from_u16(statut).unwrap()
        }
        let app = Router::new()
            .fallback(any(h))
            .with_state((vus.clone(), statut));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (format!("http://{a}"), vus)
    }

    #[tokio::test]
    async fn put_et_delete_signes_avec_les_bons_en_tetes() {
        let (url, vus) = faux_s3(200).await;
        let s3 = S3Logos::new(
            &url,
            "garage",
            "keycloak-icon",
            "GKabc",
            Secret::new("secret-tres-long"),
            true,
        )
        .unwrap();
        s3.deposer("Silvain.Eu/deployer.png", b"PNGDATA")
            .await
            .unwrap();
        s3.supprimer("Silvain.Eu/deployer.png").await.unwrap();
        assert!(s3.existe("Silvain.Eu/deployer.png").await.unwrap());
        let v = vus.lock().unwrap();
        assert_eq!(v.len(), 3);
        let (m, p, h, c) = &v[0];
        assert_eq!(
            (m.as_str(), p.as_str()),
            ("PUT", "/keycloak-icon/Silvain.Eu/deployer.png")
        );
        assert_eq!(c, b"PNGDATA");
        assert_eq!(h["content-type"], "image/png");
        assert_eq!(h["cache-control"], "public, max-age=300");
        assert_eq!(
            h["x-amz-content-sha256"],
            hex(&Sha256::digest(b"PNGDATA")).as_str()
        );
        let auth = h["authorization"].to_str().unwrap();
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=GKabc/"));
        assert!(auth.contains("/garage/s3/aws4_request"));
        assert!(auth.contains(
            "SignedHeaders=cache-control;content-type;host;x-amz-content-sha256;x-amz-date"
        ));
        assert!(!auth.contains("secret-tres-long"));
        assert_eq!(v[1].0, "DELETE");
        assert_eq!(v[2].0, "HEAD");
    }

    #[tokio::test]
    async fn erreurs_sans_secret_ni_corps() {
        let (url, _) = faux_s3(403).await;
        let s3 = S3Logos::new(
            &url,
            "garage",
            "b",
            "GKabc",
            Secret::new("secret-tres-long"),
            true,
        )
        .unwrap();
        let e = s3.deposer("r/c.png", b"x").await.unwrap_err();
        assert_eq!(e, "S3 : PUT refusé (statut 403)");
        assert!(s3.deposer("r/../c.png", b"x").await.is_err());
        let mort = S3Logos::new(
            "http://127.0.0.1:9",
            "garage",
            "b",
            "GKabc",
            Secret::new("secret-tres-long"),
            true,
        )
        .unwrap();
        let e = mort.deposer("r/c.png", b"x").await.unwrap_err();
        assert!(
            e.contains("injoignable") && !e.contains("secret") && !e.contains("127.0.0.1"),
            "{e}"
        );
        // un 404 à la suppression n'est pas une erreur
        let (url, _) = faux_s3(404).await;
        let s3 = S3Logos::new(&url, "garage", "b", "GKabc", Secret::new("s"), true).unwrap();
        s3.supprimer("r/c.png").await.unwrap();
    }
}
