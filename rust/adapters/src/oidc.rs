//! Client OpenID Connect (flux « authorization code » + PKCE S256) pour Keycloak.
//! Le jeton d'identité est vérifié (signature RS256 sur le JWKS, émetteur, audience, expiration, nonce).

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use deployer_domain::{sanitize_picture, Identity};
use jsonwebtoken::{jwk::JwkSet, Algorithm, DecodingKey, Validation};
use rand::RngCore;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::sync::OnceCell;

#[derive(Clone, Debug)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    /// URL publique de rappel, ex. `https://deploy.project.silvain.eu/auth/callback`.
    pub redirect_url: String,
    /// Nom de la revendication portant les groupes (Keycloak : `groups`).
    pub groups_claim: String,
}

#[derive(Debug)]
pub struct PendingLogin {
    pub state: String,
    pub nonce: String,
    pub verifier: String,
}

/// Droits lus dans un jeton d'identité **vérifié** (signature, émetteur, audience, expiration) et de quoi les renouveler.
/// `claim` est la valeur brute de `deployer_acces` : sa validation (version, rôles, périmètres) relève du domaine.
#[derive(Debug, Clone)]
pub struct TokenAccess {
    pub subject: String,
    pub claim: Option<serde_json::Value>,
    /// `exp` du jeton d'identité (secondes depuis l'epoch) : les droits ne survivent pas à cette échéance.
    pub expires_at: i64,
    pub refresh_token: Option<String>,
}

/// Nom du claim portant les droits par périmètre (contrat versionné du domaine).
pub const ACCESS_CLAIM: &str = deployer_domain::access::CLAIM_NAME;

#[derive(Debug, thiserror::Error)]
pub enum OidcError {
    /// Keycloak injoignable ou en erreur serveur : à signaler explicitement, jamais à traiter comme « aucun droit lu ».
    #[error("fournisseur d'identité indisponible : {0}")]
    Unavailable(String),
    /// Renouvellement refusé (session SSO terminée, jeton révoqué) : l'utilisateur doit se reconnecter.
    #[error("renouvellement refusé : {0}")]
    RefreshRejected(String),
    #[error("découverte OIDC impossible : {0}")]
    Discovery(String),
    #[error("échange du code refusé : {0}")]
    Exchange(String),
    #[error("demande d'authentification renforcée refusée : {0}")]
    StepUp(String),
    #[error("jeton d'identité invalide : {0}")]
    Token(String),
}

#[derive(Deserialize, Clone)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    #[serde(default)]
    userinfo_endpoint: Option<String>,
    #[serde(default)]
    pushed_authorization_request_endpoint: Option<String>,
}

pub struct OidcClient {
    cfg: OidcConfig,
    http: reqwest::Client,
    par_http: reqwest::Client,
    discovery: OnceCell<Discovery>,
}

impl OidcClient {
    /// Réglages de connexion utiles au diagnostic des droits : claim lue pour les groupes et realm de l'émetteur (jamais de secret).
    pub fn claim_groupes(&self) -> &str {
        &self.cfg.groups_claim
    }
    /// Realm de connexion : dernier segment de `…/realms/<realm>` de l'émetteur.
    pub fn realm_connexion(&self) -> Option<String> {
        self.cfg
            .issuer
            .trim_end_matches('/')
            .rsplit_once("/realms/")
            .map(|(_, r)| r.to_string())
    }
}

