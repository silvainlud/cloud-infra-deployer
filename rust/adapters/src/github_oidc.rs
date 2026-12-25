//! Vérification des jetons OIDC de GitHub Actions : RS256 uniquement, JWKS en cache, émetteur, audience,
//! `exp`/`nbf` (±60 s), durée de vie bornée et `repository_owner_id` de confiance.
//! Les raisons de refus vont au journal d'audit : elles ne contiennent ni le jeton ni sa signature.

use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Duration, TimeZone, Utc};
use deployer_application::deploy::{TokenError, TokenVerifier};
use deployer_application::Clock;
use deployer_domain::deploy::Claims;
use jsonwebtoken::{Algorithm, DecodingKey};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

pub const GITHUB_ISSUER: &str = "https://token.actions.githubusercontent.com";
const LEEWAY_S: i64 = 60;
const MAX_LIFETIME_H: i64 = 2;
const MIN_RELOAD_S: i64 = 60;
const MAX_TOKEN_BYTES: usize = 16 << 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// Réseau, DNS, certificats, HTTP ≠ 200 : défaut d'infrastructure, pas du jeton.
    Unavailable(String),
    Unknown(String),
}

#[async_trait]
pub trait KeySource: Send + Sync {
    async fn key(&self, kid: &str) -> Result<DecodingKey, KeyError>;
}

/// Clés publiques de l'émetteur, mises en cache.
pub struct HttpJwks {
    url: String,
    http: reqwest::Client,
    clock: Arc<dyn Clock>,
    cache: Mutex<Cache>,
}

#[derive(Default)]
struct Cache {
    keys: HashMap<String, DecodingKey>,
    last_load: Option<DateTime<Utc>>,
}

impl HttpJwks {
    pub fn new(url: &str, clock: Arc<dyn Clock>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("client HTTP");
        Self {
            url: url.into(),
            http,
            clock,
            cache: Mutex::new(Cache::default()),
        }
    }

    async fn load(&self) -> Result<HashMap<String, DecodingKey>, KeyError> {
        #[derive(Deserialize)]
        struct Jwk {
            #[serde(default)]
            kty: String,
            #[serde(default)]
            kid: String,
            #[serde(default)]
            n: String,
            #[serde(default)]
            e: String,
        }
        #[derive(Deserialize)]
        struct Doc {
            #[serde(default)]
            keys: Vec<Jwk>,
        }
        let down = |m: String| KeyError::Unavailable(format!("{} : {m}", self.url));
        let resp = self
            .http
            .get(&self.url)
            .send()
            .await
            .map_err(|e| down(e.without_url().to_string()))?;
        if !resp.status().is_success() {
            return Err(down(format!("HTTP {}", resp.status().as_u16())));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| down(e.without_url().to_string()))?;
        if bytes.len() > 1 << 20 {
            return Err(down("réponse trop grande".into()));
        }
        let doc: Doc =
            serde_json::from_slice(&bytes).map_err(|e| down(format!("réponse illisible : {e}")))?;
        let keys: HashMap<_, _> = doc
            .keys
            .into_iter()
            .filter(|k| k.kty == "RSA" && !k.kid.is_empty())
            .filter_map(|k| {
                DecodingKey::from_rsa_components(&k.n, &k.e)
                    .ok()
                    .map(|d| (k.kid, d))
            })
            .collect();
        if keys.is_empty() {
            return Err(down("aucune clé RSA".into()));
        }
        Ok(keys)
    }

    /// Télécharge le JWKS (démarrage) et renvoie le nombre de clés, ou l'erreur réseau.
    pub async fn probe(&self) -> Result<usize, String> {
        let keys = self.load().await.map_err(|e| match e {
            KeyError::Unavailable(m) | KeyError::Unknown(m) => m,
        })?;
        let mut c = self.cache.lock().await;
        c.last_load = Some(self.clock.now());
        let n = keys.len();
        c.keys = keys;
        Ok(n)
    }
}

