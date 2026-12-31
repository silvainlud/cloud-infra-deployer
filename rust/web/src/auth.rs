//! Sessions côté serveur (cookie opaque) et mode d'authentification.

use deployer_adapters::oidc::{OidcClient, PendingLogin};
use deployer_domain::{Identity, Role};
use rand::RngCore;
use serde_json::Value;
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

/// Modèle de droits appliqué. `Historique` : rôle unique viewer/operator (jusqu'à la bascule, voir DROITS-PERIMETRES.md §8) ;
/// `Perimetres` : permissions par périmètre lues dans le claim `deployer_acces`. Sans droits lus, rien n'est accordé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AccessModel {
    #[default]
    Historique,
    Perimetres,
}

/// Droits d'une session en modèle `Perimetres` : instantané, sujet, jeton de renouvellement et problèmes de lecture du claim.
#[derive(Clone)]
pub struct SessionAccess {
    pub grants: deployer_domain::access::AccessGrants,
    pub subject: String,
    pub refresh_token: Option<String>,
    /// Messages sans valeur sensible, réservés aux journaux d'administration.
    pub issues: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Sessions {
    model: AccessModel,
    access: Arc<Mutex<HashMap<String, SessionAccess>>>,
    refresh_lock: Arc<tokio::sync::Mutex<()>>,
    sessions: Arc<Mutex<HashMap<String, (Session, Instant)>>>,
    pending: Arc<Mutex<HashMap<String, (PendingLogin, Instant)>>>,
    step_up: Arc<Mutex<HashMap<String, StepUpIntent>>>,
    diagnostic: Arc<Mutex<HashMap<String, DiagnosticIntent>>>,
    diagnostic_config: Option<Arc<DiagnosticConfig>>,
}

pub struct DiagnosticConfig {
    pub acr: String,
    pub ttl: Duration,
}

enum DiagnosticStatus {
    Pending(PendingLogin),
    Checking,
    Finished(bool),
}

struct DiagnosticIntent {
    session_id: String,
    subject: String,
    started: Instant,
    status: DiagnosticStatus,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StepUpAction {
    pub pipeline: String,
    pub params: Value,
    /// État métier qui doit encore correspondre lors de l'admission.
    pub snapshot: Value,
}

enum StepUpStatus {
    Pending(PendingLogin),
    Checking,
    Ready,
}

struct StepUpIntent {
    session_id: String,
    subject: String,
    action: StepUpAction,
    started: Instant,
    ttl: Duration,
    status: StepUpStatus,
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Sessions {
    pub fn with_model(mut self, model: AccessModel) -> Self {
        self.model = model;
        self
    }

    pub(crate) fn refresh_lock(&self) -> &tokio::sync::Mutex<()> {
        &self.refresh_lock
    }

    pub fn model(&self) -> AccessModel {
        self.model
    }

    /// Droits de la session (modèle `Perimetres`) ; remplace l'instantané précédent, jamais fusionné avec lui.
    pub fn set_access(&self, session_id: &str, access: SessionAccess) {
        if self.sessions.lock().unwrap().contains_key(session_id) {
            self.access
                .lock()
                .unwrap()
                .insert(session_id.to_string(), access);
        }
    }

    pub fn access_of(&self, session_id: &str) -> Option<SessionAccess> {
        self.access.lock().unwrap().get(session_id).cloned()
    }

    pub fn with_diagnostic(acr: String, ttl: Duration) -> Self {
        Self {
            diagnostic_config: Some(Arc::new(DiagnosticConfig { acr, ttl })),
            ..Self::default()
        }
    }

    pub fn diagnostic_config(&self) -> Option<&DiagnosticConfig> {
        self.diagnostic_config.as_deref()
    }

    pub fn begin_diagnostic(&self, session_id: &str, pending: PendingLogin) -> Option<String> {
        let config = self.diagnostic_config.as_ref()?;
        let sessions = self.sessions.lock().unwrap();
        let (session, _) = sessions
            .get(session_id)
            .filter(|(_, started)| started.elapsed() < SESSION_TTL)?;
        let mut diagnostics = self.diagnostic.lock().unwrap();
        diagnostics.retain(|_, d| d.started.elapsed() < config.ttl);
        if diagnostics
            .values()
            .filter(|d| d.session_id == session_id)
            .count()
            >= 10
        {
            return None;
        }
        let id = random_token();
        diagnostics.insert(
            id.clone(),
            DiagnosticIntent {
                session_id: session_id.into(),
                subject: session.identity.subject.clone(),
                started: Instant::now(),
                status: DiagnosticStatus::Pending(pending),
            },
        );
        Some(id)
    }

    pub fn take_diagnostic_login(
        &self,
        session_id: &str,
        state: &str,
    ) -> Option<(String, PendingLogin)> {
        let config = self.diagnostic_config.as_ref()?;
        let sessions = self.sessions.lock().unwrap();
        let (session, _) = sessions
            .get(session_id)
            .filter(|(_, t)| t.elapsed() < SESSION_TTL)?;
        let mut diagnostics = self.diagnostic.lock().unwrap();
        let (id, intent) = diagnostics.iter_mut().find(|(_, d)| {
            d.session_id == session_id
                && d.subject == session.identity.subject
                && d.started.elapsed() < config.ttl
                && matches!(&d.status, DiagnosticStatus::Pending(p) if p.state == state)
        })?;
        match std::mem::replace(&mut intent.status, DiagnosticStatus::Checking) {
            DiagnosticStatus::Pending(p) => Some((id.clone(), p)),
            _ => None,
        }
    }

    pub fn finish_diagnostic(&self, session_id: &str, id: &str, subject: Option<&str>) -> bool {
        let Some(config) = &self.diagnostic_config else {
            return false;
        };
        let sessions = self.sessions.lock().unwrap();
        let Some((session, _)) = sessions
            .get(session_id)
            .filter(|(_, t)| t.elapsed() < SESSION_TTL)
        else {
            return false;
        };
        let mut diagnostics = self.diagnostic.lock().unwrap();
        let Some(intent) = diagnostics.get_mut(id) else {
            return false;
        };
        if intent.session_id != session_id
            || intent.subject != session.identity.subject
            || intent.started.elapsed() >= config.ttl
            || !matches!(intent.status, DiagnosticStatus::Checking)
        {
            return false;
        }
        intent.status = DiagnosticStatus::Finished(subject == Some(intent.subject.as_str()));
        true
    }

    pub fn take_diagnostic_result(&self, session_id: &str, id: &str) -> Option<bool> {
        let config = self.diagnostic_config.as_ref()?;
        let sessions = self.sessions.lock().unwrap();
        let (session, _) = sessions
            .get(session_id)
            .filter(|(_, t)| t.elapsed() < SESSION_TTL)?;
        let mut diagnostics = self.diagnostic.lock().unwrap();
        let intent = diagnostics.get(id)?;
        if intent.session_id != session_id
            || intent.subject != session.identity.subject
            || intent.started.elapsed() >= config.ttl
        {
            return None;
        }
        let DiagnosticStatus::Finished(result) = intent.status else {
            return None;
        };
        diagnostics.remove(id);
        Some(result)
    }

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
        self.access.lock().unwrap().retain(|k, _| m.contains_key(k));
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
        let mut sessions = self.sessions.lock().unwrap();
        sessions.remove(id);
        self.access.lock().unwrap().remove(id);
        self.step_up
            .lock()
            .unwrap()
            .retain(|_, intent| intent.session_id != id);
        self.diagnostic
            .lock()
            .unwrap()
            .retain(|_, intent| intent.session_id != id);
    }

