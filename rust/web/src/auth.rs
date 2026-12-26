//! Sessions côté serveur (cookie opaque) et mode d'authentification.

use deployer_adapters::oidc::{OidcClient, PendingLogin};
use deployer_domain::{Identity, Role};
use rand::RngCore;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const COOKIE: &str = "deployer_session";
const SESSION_TTL: Duration = Duration::from_secs(8 * 3600);
const LOGIN_TTL: Duration = Duration::from_secs(600);

pub enum AuthMode {
    Oidc(Arc<OidcClient>),
    /// Développement local seulement : identité fixe.
    Dev(Identity),
}

#[derive(Clone)]
pub struct Session {
    pub identity: Identity,
    pub role: Option<Role>,
}

#[derive(Default)]
pub struct Sessions {
    sessions: Mutex<HashMap<String, (Session, Instant)>>,
    pending: Mutex<HashMap<String, (PendingLogin, Instant)>>,
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Sessions {
    pub fn remember_login(&self, p: PendingLogin) {
        let mut m = self.pending.lock().unwrap();
        m.retain(|_, (_, t)| t.elapsed() < LOGIN_TTL);
        m.insert(p.state.clone(), (p, Instant::now()));
    }

    /// Consomme l'état attendu (usage unique) : protège contre le rejeu et le CSRF de connexion.
    pub fn take_login(&self, state: &str) -> Option<PendingLogin> {
        let (p, t) = self.pending.lock().unwrap().remove(state)?;
        (t.elapsed() < LOGIN_TTL).then_some(p)
    }

    pub fn create(&self, s: Session) -> String {
        let id = random_token();
        let mut m = self.sessions.lock().unwrap();
        m.retain(|_, (_, t)| t.elapsed() < SESSION_TTL);
        m.insert(id.clone(), (s, Instant::now()));
        id
    }

    pub fn get(&self, id: &str) -> Option<Session> {
        let m = self.sessions.lock().unwrap();
        m.get(id)
            .filter(|(_, t)| t.elapsed() < SESSION_TTL)
            .map(|(s, _)| s.clone())
    }

    /// Âge de la session = temps écoulé depuis la connexion (une session n'est jamais prolongée : se reconnecter en crée une nouvelle).
    pub fn age(&self, id: &str) -> Option<Duration> {
        self.sessions
            .lock()
            .unwrap()
            .get(id)
            .map(|(_, t)| t.elapsed())
    }

    pub fn destroy(&self, id: &str) {
        self.sessions.lock().unwrap().remove(id);
    }
}

pub fn cookie_value(header: Option<&str>, name: &str) -> Option<String> {
    header?
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_parsing() {
        assert_eq!(
            cookie_value(Some("a=1; deployer_session=abc; b=2"), COOKIE).as_deref(),
            Some("abc")
        );
        assert_eq!(cookie_value(Some("a=1"), COOKIE), None);
        assert_eq!(cookie_value(None, COOKIE), None);
    }

    #[test]
    fn login_state_is_single_use() {
        let s = Sessions::default();
        s.remember_login(PendingLogin {
            state: "st".into(),
            nonce: "n".into(),
            verifier: "v".into(),
        });
        assert!(s.take_login("st").is_some());
        assert!(s.take_login("st").is_none());
    }
}