fn random_b64(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::rngs::OsRng.fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

impl OidcClient {
    pub fn new(cfg: OidcConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("client HTTP");
        let par_http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client HTTP PAR");
        Self {
            cfg,
            http,
            par_http,
            discovery: OnceCell::new(),
        }
    }

    async fn discovery(&self) -> Result<&Discovery, OidcError> {
        self.discovery
            .get_or_try_init(|| async {
                let url = format!(
                    "{}/.well-known/openid-configuration",
                    self.cfg.issuer.trim_end_matches('/')
                );
                let d: Discovery = self
                    .http
                    .get(url)
                    .send()
                    .await
                    .and_then(|r| r.error_for_status())
                    .map_err(|e| OidcError::Discovery(e.without_url().to_string()))?
                    .json()
                    .await
                    .map_err(|e| OidcError::Discovery(e.without_url().to_string()))?;
                Ok(d)
            })
            .await
    }

    /// URL de redirection vers Keycloak et valeurs à conserver côté serveur jusqu'au retour.
    pub async fn begin(&self) -> Result<(String, PendingLogin), OidcError> {
        self.begin_avec(false).await
    }

    /// Nouvelle authentification forcée (`prompt=login`, `max_age=0`) : ré-authentification récente avant une action sensible.
    pub async fn begin_reauth(&self) -> Result<(String, PendingLogin), OidcError> {
        self.begin_avec(true).await
    }

    /// La requête PAR empêche le navigateur de modifier le niveau d'authentification demandé.
    pub async fn begin_step_up(&self, acr: &str) -> Result<(String, PendingLogin), OidcError> {
        if acr.is_empty() {
            return Err(OidcError::StepUp("niveau ACR absent".into()));
        }
        let d = self.discovery().await?;
        if d.issuer != self.cfg.issuer {
            return Err(OidcError::StepUp("émetteur de découverte inattendu".into()));
        }
        let endpoint = d
            .pushed_authorization_request_endpoint
            .as_ref()
            .ok_or_else(|| OidcError::StepUp("point d'accès PAR absent".into()))?;
        let issuer_url =
            url::Url::parse(&self.cfg.issuer).map_err(|e| OidcError::Discovery(e.to_string()))?;
        let endpoint_url =
            url::Url::parse(endpoint).map_err(|e| OidcError::StepUp(e.to_string()))?;
        if issuer_url.scheme() == "https" && endpoint_url.scheme() != "https" {
            return Err(OidcError::StepUp("point d'accès PAR non HTTPS".into()));
        }
        let pending = PendingLogin {
            state: random_b64(24),
            nonce: random_b64(24),
            verifier: random_b64(48),
        };
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(pending.verifier.as_bytes()));
        let claims = serde_json::json!({"id_token": {"acr": {"essential": true, "values": [acr]}}})
            .to_string();
        let mut form = vec![
            ("response_type", "code"),
            ("client_id", self.cfg.client_id.as_str()),
            ("redirect_uri", self.cfg.redirect_url.as_str()),
            ("scope", "openid profile email"),
            ("state", pending.state.as_str()),
            ("nonce", pending.nonce.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("claims", claims.as_str()),
        ];
        if let Some(secret) = &self.cfg.client_secret {
            form.push(("client_secret", secret));
        }
        #[derive(Deserialize)]
        struct ParResponse {
            request_uri: String,
            expires_in: u64,
        }
        let response = self
            .par_http
            .post(endpoint)
            .form(&form)
            .send()
            .await
            .map_err(|e| OidcError::StepUp(e.without_url().to_string()))?;
        if !response.status().is_success() {
            return Err(OidcError::StepUp(format!(
                "PAR HTTP {}",
                response.status().as_u16()
            )));
        }
        let response: ParResponse = response
            .json()
            .await
            .map_err(|_| OidcError::StepUp("réponse PAR illisible".into()))?;
        if response.request_uri.is_empty() || response.expires_in == 0 {
            return Err(OidcError::StepUp("réponse PAR invalide".into()));
        }
        let mut url = url::Url::parse(&d.authorization_endpoint)
            .map_err(|e| OidcError::Discovery(e.to_string()))?;
        url.query_pairs_mut()
            .append_pair("client_id", &self.cfg.client_id)
            .append_pair("request_uri", &response.request_uri);
        Ok((url.to_string(), pending))
    }

    async fn begin_avec(&self, reauth: bool) -> Result<(String, PendingLogin), OidcError> {
        let d = self.discovery().await?;
        let pending = PendingLogin {
            state: random_b64(24),
            nonce: random_b64(24),
            verifier: random_b64(48),
        };
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(pending.verifier.as_bytes()));
        let mut url = url::Url::parse(&d.authorization_endpoint)
            .map_err(|e| OidcError::Discovery(e.to_string()))?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.cfg.client_id)
            .append_pair("redirect_uri", &self.cfg.redirect_url)
            .append_pair("scope", "openid profile email")
            .append_pair("state", &pending.state)
            .append_pair("nonce", &pending.nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        if reauth {
            url.query_pairs_mut()
                .append_pair("prompt", "login")
                .append_pair("max_age", "0");
        }
        Ok((url.to_string(), pending))
    }

    pub async fn complete(
        &self,
        code: &str,
        pending: &PendingLogin,
    ) -> Result<Identity, OidcError> {
        self.complete_with_acr(code, pending, None)
            .await
            .map(|(who, _)| who)
    }

    /// Comme `complete`, avec les droits du jeton (claim `deployer_acces`, échéance, jeton de renouvellement).
    pub async fn complete_access(
        &self,
        code: &str,
        pending: &PendingLogin,
    ) -> Result<(Identity, TokenAccess), OidcError> {
        self.complete_with_acr(code, pending, None).await
    }

    /// Renouvelle les droits depuis un jeton de renouvellement : le nouveau jeton d'identité est vérifié comme à la
    /// connexion (hors nonce), son sujet doit être celui de la session, et le claim est relu **dans ce jeton**.
    /// Réseau ou erreur serveur : `Unavailable` (aucun droit prolongé) ; refus du fournisseur : `RefreshRejected`.
    pub async fn refresh_access(
        &self,
        refresh_token: &str,
        expected_subject: &str,
    ) -> Result<TokenAccess, OidcError> {
        // Découverte impossible = Keycloak injoignable : erreur d'indisponibilité (la session n'est pas détruite, les droits ne sont pas prolongés).
        let d = self
            .discovery()
            .await
            .map_err(|e| OidcError::Unavailable(e.to_string()))?
            .clone();
        let mut form = vec![
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", refresh_token.to_string()),
            ("client_id", self.cfg.client_id.clone()),
        ];
        if let Some(sec) = &self.cfg.client_secret {
            form.push(("client_secret", sec.clone()));
        }
        let resp = self
            .http
            .post(&d.token_endpoint)
            .form(&form)
            .send()
            .await
            .map_err(|e| OidcError::Unavailable(e.without_url().to_string()))?;
        let status = resp.status();
        if status.is_server_error() {
            return Err(OidcError::Unavailable(format!("HTTP {}", status.as_u16())));
        }
        if !status.is_success() {
            return Err(OidcError::RefreshRejected(format!(
                "HTTP {}",
                status.as_u16()
            )));
        }
        #[derive(Deserialize)]
        struct Tok {
            id_token: String,
            #[serde(default)]
            refresh_token: Option<String>,
        }
        let tok: Tok = resp
            .json()
            .await
            .map_err(|_| OidcError::Unavailable("réponse illisible".into()))?;
        let jwks: JwkSet = self
            .http
            .get(&d.jwks_uri)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| OidcError::Unavailable(format!("JWKS : {}", e.without_url())))?
            .json()
            .await
            .map_err(|_| OidcError::Unavailable("JWKS illisible".into()))?;
        let claims = decode_verified(&tok.id_token, &jwks, &d.issuer, &self.cfg.client_id)?;
        let mut access = access_from_claims(&claims)?;
        if access.subject != expected_subject {
            return Err(OidcError::Token("sujet différent de la session".into()));
        }
        // Un renouvellement sans nouveau jeton conserve l'ancien ; jamais un jeton d'un autre sujet.
        access.refresh_token = tok
            .refresh_token
            .or_else(|| Some(refresh_token.to_string()));
        Ok(access)
    }

    /// Échange un code de step-up et refuse tout jeton qui ne porte pas exactement l'ACR attendu.
    pub async fn complete_step_up(
        &self,
        code: &str,
        pending: &PendingLogin,
        acr: &str,
    ) -> Result<Identity, OidcError> {
        if acr.is_empty() {
            return Err(OidcError::StepUp("niveau ACR absent".into()));
        }
        self.complete_with_acr(code, pending, Some(acr))
            .await
            .map(|(who, _)| who)
    }

    async fn complete_with_acr(
        &self,
        code: &str,
        pending: &PendingLogin,
        required_acr: Option<&str>,
    ) -> Result<(Identity, TokenAccess), OidcError> {
        let d = self.discovery().await?.clone();
        if required_acr.is_some() && d.issuer != self.cfg.issuer {
            return Err(OidcError::Token("émetteur de découverte inattendu".into()));
        }
        let mut form = vec![
            ("grant_type", "authorization_code".to_string()),
            ("code", code.to_string()),
            ("redirect_uri", self.cfg.redirect_url.clone()),
            ("client_id", self.cfg.client_id.clone()),
            ("code_verifier", pending.verifier.clone()),
        ];
        if let Some(s) = &self.cfg.client_secret {
            form.push(("client_secret", s.clone()));
        }
        #[derive(Deserialize)]
        struct Tok {
            id_token: String,
            #[serde(default)]
            access_token: Option<String>,
            #[serde(default)]
            refresh_token: Option<String>,
        }
        let resp = self
            .http
            .post(&d.token_endpoint)
            .form(&form)
            .send()
            .await
            .map_err(|e| OidcError::Exchange(e.without_url().to_string()))?;
        if !resp.status().is_success() {
            return Err(OidcError::Exchange(format!(
                "HTTP {}",
                resp.status().as_u16()
            )));
        }
        let tok: Tok = resp
            .json()
            .await
            .map_err(|_| OidcError::Exchange("réponse illisible".into()))?;
        let jwks: JwkSet = self
            .http
            .get(&d.jwks_uri)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| OidcError::Token(format!("JWKS : {}", e.without_url())))?
            .json()
            .await
            .map_err(|_| OidcError::Token("JWKS illisible".into()))?;
        let (mut who, mut access) = verify_id_token_full(
            &tok.id_token,
            &jwks,
            &d.issuer,
            &self.cfg.client_id,
            &pending.nonce,
            &self.cfg.groups_claim,
            required_acr,
        )?;
        // Repli : l'avatar peut n'être exposé que par l'endpoint userinfo.
        if who.picture.is_none() {
            if let (Some(url), Some(at)) = (&d.userinfo_endpoint, &tok.access_token) {
                who.picture = self.userinfo_picture(url, at, &who.subject).await;
            }
        }
        access.refresh_token = tok.refresh_token;
        Ok((who, access))
    }

    /// Meilleur effort : une erreur réseau ou une réponse d'un autre sujet donne simplement « pas d'avatar ».
    async fn userinfo_picture(&self, url: &str, token: &str, subject: &str) -> Option<String> {
        let v: serde_json::Value = self
            .http
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .await
            .ok()?;
        if v.get("sub").and_then(|x| x.as_str()) != Some(subject) {
            return None;
        }
        sanitize_picture(v.get("picture").and_then(|x| x.as_str()))
    }
}