    /// Crée une intention liée à la session et à la demande OIDC ; aucune preuve n'est encore accordée.
    pub fn begin_step_up(
        &self,
        session_id: &str,
        action: StepUpAction,
        pending: PendingLogin,
        ttl: Duration,
    ) -> Option<String> {
        let sessions = self.sessions.lock().unwrap();
        let (session, _) = sessions
            .get(session_id)
            .filter(|(_, started)| started.elapsed() < SESSION_TTL)?;
        if ttl.is_zero() {
            return None;
        }
        let mut intents = self.step_up.lock().unwrap();
        intents.retain(|_, intent| intent.started.elapsed() < intent.ttl);
        // Évite qu'une session multiplie indéfiniment les intentions en attente.
        if intents
            .values()
            .filter(|i| i.session_id == session_id)
            .count()
            >= 10
        {
            return None;
        }
        let id = random_token();
        intents.insert(
            id.clone(),
            StepUpIntent {
                session_id: session_id.into(),
                subject: session.identity.subject.clone(),
                action,
                started: Instant::now(),
                ttl,
                status: StepUpStatus::Pending(pending),
            },
        );
        Some(id)
    }

    /// Consomme l'état OIDC avant l'échange réseau et interdit les retours simultanés.
    pub fn take_step_up_login(
        &self,
        session_id: &str,
        state: &str,
    ) -> Option<(String, PendingLogin)> {
        let sessions = self.sessions.lock().unwrap();
        let (session, _) = sessions
            .get(session_id)
            .filter(|(_, started)| started.elapsed() < SESSION_TTL)?;
        let mut intents = self.step_up.lock().unwrap();
        let (id, intent) = intents.iter_mut().find(|(_, i)| {
            i.session_id == session_id
                && i.subject == session.identity.subject
                && i.started.elapsed() < i.ttl
                && matches!(&i.status, StepUpStatus::Pending(p) if p.state == state)
        })?;
        match std::mem::replace(&mut intent.status, StepUpStatus::Checking) {
            StepUpStatus::Pending(p) => Some((id.clone(), p)),
            _ => None,
        }
    }