#[async_trait]
impl KeySource for HttpJwks {
    async fn key(&self, kid: &str) -> Result<DecodingKey, KeyError> {
        let mut c = self.cache.lock().await;
        if let Some(k) = c.keys.get(kid) {
            return Ok(k.clone());
        }
        // kid inconnu : rechargement, au plus un par délai minimal (évite l'amplification)
        let now = self.clock.now();
        if let Some(last) = c.last_load {
            if now - last < Duration::seconds(MIN_RELOAD_S) {
                return Err(KeyError::Unknown(
                    "kid inconnu, rechargement du JWKS limité à 1 par minute".into(),
                ));
            }
        }
        c.last_load = Some(now);
        c.keys = self.load().await?;
        c.keys.get(kid).cloned().ok_or_else(|| {
            KeyError::Unknown(format!(
                "kid inconnu après rechargement du JWKS ({} clé(s) publiée(s))",
                c.keys.len()
            ))
        })
    }
}

pub struct GithubOidcVerifier {
    pub issuer: String,
    pub audience: String,
    /// `repository_owner_id` acceptés (compte personnel, organisations de confiance).
    pub owner_ids: Vec<String>,
    keys: Arc<dyn KeySource>,
    clock: Arc<dyn Clock>,
}

impl GithubOidcVerifier {
    pub fn new(
        issuer: &str,
        audience: &str,
        owner_ids: Vec<String>,
        keys: Arc<dyn KeySource>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            issuer: issuer.into(),
            audience: audience.into(),
            owner_ids,
            keys,
            clock,
        }
    }
}

#[derive(Deserialize)]
struct Header {
    #[serde(default)]
    alg: String,
    #[serde(default)]
    kid: String,
}

#[derive(Deserialize, Default)]
struct Payload {
    #[serde(default)]
    iss: String,
    #[serde(default)]
    sub: String,
    #[serde(default)]
    aud: serde_json::Value,
    exp: Option<f64>,
    nbf: Option<f64>,
    iat: Option<f64>,
    #[serde(default)]
    repository: String,
    #[serde(default)]
    repository_owner_id: String,
    #[serde(default, rename = "ref")]
    git_ref: String,
    #[serde(default)]
    environment: String,
    #[serde(default)]
    job_workflow_ref: String,
    #[serde(default)]
    actor: String,
    #[serde(default)]
    sha: String,
    #[serde(default)]
    run_id: String,
}

/// Borne une valeur issue du jeton avant de la journaliser.
fn short(s: &str) -> String {
    if s.chars().count() > 80 {
        format!("{}…", s.chars().take(80).collect::<String>())
    } else {
        s.to_string()
    }
}

fn audience_ok(aud: &serde_json::Value, want: &str) -> bool {
    match aud {
        serde_json::Value::String(s) => s == want,
        serde_json::Value::Array(l) => l.iter().any(|a| a.as_str() == Some(want)),
        _ => false,
    }
}

fn at(secs: f64) -> DateTime<Utc> {
    Utc.timestamp_opt(secs as i64, 0)
        .single()
        .unwrap_or(DateTime::<Utc>::MIN_UTC)
}

fn decode_segment<T: serde::de::DeserializeOwned>(seg: &str) -> Option<T> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(seg).ok()?).ok()
}