/// Vérification pure du jeton d'identité (testable sans réseau).
pub fn verify_id_token(
    token: &str,
    jwks: &JwkSet,
    issuer: &str,
    client_id: &str,
    nonce: &str,
    groups_claim: &str,
) -> Result<Identity, OidcError> {
    verify_id_token_with_acr(token, jwks, issuer, client_id, nonce, groups_claim, None)
}

fn verify_id_token_with_acr(
    token: &str,
    jwks: &JwkSet,
    issuer: &str,
    client_id: &str,
    nonce: &str,
    groups_claim: &str,
    required_acr: Option<&str>,
) -> Result<Identity, OidcError> {
    verify_id_token_full(
        token,
        jwks,
        issuer,
        client_id,
        nonce,
        groups_claim,
        required_acr,
    )
    .map(|(who, _)| who)
}

/// Signature RS256 sur le JWKS, émetteur, audience, expiration : renvoie les revendications vérifiées.
fn decode_verified(
    token: &str,
    jwks: &JwkSet,
    issuer: &str,
    client_id: &str,
) -> Result<serde_json::Value, OidcError> {
    let bad = |m: &str| OidcError::Token(m.to_string());
    let header = jsonwebtoken::decode_header(token).map_err(|_| bad("en-tête illisible"))?;
    if header.alg != Algorithm::RS256 {
        return Err(bad("algorithme non accepté (RS256 attendu)"));
    }
    let kid = header.kid.ok_or_else(|| bad("kid absent"))?;
    let jwk = jwks.find(&kid).ok_or_else(|| bad("clé inconnue"))?;
    let key = DecodingKey::from_jwk(jwk).map_err(|_| bad("clé inutilisable"))?;
    let mut v = Validation::new(Algorithm::RS256);
    v.set_issuer(&[issuer]);
    v.set_audience(&[client_id]);
    v.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    jsonwebtoken::decode::<serde_json::Value>(token, &key, &v)
        .map(|d| d.claims)
        .map_err(|e| OidcError::Token(e.to_string()))
}