    /// Le sujet vérifié doit rester celui de la session existante ; ne crée jamais une nouvelle session.
    pub fn finish_step_up(&self, session_id: &str, id: &str, subject: &str) -> bool {
        let sessions = self.sessions.lock().unwrap();
        let Some((session, _)) = sessions
            .get(session_id)
            .filter(|(_, started)| started.elapsed() < SESSION_TTL)
        else {
            return false;
        };
        let mut intents = self.step_up.lock().unwrap();
        let Some(intent) = intents.get_mut(id) else {
            return false;
        };
        if intent.session_id != session_id || !matches!(intent.status, StepUpStatus::Checking) {
            return false;
        }
        if intent.subject != subject
            || session.identity.subject != subject
            || intent.started.elapsed() >= intent.ttl
        {
            intents.remove(id);
            return false;
        }
        intent.status = StepUpStatus::Ready;
        true
    }

    /// Échec ou annulation du retour OIDC : l'intention ne peut plus être validée.
    pub fn reject_step_up(&self, session_id: &str, id: &str) -> bool {
        let sessions = self.sessions.lock().unwrap();
        let Some((session, _)) = sessions
            .get(session_id)
            .filter(|(_, started)| started.elapsed() < SESSION_TTL)
        else {
            return false;
        };
        let mut intents = self.step_up.lock().unwrap();
        let Some(intent) = intents.get(id) else {
            return false;
        };
        if intent.session_id != session_id
            || intent.subject != session.identity.subject
            || !matches!(intent.status, StepUpStatus::Checking)
        {
            return false;
        }
        intents.remove(id);
        true
    }

    pub fn step_up_action(&self, session_id: &str, id: &str) -> Option<StepUpAction> {
        let sessions = self.sessions.lock().unwrap();
        let (session, _) = sessions
            .get(session_id)
            .filter(|(_, started)| started.elapsed() < SESSION_TTL)?;
        let intents = self.step_up.lock().unwrap();
        let intent = intents.get(id)?;
        (intent.session_id == session_id
            && intent.subject == session.identity.subject
            && intent.started.elapsed() < intent.ttl
            && matches!(intent.status, StepUpStatus::Ready))
        .then(|| intent.action.clone())
    }