#[async_trait]
impl TokenVerifier for GithubOidcVerifier {
    async fn verify(&self, token: &str) -> Result<Claims, TokenError> {
        let fail = |m: String| Err(TokenError::Invalid(m));
        if token.is_empty() {
            return fail("jeton vide".into());
        }
        if token.len() > MAX_TOKEN_BYTES {
            return fail(format!("jeton trop long ({} octets)", token.len()));
        }
        let p: Vec<&str> = token.split('.').collect();
        if p.len() != 3 || p[2].is_empty() {
            return fail(format!(
                "format incorrect ({} segments, signature présente : {})",
                p.len(),
                p.len() == 3 && !p[2].is_empty()
            ));
        }
        let Some(h) = decode_segment::<Header>(p[0]) else {
            return fail("en-tête illisible".into());
        };
        if h.alg != "RS256" || h.kid.is_empty() {
            return fail(format!(
                "algorithme ou kid non accepté (alg={}, kid présent : {})",
                short(&h.alg),
                !h.kid.is_empty()
            ));
        }
        if URL_SAFE_NO_PAD.decode(p[2]).is_err() {
            return fail("signature".into());
        }
        let key = match self.keys.key(&h.kid).await {
            Ok(k) => k,
            Err(KeyError::Unavailable(m)) => return Err(TokenError::KeysUnavailable(m)),
            Err(KeyError::Unknown(m)) => {
                return fail(format!("clé inconnue (kid={} : {m})", short(&h.kid)))
            }
        };
        let signed = format!("{}.{}", p[0], p[1]);
        if !jsonwebtoken::crypto::verify(p[2], signed.as_bytes(), &key, Algorithm::RS256)
            .unwrap_or(false)
        {
            return fail("signature incorrecte".into());
        }
        let Some(b) = decode_segment::<Payload>(p[1]) else {
            return fail("charge utile illisible".into());
        };
        if b.iss != self.issuer {
            return fail(format!(
                "émetteur différent (attendu {}, obtenu {})",
                self.issuer,
                short(&b.iss)
            ));
        }
        if !audience_ok(&b.aud, &self.audience) {
            return fail(format!(
                "audience différente (attendue {}, obtenue {})",
                self.audience,
                short(&b.aud.to_string())
            ));
        }
        let now = self.clock.now();
        let leeway = Duration::seconds(LEEWAY_S);
        let (Some(exp), true) = (b.exp, b.nbf.is_some() || b.iat.is_some()) else {
            return fail(format!(
                "exp ou nbf/iat absent (repository={})",
                short(&b.repository)
            ));
        };
        let exp = at(exp);
        if now > exp + leeway {
            return fail(format!(
                "expiré (exp={}, heure du serveur {}, repository={})",
                exp.to_rfc3339(),
                now.to_rfc3339(),
                short(&b.repository)
            ));
        }
        if exp - now > Duration::hours(MAX_LIFETIME_H) {
            return fail(format!("durée de vie excessive (exp={})", exp.to_rfc3339()));
        }
        if let Some(nbf) = b.nbf {
            if now + leeway < at(nbf) {
                return fail(format!(
                    "pas encore valide (nbf={}, heure du serveur {} : décalage d'horloge ?)",
                    at(nbf).to_rfc3339(),
                    now.to_rfc3339()
                ));
            }
        }
        if b.repository_owner_id.is_empty() || !self.owner_ids.contains(&b.repository_owner_id) {
            // raison pour le journal d'audit uniquement (le client reçoit une réponse uniforme)
            return fail(format!(
                "repository_owner_id non autorisé (obtenu {:?}, repository={} ; acceptés : {}) : à ajouter à DEPLOY_OWNER_IDS si ce propriétaire est de confiance",
                short(&b.repository_owner_id), short(&b.repository), self.owner_ids.join(", ")
            ));
        }
        Ok(Claims {
            issuer: b.iss,
            subject: b.sub,
            repository: b.repository,
            repository_owner_id: b.repository_owner_id,
            git_ref: b.git_ref,
            environment: b.environment,
            job_workflow_ref: b.job_workflow_ref,
            actor: b.actor,
            sha: b.sha,
            run_id: b.run_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deployer_application::deploy::fakes::ManualClock;
    use jsonwebtoken::EncodingKey;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const PRIV: &str = r#"-----BEGIN PRIVATE KEY-----
MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQCui/1ZuubD7pvS
2WlXS1C26YgwdjmFYIQ0I7C82Ga8yCsZBMVquVeljzz7ty+HuN9gfmneAbnqKdHq
CPBHNIXbxLDUOT1BCGHSUcFaHQZtJGFGPP4GJkxhra/TPxuGs5GMazRVo8jCwgP1
khjLnaddLnLHPfOM6qLJJOTUDKFpHnb9fabHMKFn20pyzsDrBY6bBUbJ8H/QwUJ4
+yDEQjJDj+bPEqJt6GcHvABNT3XEoSZBqgTtkXA4Kn1NeYReUon5L/OElOnGGH7a
xxuR2YnbeLPKHMZVOmw7Ey6fujKax4BESejoSj+l2kFfoJ+QORoyQZflYhTarOp9
TIvlkGbbAgMBAAECggEAAlF7ARD7isVT35xiSueiSpZPBIlRAO6AWiAKyKyoBDlu
KRwEqzvES82GHvDd7BPHaRMhMp1xCEGbt3hDz9VowNgNfoeoiboj4nhZSjFVYvYo
9XqHrvk56go1ovW/1ru5m9TzWTfXdFXeBHvatx7yfB6SCQdsD5SiqqRelMwze0ok
OqiBbuPf/HZ7l7k/MzePT3H3Q7jnhjvTpEyu8CMyKxL+sTAOwsQAhiapVnWYLcTT
6tI7hC0RvsimZ2XYwNiMWGct1BAA8IvE+IbnuJ1o1fYSAE7CcB7JosDHacgvJGcl
+BI8vAhLHwtuP69bv87VhYAzJvzbit/aRNqvu7S6cQKBgQDeX3VUIlIVCkjRUns6
KCh306VkRz53Kj8VbPWd2IeE63EdM1wjFWubFuu2Wdh3m/SGd9i4PPhf3pMJVLJ7
GFknXWGxNl6rE5eYvm6RHGBqm0BWVJktG4i4KK1pXY1gQYY7l2eMgnW0A3zBIMTy
9lRZ8yqjfpmHdBgDWTfgpxFytQKBgQDI8RSEfg4hmt53TQtc7XLLpoRn/n7iq6qa
SQitOevM5aqWci/xvPoY4pwGCwuvuQLr1d1Kiyw0JJos6mQK5k1YIh8qzebehwd6
g0C+XLKJHec0LGsRF1k3tBjtnUTtfq8WgIMYnAjy1Iby0EKlVJNAxNMvMxVziHu7
NbUTgKGdTwKBgFIemmuJiRpwA9gZR5yAfAFUTX2suaq0FTvKUyIJdnJlqA4Ki3oB
TQ2m90EOCNyS4UhPNd9D1M1CmrYVaxv+L95To+IXm/o9b/xeRuKbwhdcYfP/pdl8
k46+ptuEStNDH1keXoULIIBr0URY36KByUC2hgZ+mB/nhX6nEfWKfO0JAoGATJjJ
b2/1xw2X+/YcfMHu3n6NPm8ewx0ZHVL1wcKwhhyOGGdSq12UIGRRgWQ4gjWOTYPq
pP3ETeQd+T0oAZekqBHpu5Fdjjn+uc7KoUYIsIf7mEHOVmeGFNvMHNe0bKu75mH6
lyjzqE0nW+vTW96Pe0MMFZPte2rtb4GbkuGXubUCgYAK6GMEb64pou1QzBccvko6
uQH6cri4CflwCAYMP+GQ6JEGm8psQL0DDqolSR2bU8H+r7Z+HLdZWpQ2jyTeb+iA
HculUzOvB5Vdn2pPnYykDHrtf2CPWBfgHsFHGghvqnEyX2CU31JNEpbxvlXJWcv7
BB3REih+tNAnFrkwBeCjrw==
-----END PRIVATE KEY-----
"#;
    const PRIV_OTHER: &str = r#"-----BEGIN PRIVATE KEY-----
MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCms33tYkslOgzL
bYYEHd9fp5gL+xhvnxLRKKG8/AxsG00r6I6mkzNZbp/DCRwhKnG8hvKvKazkzU6L
dZIiTvwiQw1vYwmIkqbYSgTXgavuoIz7UBQUSaTlXaIfAHhecF4T619ap4B7j7C/
FOV54SbGBTV1JCxvvui7Dh7v0+kcVsMq+oWlH+rb2O4yMtyxWhTAPVmoNq5pSqdd
40/+2Ti7U5I1iPcRHF3eJ1CnlyWAr5GasYkBTOIeorgRSdxiPusV3oHwlD5S/UB7
AMVxvlthCpvX8qm9Pdw/rzDdXA3Cn2PqU7EWz2muX7V7y/3xabvoPKGRXjlLErOp
nofSzNbDAgMBAAECggEAR1AZ2udlxjMjLhNYdYJiAIWtodJ1Das7XYbIShR5K/Yx
+UqvW8s0+Fk+tyy6f+Wsaj5Aq3ZkpCzAISDWtx6a9f1BThlMBsTV40km8Rpj9t1v
8kK7lEI87HI13JVS6POhC1xxmlJ1wGYj8lp6IL2U3Ll1uPsUl2lQHlVYHrjEzH4P
IkVYAVIx6LWl1sC8EogO7hSKDOAGNJJXuFwzyG6Y44jrMbpVhI3Zn4P881O3YKaj
D6eh42GTIhz+ORX2dfxLiNMVN7D2ETqcfg8FRom8e6xgAUbjKulWeeU4VWkEtOMH
IG4/eaGOwihMcXnrgjHRztHw07aS9R9INLuhVNUXoQKBgQDq55ctPfp1wuOybxdl
N762e+MEPNi/PDJj7KGy9a6ZLSY6IOhLmevQjQF4oDLct4hsUyZRh4ryLrdcqF0Y
8SDilqctR/ANHSfoGzAkKd4bHu443tnc1iVWQjklXHZsRHej1t1KcJy2BVo9feyy
z8onGAW3mBFSppptDP9A+EOdLwKBgQC1q+qvKSTqpKsHaz4Q68f834zYh4Ijb+33
J5ZP9qB5xQU3HIDBGSUZmFG99Od99kdc4qN9y1JVANQ76CNMchQMUmBwSE50B7Jg
JdrmQuGTJ+o90ARXtz5/BVppflPzsSVW7VGDGlYggXlWTMewjwneE1lJZayIvaa5
CvbOnGLCrQKBgHrdzaYdX+7OlFiVYNBRexBp9lEWHmzQaK75a452kO+PvQn0gmxg
wwZfaqCUcmYeHV5Dk6xbUCLiqoftjFxqaz/5etHlabsCQAhYiDKyL3lSEVpvvdaT
sA3RL6DKHyr8GPP6g97WzjEq1YuKXQ8ePmd6WiswgAcSG33kqXJrKLqDAoGBAJrM
oY2dbnJt27nXnKxIbEFBrz71wGM3xbo6xi7exIDd64K5S9C9/0ne65AD9Zj0WHyC
NbNDo6UArtdZB3LlJcYWD0y9n/PodwrMVsirppCAi20eKgUgBCWxxwdq+FgG0v1N
/I3MzCSojl6F0AXW7B6JuCP9edWOXFkCSallwhWFAoGAYuq5i5g3hf8mTLeeFQeJ
0OSyYwEflii3BIgwm06E1r8Tw74576yObcVuraAdiYkW+ov6bk6dcATXR3N0swwo
4vJCZpMwr4uEhG2pan+TAl+z4GXPGbSeAiwEBOwR/UvijewnrVgMayQkH0akianB
5vTn8jkXj1ku1bQipyUUjyQ=
-----END PRIVATE KEY-----
"#;
    const N: &str = "rov9Wbrmw-6b0tlpV0tQtumIMHY5hWCENCOwvNhmvMgrGQTFarlXpY88-7cvh7jfYH5p3gG56inR6gjwRzSF28Sw1Dk9QQhh0lHBWh0GbSRhRjz-BiZMYa2v0z8bhrORjGs0VaPIwsID9ZIYy52nXS5yxz3zjOqiySTk1AyhaR52_X2mxzChZ9tKcs7A6wWOmwVGyfB_0MFCePsgxEIyQ4_mzxKibehnB7wATU91xKEmQaoE7ZFwOCp9TXmEXlKJ-S_zhJTpxhh-2scbkdmJ23izyhzGVTpsOxMun7oymseAREno6Eo_pdpBX6CfkDkaMkGX5WIU2qzqfUyL5ZBm2w";
    const AUD: &str = "deploy-gateway";
    const OWNER: &str = "37145433";

    struct Fixed(DecodingKey);
    #[async_trait]
    impl KeySource for Fixed {
        async fn key(&self, kid: &str) -> Result<DecodingKey, KeyError> {
            if kid == "k1" {
                Ok(self.0.clone())
            } else {
                Err(KeyError::Unknown("kid inconnu".into()))
            }
        }
    }
    struct Down;
    #[async_trait]
    impl KeySource for Down {
        async fn key(&self, _: &str) -> Result<DecodingKey, KeyError> {
            Err(KeyError::Unavailable("dns".into()))
        }
    }

    fn sign(pem: &str, header: serde_json::Value, claims: serde_json::Value) -> String {
        let seg = |v: &serde_json::Value| URL_SAFE_NO_PAD.encode(serde_json::to_vec(v).unwrap());
        let msg = format!("{}.{}", seg(&header), seg(&claims));
        let sig = jsonwebtoken::crypto::sign(
            msg.as_bytes(),
            &EncodingKey::from_rsa_pem(pem.as_bytes()).unwrap(),
            Algorithm::RS256,
        )
        .unwrap();
        format!("{msg}.{sig}")
    }

    struct Ctx {
        v: GithubOidcVerifier,
        now: DateTime<Utc>,
    }

    fn ctx() -> Ctx {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let keys = Arc::new(Fixed(DecodingKey::from_rsa_components(N, "AQAB").unwrap()));
        let v = GithubOidcVerifier::new(
            GITHUB_ISSUER,
            AUD,
            vec![OWNER.into()],
            keys,
            Arc::new(ManualClock::new(now)),
        );
        Ctx { v, now }
    }

    fn valid(now: DateTime<Utc>) -> serde_json::Value {
        json!({
            "iss": GITHUB_ISSUER, "sub": "repo:silvainlud/riftbound-api:environment:production", "aud": AUD,
            "exp": (now + Duration::minutes(5)).timestamp(), "nbf": (now - Duration::minutes(1)).timestamp(),
            "iat": now.timestamp(), "repository": "silvainlud/riftbound-api", "repository_owner_id": OWNER,
            "ref": "refs/heads/main", "environment": "production",
            "job_workflow_ref": "silvainlud/riftbound-api/.github/workflows/d.yml@refs/heads/main",
            "actor": "ludwig", "sha": "abc", "run_id": "42"
        })
    }

    fn hdr() -> serde_json::Value {
        json!({"alg": "RS256", "kid": "k1", "typ": "JWT"})
    }

    #[tokio::test]
    async fn accepts_a_valid_token_and_exposes_the_claims() {
        let c = ctx();
        let cl = c.v.verify(&sign(PRIV, hdr(), valid(c.now))).await.unwrap();
        assert_eq!(
            (
                cl.repository.as_str(),
                cl.git_ref.as_str(),
                cl.environment.as_str(),
                cl.actor.as_str(),
                cl.run_id.as_str()
            ),
            (
                "silvainlud/riftbound-api",
                "refs/heads/main",
                "production",
                "ludwig",
                "42"
            )
        );
    }

    #[tokio::test]
    async fn token_matrix() {
        let c = ctx();
        let n = c.now;
        let with = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut m = valid(n);
            f(&mut m);
            sign(PRIV, hdr(), m)
        };
        let ts = |d: Duration| (n + d).timestamp();
        let cases: Vec<(&str, String, bool)> = vec![
            ("valide", sign(PRIV, hdr(), valid(n)), true),
            (
                "aud en tableau",
                with(&|m| m["aud"] = json!(["x", AUD])),
                true,
            ),
            (
                "signature d'une autre clé",
                sign(PRIV_OTHER, hdr(), valid(n)),
                false,
            ),
            (
                "mauvaise audience",
                with(&|m| m["aud"] = json!("autre")),
                false,
            ),
            (
                "mauvais émetteur",
                with(&|m| m["iss"] = json!("https://evil.example")),
                false,
            ),
            (
                "expiré",
                with(&|m| m["exp"] = json!(ts(Duration::minutes(-2)))),
                false,
            ),
            (
                "expiré dans la tolérance",
                with(&|m| m["exp"] = json!(ts(Duration::seconds(-30)))),
                true,
            ),
            (
                "pas encore valide",
                with(&|m| m["nbf"] = json!(ts(Duration::minutes(2)))),
                false,
            ),
            (
                "nbf dans la tolérance",
                with(&|m| m["nbf"] = json!(ts(Duration::seconds(30)))),
                true,
            ),
            (
                "exp absent",
                with(&|m| {
                    m.as_object_mut().unwrap().remove("exp");
                }),
                false,
            ),
            (
                "durée de vie excessive",
                with(&|m| m["exp"] = json!(ts(Duration::hours(48)))),
                false,
            ),
            (
                "propriétaire différent",
                with(&|m| m["repository_owner_id"] = json!("1")),
                false,
            ),
            (
                "propriétaire absent",
                with(&|m| {
                    m.as_object_mut().unwrap().remove("repository_owner_id");
                }),
                false,
            ),
            (
                "alg none",
                sign(PRIV, json!({"alg": "none", "kid": "k1"}), valid(n)),
                false,
            ),
            (
                "alg HS256",
                sign(PRIV, json!({"alg": "HS256", "kid": "k1"}), valid(n)),
                false,
            ),
            (
                "kid inconnu",
                sign(PRIV, json!({"alg": "RS256", "kid": "zzz"}), valid(n)),
                false,
            ),
            (
                "kid absent",
                sign(PRIV, json!({"alg": "RS256"}), valid(n)),
                false,
            ),
            ("pas un jeton", "abc".into(), false),
            ("vide", String::new(), false),
            ("quatre segments", "a.b.c.d".into(), false),
            (
                "signature vide",
                format!(
                    "{}.",
                    sign(PRIV, hdr(), valid(n)).rsplit_once('.').unwrap().0
                ),
                false,
            ),
            ("trop long", "a".repeat(20_000), false),
        ];
        for (name, token, ok) in cases {
            let r = c.v.verify(&token).await;
            assert_eq!(r.is_ok(), ok, "{name} : {r:?}");
            if !ok {
                assert!(matches!(r, Err(TokenError::Invalid(_))), "{name}");
            }
        }
    }

    #[tokio::test]
    async fn refusal_reasons_help_the_audit_log_without_leaking_the_token() {
        let c = ctx();
        let reason = |t: String| {
            let c = &c;
            async move {
                match c.v.verify(&t).await {
                    Err(TokenError::Invalid(m)) => (m, t),
                    other => panic!("{other:?}"),
                }
            }
        };
        let mut m = valid(c.now);
        m["aud"] = json!("mauvaise");
        let (r, t) = reason(sign(PRIV, hdr(), m)).await;
        assert!(
            r.contains("audience différente (attendue deploy-gateway, obtenue \"mauvaise\")"),
            "{r}"
        );
        assert!(
            !r.contains(t.rsplit('.').next().unwrap()),
            "la signature figure dans la raison"
        );
        let mut m = valid(c.now);
        m["repository_owner_id"] = json!("123");
        let (r, _) = reason(sign(PRIV, hdr(), m)).await;
        assert!(
            r.contains("repository_owner_id non autorisé")
                && r.contains("DEPLOY_OWNER_IDS")
                && r.contains("silvainlud/riftbound-api"),
            "{r}"
        );
        let mut m = valid(c.now);
        m["exp"] = json!((c.now - Duration::minutes(5)).timestamp());
        assert!(reason(sign(PRIV, hdr(), m)).await.0.contains("expiré"));
        assert!(reason("a.b".into()).await.0.contains("format incorrect"));
        assert!(
            reason(sign(PRIV, json!({"alg":"HS256","kid":"k1"}), valid(c.now)))
                .await
                .0
                .contains("algorithme ou kid non accepté (alg=HS256")
        );
        assert!(reason(sign(
            PRIV,
            json!({"alg":"RS256","kid":"inconnu"}),
            valid(c.now)
        ))
        .await
        .0
        .contains("clé inconnue"));
    }

    #[tokio::test]
    async fn unreachable_keys_are_distinct_from_an_invalid_token() {
        let now = Utc::now();
        let v = GithubOidcVerifier::new(
            GITHUB_ISSUER,
            AUD,
            vec![OWNER.into()],
            Arc::new(Down),
            Arc::new(ManualClock::new(now)),
        );
        let r = v.verify(&sign(PRIV, hdr(), valid(now))).await;
        assert!(
            matches!(r, Err(TokenError::KeysUnavailable(ref m)) if m.contains("dns")),
            "{r:?}"
        );
    }

    // ---- JWKS HTTP ----

    async fn jwks_server(
        kid: Arc<std::sync::Mutex<String>>,
        hits: Arc<AtomicUsize>,
        status: u16,
    ) -> String {
        let app = axum::Router::new().route(
            "/jwks",
            axum::routing::get(move || {
                let (kid, hits) = (kid.clone(), hits.clone());
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    let body = json!({"keys": [{"kty": "RSA", "kid": *kid.lock().unwrap(), "n": N, "e": "AQAB", "alg": "RS256"}, {"kty": "EC", "kid": "ec"}]});
                    (axum::http::StatusCode::from_u16(status).unwrap(), body.to_string())
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}/jwks")
    }

    #[tokio::test]
    async fn the_jwks_is_cached_and_follows_rotations_with_a_reload_limit() {
        let kid = Arc::new(std::sync::Mutex::new("k1".to_string()));
        let hits = Arc::new(AtomicUsize::new(0));
        let url = jwks_server(kid.clone(), hits.clone(), 200).await;
        let clock = Arc::new(ManualClock::new(
            Utc.timestamp_opt(1_800_000_000, 0).unwrap(),
        ));
        let jwks = Arc::new(HttpJwks::new(&url, clock.clone()));
        let v =
            GithubOidcVerifier::new(GITHUB_ISSUER, AUD, vec![OWNER.into()], jwks, clock.clone());
        let now = clock.now();
        let tok = sign(PRIV, hdr(), valid(now));
        for _ in 0..5 {
            v.verify(&tok).await.unwrap();
        }
        assert_eq!(hits.load(Ordering::SeqCst), 1, "JWKS non mis en cache");
        // rotation : nouveau kid publié, rechargement autorisé après le délai minimal
        *kid.lock().unwrap() = "k2".into();
        clock.advance(Duration::hours(1));
        let now = clock.now();
        v.verify(&sign(
            PRIV,
            json!({"alg": "RS256", "kid": "k2"}),
            valid(now),
        ))
        .await
        .unwrap();
        // des kid inconnus répétés ne provoquent pas une requête chacun
        let before = hits.load(Ordering::SeqCst);
        for _ in 0..10 {
            let _ = v
                .verify(&sign(
                    PRIV,
                    json!({"alg": "RS256", "kid": "inconnu"}),
                    valid(now),
                ))
                .await;
        }
        assert!(hits.load(Ordering::SeqCst) - before <= 1);
    }

    #[tokio::test]
    async fn an_unreachable_or_failing_jwks_endpoint_is_reported_as_unavailable() {
        let clock = Arc::new(ManualClock::new(Utc::now()));
        let bad = Arc::new(HttpJwks::new("http://127.0.0.1:1/jwks", clock.clone()));
        assert!(matches!(bad.key("k1").await, Err(KeyError::Unavailable(_))));
        let url = jwks_server(
            Arc::new(std::sync::Mutex::new("k1".into())),
            Arc::new(AtomicUsize::new(0)),
            500,
        )
        .await;
        let failing = HttpJwks::new(&url, clock);
        let e = failing.probe().await.unwrap_err();
        assert!(e.contains("HTTP 500"), "{e}");
    }

    #[tokio::test]
    async fn probing_counts_the_rsa_keys_only() {
        let url = jwks_server(
            Arc::new(std::sync::Mutex::new("k1".into())),
            Arc::new(AtomicUsize::new(0)),
            200,
        )
        .await;
        let j = HttpJwks::new(&url, Arc::new(ManualClock::new(Utc::now())));
        assert_eq!(j.probe().await.unwrap(), 1);
    }
}