fn verify_id_token_full(
    token: &str,
    jwks: &JwkSet,
    issuer: &str,
    client_id: &str,
    nonce: &str,
    groups_claim: &str,
    required_acr: Option<&str>,
) -> Result<(Identity, TokenAccess), OidcError> {
    let claims = decode_verified(token, jwks, issuer, client_id)?;
    if let Some(acr) = required_acr {
        verify_step_up_claims(&claims, client_id, acr)?;
    }
    let who = identity_from_claims(&claims, nonce, groups_claim)?;
    let access = access_from_claims(&claims)?;
    Ok((who, access))
}

/// Droits d'un jeton déjà vérifié : sujet, échéance (obligatoire) et valeur brute du claim `deployer_acces`.
pub fn access_from_claims(c: &serde_json::Value) -> Result<TokenAccess, OidcError> {
    let bad = |m: &str| OidcError::Token(m.to_string());
    Ok(TokenAccess {
        subject: c
            .get("sub")
            .and_then(|x| x.as_str())
            .ok_or_else(|| bad("sub absent"))?
            .to_string(),
        claim: c.get(ACCESS_CLAIM).cloned(),
        expires_at: c
            .get("exp")
            .and_then(|x| x.as_i64())
            .ok_or_else(|| bad("exp absent"))?,
        refresh_token: None,
    })
}