    /// Compare et consomme l'intention sous le même verrou ; une autre action ne peut pas employer cette preuve.
    pub fn consume_step_up_for(
        &self,
        session_id: &str,
        id: &str,
        expected: &StepUpAction,
    ) -> Option<StepUpAction> {
        let sessions = self.sessions.lock().unwrap();
        let (session, _) = sessions
            .get(session_id)
            .filter(|(_, started)| started.elapsed() < SESSION_TTL)?;
        let mut intents = self.step_up.lock().unwrap();
        let intent = intents.get(id)?;
        if intent.session_id != session_id
            || intent.subject != session.identity.subject
            || intent.started.elapsed() >= intent.ttl
            || !matches!(intent.status, StepUpStatus::Ready)
            || &intent.action != expected
        {
            return None;
        }
        intents.remove(id).map(|i| i.action)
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
    use serde_json::json;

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

    fn identity(subject: &str) -> Session {
        Session {
            identity: Identity {
                subject: subject.into(),
                name: subject.into(),
                email: None,
                picture: None,
                groups: vec![],
            },
            role: Some(Role::Operator),
        }
    }

    fn pending(state: &str) -> PendingLogin {
        PendingLogin {
            state: state.into(),
            nonce: "nonce".into(),
            verifier: "verifier".into(),
        }
    }

    fn action() -> StepUpAction {
        StepUpAction {
            pipeline: "cluster-redemarrage".into(),
            params: json!({"cluster": "test"}),
            snapshot: json!({"version": 1}),
        }
    }

    #[test]
    fn step_up_is_bound_to_session_identity_and_single_use() {
        let sessions = Sessions::default();
        let alice = sessions.create(identity("alice"));
        let another_session = sessions.create(identity("alice"));
        let id = sessions
            .begin_step_up(&alice, action(), pending("state"), Duration::from_secs(60))
            .unwrap();
        assert!(sessions.step_up_action(&alice, &id).is_none());
        assert!(sessions
            .take_step_up_login(&another_session, "state")
            .is_none());
        assert!(sessions.take_step_up_login(&alice, "wrong").is_none());
        assert!(sessions.take_step_up_login(&alice, "state").is_some());
        assert!(sessions.take_step_up_login(&alice, "state").is_none());
        assert!(!sessions.finish_step_up(&another_session, &id, "alice"));
        assert!(sessions.finish_step_up(&alice, &id, "alice"));
        assert!(!sessions.finish_step_up(&alice, &id, "alice"));
        assert!(sessions
            .consume_step_up_for(&another_session, &id, &action())
            .is_none());
        assert_eq!(
            sessions.step_up_action(&alice, &id).unwrap().params,
            action().params
        );
        assert!(sessions
            .consume_step_up_for(&alice, &id, &action())
            .is_some());
        assert!(sessions
            .consume_step_up_for(&alice, &id, &action())
            .is_none());
    }

    #[test]
    fn step_up_erreur_ou_changement_de_sujet_est_definitif() {
        let sessions = Sessions::default();
        let alice = sessions.create(identity("alice"));
        let autre = sessions.create(identity("alice"));
        let id = sessions
            .begin_step_up(
                &alice,
                action(),
                pending("different"),
                Duration::from_secs(60),
            )
            .unwrap();
        assert!(sessions.take_step_up_login(&alice, "different").is_some());
        assert!(!sessions.finish_step_up(&alice, &id, "bob"));
        assert!(!sessions.finish_step_up(&alice, &id, "alice"));
        assert!(sessions
            .consume_step_up_for(&alice, &id, &action())
            .is_none());

        let id = sessions
            .begin_step_up(&alice, action(), pending("annule"), Duration::from_secs(60))
            .unwrap();
        assert!(!sessions.reject_step_up(&alice, &id));
        assert!(sessions.take_step_up_login(&alice, "annule").is_some());
        assert!(!sessions.reject_step_up(&autre, &id));
        assert!(sessions.reject_step_up(&alice, &id));
        assert!(!sessions.reject_step_up(&alice, &id));
        assert!(!sessions.finish_step_up(&alice, &id, "alice"));
    }

    #[test]
    fn step_up_est_consomme_uniquement_pour_l_action_exacte() {
        let sessions = Sessions::default();
        let alice = sessions.create(identity("alice"));
        let initiale = action();
        let id = sessions
            .begin_step_up(
                &alice,
                initiale.clone(),
                pending("etat"),
                Duration::from_secs(60),
            )
            .unwrap();
        assert!(sessions.take_step_up_login(&alice, "etat").is_some());
        assert!(sessions.finish_step_up(&alice, &id, "alice"));
        let mut autre = initiale.clone();
        autre.pipeline = "keycloak-application".into();
        assert!(sessions.consume_step_up_for(&alice, &id, &autre).is_none());
        autre = initiale.clone();
        autre.params["cluster"] = json!("autre");
        assert!(sessions.consume_step_up_for(&alice, &id, &autre).is_none());
        autre = initiale.clone();
        autre.snapshot["version"] = json!(2);
        assert!(sessions.consume_step_up_for(&alice, &id, &autre).is_none());
        assert_eq!(
            sessions.consume_step_up_for(&alice, &id, &initiale),
            Some(initiale.clone())
        );
        assert!(sessions
            .consume_step_up_for(&alice, &id, &initiale)
            .is_none());
    }

    #[test]
    fn step_up_expires_and_is_invalidated_by_logout() {
        let sessions = Sessions::default();
        let alice = sessions.create(identity("alice"));
        assert!(sessions
            .begin_step_up(&alice, action(), pending("0"), Duration::ZERO)
            .is_none());
        let id = sessions
            .begin_step_up(&alice, action(), pending("1"), Duration::from_secs(60))
            .unwrap();
        assert!(sessions.take_step_up_login(&alice, "1").is_some());
        assert!(sessions.finish_step_up(&alice, &id, "alice"));
        sessions.destroy(&alice);
        assert!(sessions.step_up_action(&alice, &id).is_none());
        assert!(sessions
            .consume_step_up_for(&alice, &id, &action())
            .is_none());
    }

    #[test]
    fn expired_intents_cannot_be_approved_or_consumed_and_are_cleaned_up() {
        let sessions = Sessions::default();
        let alice = sessions.create(identity("alice"));
        let id = sessions
            .begin_step_up(
                &alice,
                action(),
                pending("expired"),
                Duration::from_secs(60),
            )
            .unwrap();
        sessions.step_up.lock().unwrap().get_mut(&id).unwrap().ttl = Duration::ZERO;
        assert!(sessions.take_step_up_login(&alice, "expired").is_none());
        assert!(!sessions.finish_step_up(&alice, &id, "alice"));
        assert!(sessions
            .consume_step_up_for(&alice, &id, &action())
            .is_none());
        sessions
            .begin_step_up(&alice, action(), pending("new"), Duration::from_secs(60))
            .unwrap();
        assert!(!sessions.step_up.lock().unwrap().contains_key(&id));
    }

    #[test]
    fn step_up_intents_are_limited_per_session() {
        let sessions = Sessions::default();
        let alice = sessions.create(identity("alice"));
        let bob = sessions.create(identity("bob"));
        for i in 0..10 {
            assert!(sessions
                .begin_step_up(
                    &alice,
                    action(),
                    pending(&i.to_string()),
                    Duration::from_secs(60)
                )
                .is_some());
        }
        assert!(sessions
            .begin_step_up(&alice, action(), pending("extra"), Duration::from_secs(60))
            .is_none());
        assert!(sessions
            .begin_step_up(&bob, action(), pending("bob"), Duration::from_secs(60))
            .is_some());
    }

    #[test]
    fn concurrent_consumption_succeeds_once() {
        let sessions = Arc::new(Sessions::default());
        let alice = sessions.create(identity("alice"));
        let id = sessions
            .begin_step_up(&alice, action(), pending("1"), Duration::from_secs(60))
            .unwrap();
        assert!(sessions.take_step_up_login(&alice, "1").is_some());
        assert!(sessions.finish_step_up(&alice, &id, "alice"));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let sessions = sessions.clone();
                let alice = alice.clone();
                let id = id.clone();
                std::thread::spawn(move || {
                    sessions
                        .consume_step_up_for(&alice, &id, &action())
                        .is_some()
                })
            })
            .collect();
        assert_eq!(
            threads
                .into_iter()
                .map(|t| t.join().unwrap())
                .filter(|success| *success)
                .count(),
            1
        );
    }

    #[test]
    fn diagnostic_est_isole_de_la_session_et_consomme_une_seule_fois() {
        let sessions = Sessions::with_diagnostic("2".into(), Duration::from_secs(60));
        let alice = sessions.create(identity("alice"));
        let autre = sessions.create(identity("alice"));
        let id = sessions.begin_diagnostic(&alice, pending("state")).unwrap();
        assert!(sessions.take_diagnostic_login(&autre, "state").is_none());
        assert!(sessions.take_diagnostic_login(&alice, "state").is_some());
        assert!(sessions.take_diagnostic_login(&alice, "state").is_none());
        assert!(!sessions.finish_diagnostic(&autre, &id, Some("alice")));
        assert!(sessions.finish_diagnostic(&alice, &id, Some("bob")));
        assert_eq!(sessions.take_diagnostic_result(&autre, &id), None);
        assert_eq!(sessions.take_diagnostic_result(&alice, &id), Some(false));
        assert_eq!(sessions.take_diagnostic_result(&alice, &id), None);

        let id = sessions.begin_diagnostic(&alice, pending("ok")).unwrap();
        sessions.take_diagnostic_login(&alice, "ok").unwrap();
        assert!(sessions.finish_diagnostic(&alice, &id, Some("alice")));
        assert_eq!(sessions.take_diagnostic_result(&alice, &id), Some(true));
        let id = sessions
            .begin_diagnostic(&alice, pending("logout"))
            .unwrap();
        sessions.destroy(&alice);
        assert!(sessions.take_diagnostic_login(&alice, "logout").is_none());
        assert_eq!(sessions.take_diagnostic_result(&alice, &id), None);
    }

    #[test]
    fn diagnostic_expire_et_limite_le_nombre_de_demandes() {
        let sessions = Sessions::with_diagnostic("2".into(), Duration::from_secs(60));
        let alice = sessions.create(identity("alice"));
        let id = sessions
            .begin_diagnostic(&alice, pending("expire"))
            .unwrap();
        sessions
            .diagnostic
            .lock()
            .unwrap()
            .get_mut(&id)
            .unwrap()
            .started = Instant::now() - Duration::from_secs(60);
        assert!(sessions.take_diagnostic_login(&alice, "expire").is_none());
        for i in 0..10 {
            assert!(sessions
                .begin_diagnostic(&alice, pending(&i.to_string()))
                .is_some());
        }
        assert!(sessions
            .begin_diagnostic(&alice, pending("extra"))
            .is_none());
    }
}