fn verify_step_up_claims(
    claims: &serde_json::Value,
    client_id: &str,
    acr: &str,
) -> Result<(), OidcError> {
    let bad = |m: &str| OidcError::Token(m.to_string());
    if claims.get("acr").and_then(|v| v.as_str()) != Some(acr) {
        return Err(bad("niveau ACR absent ou insuffisant"));
    }
    if claims
        .get("azp")
        .is_some_and(|v| v.as_str() != Some(client_id))
        || (claims
            .get("aud")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.len() > 1)
            && claims.get("azp").and_then(|v| v.as_str()) != Some(client_id))
    {
        return Err(bad("client autorisé incorrect"));
    }
    Ok(())
}

/// Revendications vérifiées → identité (pure, testable).
pub fn identity_from_claims(
    c: &serde_json::Value,
    nonce: &str,
    groups_claim: &str,
) -> Result<Identity, OidcError> {
    let bad = |m: &str| OidcError::Token(m.to_string());
    if c.get("nonce").and_then(|n| n.as_str()) != Some(nonce) {
        return Err(bad("nonce différent"));
    }
    let s = |k: &str| c.get(k).and_then(|x| x.as_str()).map(String::from);
    Ok(Identity {
        subject: s("sub").ok_or_else(|| bad("sub absent"))?,
        name: s("name")
            .or_else(|| s("preferred_username"))
            .unwrap_or_default(),
        email: s("email"),
        picture: sanitize_picture(c.get("picture").and_then(|x| x.as_str())),
        groups: c
            .get(groups_claim)
            .and_then(|g| g.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State, routing::get, Form, Json, Router};
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
    };

    #[test]
    fn rejects_unsigned_and_wrong_algorithm_tokens() {
        let jwks = JwkSet { keys: vec![] };
        // HS256 : refusé avant toute recherche de clé (attaque par confusion d'algorithme).
        let hs = jsonwebtoken::encode(
            &jsonwebtoken::Header::new(Algorithm::HS256),
            &serde_json::json!({"sub":"x","exp": 4102444800u64}),
            &jsonwebtoken::EncodingKey::from_secret(b"s"),
        )
        .unwrap();
        let e = verify_id_token(&hs, &jwks, "https://i", "c", "n", "groups").unwrap_err();
        assert!(e.to_string().contains("RS256"), "{e}");
        assert!(verify_id_token("pas.un.jeton", &jwks, "https://i", "c", "n", "groups").is_err());
    }

    #[test]
    fn pkce_challenge_is_s256_of_verifier() {
        // Exemple de la RFC 7636, annexe B.
        let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn step_up_rejects_wrong_acr_and_authorized_party() {
        let claims = serde_json::json!({"acr": "2", "aud": "deployer"});
        assert!(verify_step_up_claims(&claims, "deployer", "2").is_ok());
        for invalid in [
            serde_json::json!({"aud": "deployer"}),
            serde_json::json!({"acr": "1", "aud": "deployer"}),
            serde_json::json!({"acr": 2, "aud": "deployer"}),
            serde_json::json!({"acr": "2", "aud": "deployer", "azp": "autre"}),
            serde_json::json!({"acr": "2", "aud": ["deployer", "autre"]}),
            serde_json::json!({"acr": "2", "aud": ["deployer", "autre"], "azp": "autre"}),
        ] {
            assert!(
                verify_step_up_claims(&invalid, "deployer", "2").is_err(),
                "{invalid}"
            );
        }
        assert!(verify_step_up_claims(
            &serde_json::json!({"acr": "2", "aud": ["deployer", "autre"], "azp": "deployer"}),
            "deployer",
            "2",
        )
        .is_ok());
    }

    #[tokio::test]
    async fn refresh_with_unreachable_keycloak_is_unavailable_not_rejected() {
        let client = OidcClient::new(OidcConfig {
            issuer: "http://127.0.0.1:1/realms/x".into(),
            client_id: "deployer".into(),
            client_secret: None,
            redirect_url: "http://127.0.0.1/cb".into(),
            groups_claim: "groups".into(),
        });
        let err = client.refresh_access("r", "sujet").await.unwrap_err();
        assert!(matches!(err, OidcError::Unavailable(_)), "{err:?}");
    }

    #[tokio::test]
    async fn step_up_pushes_essential_acr_and_pkce_without_exposing_parameters() {
        #[derive(Clone)]
        struct Mock {
            issuer: String,
            received: Arc<Mutex<Option<HashMap<String, String>>>>,
        }
        async fn discovery(State(mock): State<Mock>) -> Json<serde_json::Value> {
            Json(serde_json::json!({
                "issuer": mock.issuer,
                "authorization_endpoint": format!("{}/auth", mock.issuer),
                "token_endpoint": format!("{}/token", mock.issuer),
                "jwks_uri": format!("{}/jwks", mock.issuer),
                "pushed_authorization_request_endpoint": format!("{}/par", mock.issuer),
            }))
        }
        async fn par(
            State(mock): State<Mock>,
            Form(form): Form<HashMap<String, String>>,
        ) -> Json<serde_json::Value> {
            *mock.received.lock().unwrap() = Some(form);
            Json(serde_json::json!({"request_uri": "urn:request:test", "expires_in": 60}))
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let received = Arc::new(Mutex::new(None));
        let app = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/par", axum::routing::post(par))
            .with_state(Mock {
                issuer: issuer.clone(),
                received: received.clone(),
            });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = OidcClient::new(OidcConfig {
            issuer,
            client_id: "deployer".into(),
            client_secret: Some("secret-test".into()),
            redirect_url: "https://deployer.example/auth/callback".into(),
            groups_claim: "groups".into(),
        });
        let (url, pending) = client.begin_step_up("2").await.unwrap();
        let form = received.lock().unwrap().take().unwrap();
        assert_eq!(form["client_secret"], "secret-test");
        assert_eq!(form["state"], pending.state);
        assert_eq!(form["nonce"], pending.nonce);
        assert_eq!(form["code_challenge_method"], "S256");
        assert_eq!(
            form["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(pending.verifier.as_bytes()))
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&form["claims"]).unwrap(),
            serde_json::json!({"id_token": {"acr": {"essential": true, "values": ["2"]}}})
        );
        let url = url::Url::parse(&url).unwrap();
        let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(query.len(), 2);
        assert_eq!(query["client_id"], "deployer");
        assert_eq!(query["request_uri"], "urn:request:test");
        server.abort();
    }

    #[tokio::test]
    async fn step_up_rejects_missing_par_and_insecure_endpoint() {
        let client = OidcClient::new(OidcConfig {
            issuer: "https://issuer.example".into(),
            client_id: "deployer".into(),
            client_secret: None,
            redirect_url: "https://deployer.example/auth/callback".into(),
            groups_claim: "groups".into(),
        });
        assert!(client
            .discovery
            .set(Discovery {
                issuer: "https://issuer.example".into(),
                authorization_endpoint: "https://issuer.example/auth".into(),
                token_endpoint: "https://issuer.example/token".into(),
                jwks_uri: "https://issuer.example/jwks".into(),
                userinfo_endpoint: None,
                pushed_authorization_request_endpoint: None,
            })
            .is_ok());
        assert!(client
            .begin_step_up("2")
            .await
            .unwrap_err()
            .to_string()
            .contains("PAR absent"));

        let client = OidcClient::new(client.cfg.clone());
        assert!(client
            .discovery
            .set(Discovery {
                issuer: "https://issuer.example".into(),
                authorization_endpoint: "https://issuer.example/auth".into(),
                token_endpoint: "https://issuer.example/token".into(),
                jwks_uri: "https://issuer.example/jwks".into(),
                userinfo_endpoint: None,
                pushed_authorization_request_endpoint: Some("http://issuer.example/par".into()),
            })
            .is_ok());
        assert!(client
            .begin_step_up("2")
            .await
            .unwrap_err()
            .to_string()
            .contains("non HTTPS"));
    }

    #[test]
    fn the_picture_claim_is_kept_only_when_https() {
        let claims = |pic: serde_json::Value| {
            identity_from_claims(
                &serde_json::json!({"sub":"s","nonce":"n","name":"Ada","picture":pic}),
                "n",
                "groups",
            )
            .unwrap()
        };
        assert_eq!(
            claims("https://kc.eu/a.png".into()).picture.as_deref(),
            Some("https://kc.eu/a.png")
        );
        assert_eq!(claims("javascript:alert(1)".into()).picture, None);
        assert_eq!(claims(serde_json::Value::Null).picture, None);
        let sans = identity_from_claims(&serde_json::json!({"sub":"s","nonce":"n"}), "n", "groups")
            .unwrap();
        assert_eq!(sans.picture, None);
        assert!(
            identity_from_claims(&serde_json::json!({"sub":"s","nonce":"x"}), "n", "groups")
                .is_err()
        );
    }
}

#[cfg(test)]
mod access_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn access_comes_from_verified_claims_with_mandatory_expiry() {
        let a = access_from_claims(
            &json!({"sub":"u","exp":1900000000,"deployer_acces":{"version":1,"groupes":[]}}),
        )
        .unwrap();
        assert_eq!(a.subject, "u");
        assert_eq!(a.expires_at, 1900000000);
        assert!(a.claim.is_some());
        // claim absent : conservé comme absent (le domaine n'accordera rien)
        assert!(access_from_claims(&json!({"sub":"u","exp":1}))
            .unwrap()
            .claim
            .is_none());
        // pas d'échéance ou de sujet : refus, jamais de durée par défaut
        assert!(access_from_claims(&json!({"sub":"u"})).is_err());
        assert!(access_from_claims(&json!({"exp":1})).is_err());
        assert!(access_from_claims(&json!({"sub":"u","exp":"x"})).is_err());
    }
}
