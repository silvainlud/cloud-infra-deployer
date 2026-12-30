use super::ports::*;
use crate::ports::Clock;
use chrono::Duration;
use deployer_domain::deploy::Resource;
use deployer_domain::deploy::{
    self, apply_coolify_state, Claims, DeployState, DeployStatus, Observation, RateLimiter, Record,
    ResourcesConfig,
};
use deployer_domain::Level;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Échec d'un cas d'usage ; la couche HTTP en tire statut, code et message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployError {
    /// 401 `jeton_invalide`.
    InvalidToken,
    /// 503 `service_indisponible`.
    KeysUnavailable,
    /// 400 `requete_invalide`.
    BadRequest,
    /// 403 `non_autorise`.
    Forbidden,
    /// 429 `trop_de_requetes`, avec `Retry-After`.
    RateLimited(u32),
    /// 422 `valeur_refusee`.
    ValueRejected(String),
    /// 409 `conflit`.
    Conflict(String),
    /// 404 `introuvable`.
    NotFound,
    /// 409 `deja_en_cours` : un déploiement tient déjà le verrou de la ressource ; `run_id` est la tâche détentrice (vide si inconnue).
    Locked { message: String, run_id: String },
    /// 502 `coolify_indisponible`.
    CoolifyUnavailable(String),
}

#[derive(Debug, Clone)]
pub struct ServiceOptions {
    /// Limites par minute.
    pub rate_per_repository: usize,
    pub rate_per_resource: usize,
    /// Durée après la fin du déploiement Coolify au-delà de laquelle `running:starting` / `running:unknown` vaut succès.
    pub grace: Duration,
}

impl Default for ServiceOptions {
    fn default() -> Self {
        Self {
            rate_per_repository: 20,
            rate_per_resource: 10,
            grace: Duration::seconds(30),
        }
    }
}

pub struct ServiceParts {
    pub config: Arc<ResourcesConfig>,
    pub verifier: Arc<dyn TokenVerifier>,
    /// Un client par nom de serveur du fichier.
    pub coolify: HashMap<String, Arc<dyn CoolifyDeployer>>,
    pub clock: Arc<dyn Clock>,
    pub state_store: Arc<dyn DeployStateStore>,
    pub journal: Arc<dyn Journal>,
    pub options: ServiceOptions,
}

/// Réponse d'une création : `replay` = rejeu idempotent (200) ; sinon 202.
#[derive(Debug, Clone)]
pub struct Created {
    pub replay: bool,
    pub json: String,
}

/// Vue renvoyée par `GET /v1/deployments/{id}`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DeploymentView {
    pub id: String,
    pub ressource: String,
    pub statut: DeployStatus,
    pub sante: String,
    pub etat_coolify: String,
    pub commit: String,
    pub duree_s: i64,
    pub url_coolify: String,
    pub erreur: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rollback_id: String,
}

#[derive(Serialize)]
struct InitialView<'a> {
    id: &'a str,
    statut: DeployStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    ancienne_valeur: Option<&'a str>,
    deploiement_coolify: &'a str,
    url_coolify: &'a str,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Demand {
    #[serde(default)]
    pub(crate) ressource: String,
    pub(crate) valeur: Option<String>,
    #[serde(default)]
    pub(crate) cle_idempotence: String,
    #[serde(default)]
    pub(crate) rollback: bool,
}

const MAX_BODY: usize = 8 << 10;

fn valid_key(k: &str) -> bool {
    (1..=128).contains(&k.len())
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

fn hash(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(format!("{}:{}", p.len(), p));
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn new_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 12];
    rand::rngs::OsRng.fill_bytes(&mut b);
    format!(
        "dep_{}",
        b.iter().map(|x| format!("{x:02x}")).collect::<String>()
    )
}

pub struct DeploymentService {
    p: ServiceParts,
    state: Mutex<DeployState>,
    limiter: Mutex<RateLimiter>,
    identity: Option<SelfIdentity>,
}

impl DeploymentService {
    /// Refuse de démarrer si un serveur utilisé n'a pas de client Coolify ou si l'état persistant est illisible.
    pub fn new(p: ServiceParts) -> Result<Self, String> {
        for name in p.config.servers.keys() {
            if p.config.server_in_use(name) && !p.coolify.contains_key(name) {
                return Err(format!("client Coolify manquant pour le serveur {name}"));
            }
        }
        let now = p.clock.now();
        let state = match p.state_store.load()? {
            Some(text) => DeployState::from_json(&text, now)
                .map_err(|e| format!("fichier d'état illisible: {e}"))?,
            None => DeployState::default(),
        };
        Ok(Self {
            p,
            state: Mutex::new(state),
            limiter: Mutex::new(RateLimiter::default()),
            identity: None,
        })
    }

    /// Dit au service quelle est sa propre ressource Coolify : un déploiement de cette ressource arrête ce processus, il pose donc un
    /// point de reprise avant de se déclencher (voir [`Checkpoint`]) et se conclut au démarrage suivant (`follow_after_restart`).
    pub fn with_identity(mut self, identity: SelfIdentity) -> Self {
        self.identity = Some(identity);
        self
    }

    pub fn identity(&self) -> Option<&SelfIdentity> {
        self.identity.as_ref()
    }

    /// La ressource est celle qui porte ce service : la déployer arrête ce processus.
    pub fn is_self(&self, res: &Resource) -> bool {
        self.identity.as_ref().is_some_and(|i| i.is(&res.uuid))
    }

    pub fn config(&self) -> &ResourcesConfig {
        &self.p.config
    }

    /// Journal d'audit, partagé avec les autres volets de la gateway (sauvegardes, Traefik, crons).
    pub fn journal(&self) -> &Arc<dyn Journal> {
        &self.p.journal
    }

    /// Limitation de débit des volets de la gateway (Traefik, crons) : par dépôt et par volet. `Err(secondes)` = réessayer plus tard.
    pub fn rate_limit(&self, repository: &str, scope: &str) -> Result<(), u32> {
        self.limiter.lock().unwrap().check(
            self.p.clock.now(),
            &format!("depot:{repository}"),
            self.p.options.rate_per_repository,
            &format!("ressource:{scope}"),
            self.p.options.rate_per_resource,
        )
    }

    // ---- journal et persistance ----

    /// `subject` = (alias, variable) ; `outcome` = (décision, code HTTP).
    fn audit(
        &self,
        m: &RequestMeta,
        cl: Option<&Claims>,
        subject: (&str, &str),
        outcome: (&'static str, u16),
        detail: &str,
        extra: Vec<(&'static str, String)>,
    ) {
        self.p.journal.audit(&AuditEntry {
            method: m.method,
            path: m.path.clone(),
            alias: subject.0.into(),
            variable: subject.1.into(),
            decision: outcome.0,
            code: outcome.1,
            detail: detail.into(),
            claims: cl.cloned(),
            extra,
        });
    }

    /// Écrit l'état (le verrou est tenu par l'appelant).
    fn persist(&self, st: &DeployState) {
        self.p.state_store.save(&st.to_json());
    }

    fn incident(&self, id: &str, phase: &str, alias: &str, err: &CoolifyError) {
        let emoji = if matches!(err, CoolifyError::Timeout) {
            "⏱️"
        } else {
            "❌"
        };
        self.p.journal.incident(
            &format!("{emoji} {phase} ({alias})"),
            &[
                ("operation", id.into()),
                ("phase", phase.into()),
                ("ressource", alias.into()),
                ("erreur", format!("{err}{}", err.hint())),
            ],
        );
    }

    // ---- authentification ----

    pub async fn authenticate(
        &self,
        m: &RequestMeta,
        authorization: Option<&str>,
    ) -> Result<Claims, DeployError> {
        let token = authorization
            .and_then(|h| h.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let Some(token) = token else {
            let d = match authorization {
                None | Some("") => "jeton absent : en-tête Authorization manquant",
                Some(_) => "en-tête Authorization sans schéma « Bearer »",
            };
            self.audit(m, None, ("", ""), ("refus", 401), d, vec![]);
            return Err(DeployError::InvalidToken);
        };
        match self.p.verifier.verify(token).await {
            Ok(c) => Ok(c),
            Err(TokenError::KeysUnavailable(why)) => {
                // Défaut d'infrastructure, pas du jeton : réessayable par l'action.
                self.audit(m, None, ("", ""), ("echec", 503), &why, vec![]);
                Err(DeployError::KeysUnavailable)
            }
            Err(TokenError::Invalid(why)) => {
                // La raison exacte reste dans le journal ; le client reçoit toujours la même réponse.
                self.audit(m, None, ("", ""), ("refus", 401), &why, vec![]);
                Err(DeployError::InvalidToken)
            }
        }
    }

    // ---- création d'un déploiement (tâche `deploiement`) ----

    /// Lit la demande (corps JSON strict, 8 Ko au plus) ; `None` si elle est illisible ou incomplète.
    fn parse_demand(body: Option<&[u8]>) -> Option<Demand> {
        body.filter(|b| b.len() <= MAX_BODY)
            .and_then(|b| serde_json::from_slice::<Demand>(b).ok())
            .filter(|d| {
                !d.ressource.is_empty() && d.valeur.is_some() && valid_key(&d.cle_idempotence)
            })
    }

    /// Admission d'une demande de déploiement : entrées lisibles, ressource autorisée pour le workflow, limite de débit, valeur
    /// conforme, retour arrière permis. Appelée avant la création de la tâche ; ne change aucun état hors compteur de débit.
    pub fn admit_create(
        &self,
        m: &RequestMeta,
        cl: &Claims,
        body: Option<&[u8]>,
    ) -> Result<(), DeployError> {
        let Some(d) = Self::parse_demand(body) else {
            tracing::error!(chemin = %m.path, raison = %body_refusal(body), "❌ corps de requête refusé");
            self.audit(
                m,
                Some(cl),
                ("", ""),
                ("refus", 400),
                "requête invalide",
                vec![],
            );
            return Err(DeployError::BadRequest);
        };
        self.admit(m, cl, &d).map(|_| ())
    }

    fn admit<'a>(
        &'a self,
        m: &RequestMeta,
        cl: &Claims,
        d: &Demand,
    ) -> Result<&'a Resource, DeployError> {
        let value = d.valeur.clone().unwrap_or_default();
        let res = match deploy::authorize(&self.p.config, cl, &d.ressource) {
            Ok(r) => r,
            Err(deny) => {
                self.audit(
                    m,
                    Some(cl),
                    (&d.ressource, ""),
                    ("refus", 403),
                    &deny.0,
                    vec![],
                );
                return Err(DeployError::Forbidden);
            }
        };
        let var = res.variable.name.clone();
        let now = self.p.clock.now();
        let limited = self.limiter.lock().unwrap().check(
            now,
            &format!("depot:{}", cl.repository),
            self.p.options.rate_per_repository,
            &format!("ressource:{}", d.ressource),
            self.p.options.rate_per_resource,
        );
        if let Err(retry) = limited {
            self.audit(
                m,
                Some(cl),
                (&d.ressource, &var),
                ("refus", 429),
                "limite de débit",
                vec![],
            );
            return Err(DeployError::RateLimited(retry));
        }
        if !res.variable.accepts(&value) {
            self.audit(
                m,
                Some(cl),
                (&d.ressource, &var),
                ("refus", 422),
                "valeur hors regex",
                vec![],
            );
            return Err(DeployError::ValueRejected(
                "valeur non conforme à la variable déclarée".into(),
            ));
        }
        if d.rollback && !res.variable.rollback {
            self.audit(
                m,
                Some(cl),
                (&d.ressource, &var),
                ("refus", 422),
                "rollback non autorisé",
                vec![],
            );
            return Err(DeployError::ValueRejected(
                "rollback non autorisé pour cette variable".into(),
            ));
        }
        Ok(res)
    }

    /// Crée le déploiement : admission puis lancement (voir [`Self::create_admitted`]).
    pub async fn create(
        &self,
        m: &RequestMeta,
        cl: &Claims,
        body: Option<&[u8]>,
    ) -> Result<Created, DeployError> {
        self.admit_create(m, cl, body)?;
        // Corps déjà contrôlé par l'admission.
        let d = Self::parse_demand(body).ok_or(DeployError::BadRequest)?;
        self.create_admitted(m, cl, &d, None).await
    }

    /// Lancement d'un déploiement dont l'admission est faite : idempotence, verrou de ressource, écriture de la variable, Coolify.
    pub(crate) async fn create_admitted(
        &self,
        m: &RequestMeta,
        cl: &Claims,
        d: &Demand,
        cp: Option<&dyn Checkpoint>,
    ) -> Result<Created, DeployError> {
        let value = d.valeur.clone().unwrap_or_default();
        let res = deploy::authorize(&self.p.config, cl, &d.ressource)
            .map_err(|_| DeployError::Forbidden)?;
        let var = res.variable.name.clone();
        let now = self.p.clock.now();
        let body_hash = hash(&[&d.ressource, &value, &d.rollback.to_string()]);
        let key_hash = hash(&[&cl.repository, &d.cle_idempotence]);
        let id = new_id();
        {
            let mut st = self.state.lock().unwrap();
            st.purge(now);
            if let Some(prev) = st.by_key(&key_hash) {
                if prev.response.is_empty() {
                    self.audit(
                        m,
                        Some(cl),
                        (&d.ressource, &var),
                        ("refus", 409),
                        "clé d'idempotence en cours d'initialisation",
                        vec![],
                    );
                    return Err(DeployError::Conflict(
                        "un appel avec cette clé d'idempotence est en cours".into(),
                    ));
                }
                if prev.body_hash != body_hash {
                    self.audit(
                        m,
                        Some(cl),
                        (&d.ressource, &var),
                        ("refus", 409),
                        "clé d'idempotence réutilisée",
                        vec![],
                    );
                    return Err(DeployError::Conflict(
                        "clé d'idempotence déjà utilisée avec un autre corps".into(),
                    ));
                }
                let json = prev.response.clone();
                let pid = prev.id.clone();
                self.audit(
                    m,
                    Some(cl),
                    (&d.ressource, &var),
                    ("rejeu", 200),
                    "idempotence",
                    vec![("id", pid)],
                );
                return Ok(Created { replay: true, json });
            }
            if let Some(holder) = st.active(&d.ressource, now, res).cloned() {
                drop(st);
                self.audit(
                    m,
                    Some(cl),
                    (&d.ressource, &var),
                    ("refus", 409),
                    "déploiement en cours",
                    vec![],
                );
                return Err(locked_error(&holder, now));
            }
            let mut rec = Record {
                id: id.clone(),
                alias: d.ressource.clone(),
                repository: cl.repository.clone(),
                git_ref: cl.git_ref.clone(),
                environment: cl.environment.clone(),
                actor: cl.actor.clone(),
                value: value.clone(),
                previous_value: String::new(),
                previous_known: false,
                key_hash,
                body_hash,
                response: String::new(),
                deploy_uuid: String::new(),
                status: DeployStatus::Pending,
                health: String::new(),
                coolify_state: String::new(),
                commit: String::new(),
                error: String::new(),
                started_at: now,
                coolify_finished_at: None,
                finished_at: None,
                rollback_of: String::new(),
                rollback_id: String::new(),
                events: vec![],
                run_id: cp.map(|c| c.run_id()).unwrap_or_default(),
            };
            rec.trace(
                now,
                Level::Info,
                "Demande",
                format!(
                    "déploiement de {} ({} = {}) demandé par {} depuis {}@{} (environnement {})",
                    d.ressource, var, value, cl.actor, cl.repository, cl.git_ref, cl.environment
                ),
            );
            st.add(rec);
            self.persist(&st);
        }

        if let Err(err) = self.launch(&id, res, &value, cp).await {
            self.fail_launch(&id);
            self.incident(&id, "lancement du déploiement", &d.ressource, &err);
            self.audit(
                m,
                Some(cl),
                (&d.ressource, &var),
                ("echec", 502),
                &err.to_string(),
                vec![("id", id.clone())],
            );
            return Err(DeployError::CoolifyUnavailable(format!(
                "{} (opération {id} : voir les logs de la gateway)",
                err.summary()
            )));
        }
        let json = {
            let mut st = self.state.lock().unwrap();
            let rec = st.get_mut(&id).expect("enregistrement créé plus haut");
            let json = initial_json(rec);
            rec.response = json.clone();
            self.persist(&st);
            json
        };
        self.audit(
            m,
            Some(cl),
            (&d.ressource, &var),
            ("accepte", 202),
            "déploiement déclenché",
            vec![("id", id.clone()), ("valeur", value)],
        );
        Ok(Created {
            replay: false,
            json,
        })
    }

    /// Mémorise l'ancienne valeur, écrit la variable puis déclenche le déploiement.
    ///
    /// Si la ressource est le deployer lui-même, le point de reprise est écrit **avant** toute écriture dans Coolify : le déploiement
    /// qui suit arrête ce processus, la suite se joue au démarrage du suivant. Sans point de reprise enregistré, rien n'est déclenché.
    async fn launch(
        &self,
        id: &str,
        res: &Resource,
        value: &str,
        cp: Option<&dyn Checkpoint>,
    ) -> Result<(), CoolifyError> {
        let c = self.coolify_for(res);
        let previous = c.get_env(&res.uuid, &res.variable.name).await?;
        if self.is_self(res) {
            let now = self.p.clock.now();
            let alias = {
                let mut st = self.state.lock().unwrap();
                let Some(rec) = st.get_mut(id) else {
                    return Err(CoolifyError::Other("enregistrement disparu".into()));
                };
                rec.trace(
                    now,
                    Level::Warn,
                    "Redéploiement",
                    "cette ressource est le deployer lui-même : le déploiement arrêtera ce processus, point de reprise enregistré avant de le déclencher",
                );
                let alias = rec.alias.clone();
                self.persist(&st);
                alias
            };
            let Some(cp) = cp else {
                return Err(CoolifyError::Other(
                    "ressource du deployer lui-même : aucune tâche pour porter le point de reprise"
                        .into(),
                ));
            };
            let delay = Duration::seconds((res.deploy_delay_s + res.health_delay_s) as i64 + 120);
            cp.save(deployer_domain::Resume {
                kind: deployer_domain::RESUME_REDEPLOY.into(),
                step: deployer_domain::RESUME_STEP_TRIGGERED.into(),
                deployment_id: id.to_string(),
                resource: alias,
                expected_version: value.to_string(),
                at: now,
                deadline: now + delay,
            })
            .await
            .map_err(|e| CoolifyError::Other(format!("point de reprise non enregistré : {e}")))?;
        }
        let now = self.p.clock.now();
        {
            let mut st = self.state.lock().unwrap();
            if let Some(rec) = st.get_mut(id) {
                if res.variable.rollback {
                    if let Some(p) = &previous {
                        rec.previous_value = p.clone();
                        rec.previous_known = true;
                    }
                }
                rec.trace(
                    now,
                    Level::Info,
                    "Variable",
                    format!("écriture de {}", res.variable.name),
                );
            }
        }
        c.set_env(&res.uuid, &res.variable.name, value, previous.is_some())
            .await?;
        let dep = c.deploy(&res.uuid).await?;
        let now = self.p.clock.now();
        let mut st = self.state.lock().unwrap();
        if let Some(rec) = st.get_mut(id) {
            rec.deploy_uuid = dep.clone();
            rec.trace(
                now,
                Level::Info,
                "Déploiement",
                format!("déploiement Coolify {dep} déclenché"),
            );
        }
        Ok(())
    }

    /// Termine l'enregistrement et libère sa clé d'idempotence : un nouvel essai avec la même clé doit relancer
    /// l'opération, jamais rejouer une réponse vide.
    fn fail_launch(&self, id: &str) {
        let now = self.p.clock.now();
        let mut st = self.state.lock().unwrap();
        st.release_key(id);
        if let Some(rec) = st.get_mut(id) {
            rec.finish(DeployStatus::Failed, "lancement échoué côté Coolify", now);
            rec.trace(
                now,
                Level::Error,
                "Déploiement",
                "lancement échoué côté Coolify",
            );
        }
        self.persist(&st);
    }

    fn coolify_for(&self, res: &Resource) -> Arc<dyn CoolifyDeployer> {
        self.p.coolify[&res.server].clone()
    }

    // ---- GET /v1/deployments/{id} ----

    /// Authentification, appartenance au dépôt appelant et liste blanche.
    fn find(
        &self,
        m: &RequestMeta,
        cl: &Claims,
        id: &str,
    ) -> Result<(Record, &Resource), DeployError> {
        let rec = self.state.lock().unwrap().get(id).cloned();
        let Some(rec) = rec.filter(|r| r.repository.eq_ignore_ascii_case(&cl.repository)) else {
            self.audit(
                m,
                Some(cl),
                ("", ""),
                ("refus", 404),
                "déploiement inconnu",
                vec![("id", id.into())],
            );
            return Err(DeployError::NotFound);
        };
        match deploy::authorize(&self.p.config, cl, &rec.alias) {
            Ok(res) => Ok((rec, res)),
            Err(deny) => {
                self.audit(
                    m,
                    Some(cl),
                    (&rec.alias, ""),
                    ("refus", 403),
                    &deny.0,
                    vec![("id", id.into())],
                );
                Err(DeployError::Forbidden)
            }
        }
    }

    pub async fn get(
        &self,
        m: &RequestMeta,
        cl: &Claims,
        id: &str,
    ) -> Result<DeploymentView, DeployError> {
        let (rec, res) = self.find(m, cl, id)?;
        match self.refresh(&rec.id, res).await {
            Ok(cp) => Ok(self.view(&cp)),
            Err(err) => {
                self.incident(
                    &rec.id,
                    "lecture de l'état du déploiement",
                    &rec.alias,
                    &err,
                );
                self.audit(
                    m,
                    Some(cl),
                    (&rec.alias, &res.variable.name),
                    ("echec", 502),
                    &err.to_string(),
                    vec![("id", rec.id.clone())],
                );
                Err(DeployError::CoolifyUnavailable(format!(
                    "{} (opération {} : voir les logs de la gateway)",
                    err.summary(),
                    rec.id
                )))
            }
        }
    }

    fn view(&self, rec: &Record) -> DeploymentView {
        let end = rec.finished_at.unwrap_or_else(|| self.p.clock.now());
        DeploymentView {
            id: rec.id.clone(),
            ressource: rec.alias.clone(),
            statut: rec.status,
            sante: rec.health.clone(),
            etat_coolify: rec.coolify_state.clone(),
            commit: rec.commit.clone(),
            duree_s: (end - rec.started_at).num_seconds(),
            url_coolify: String::new(),
            erreur: rec.error.clone(),
            rollback_id: rec.rollback_id.clone(),
        }
    }

    /// Interroge Coolify (hors verrou) et met à jour l'enregistrement tant qu'il n'est pas terminal.
    async fn refresh(&self, id: &str, res: &Resource) -> Result<Record, CoolifyError> {
        let mut cp = match self.state.lock().unwrap().get(id).cloned() {
            Some(r) => r,
            None => return Err(CoolifyError::Other("enregistrement disparu".into())),
        };
        if cp.is_final() || cp.deploy_uuid.is_empty() {
            return Ok(cp);
        }
        let c = self.coolify_for(res);
        let dep = c.deployment(&cp.deploy_uuid).await?;
        let health = if dep.status == "finished" {
            Some(c.health(&res.uuid).await?)
        } else {
            None
        };
        let now = self.p.clock.now();
        let (before_status, before_state) = (cp.status, cp.coolify_state.clone());
        let term = apply_coolify_state(
            &mut cp,
            &Observation {
                status: &dep.status,
                commit: &dep.commit,
                health: health.as_deref(),
            },
            res,
            now,
            self.p.options.grace,
        );
        if let Some(t) = &term {
            let emoji = if t.code == "delai_depasse" {
                "⏱️"
            } else {
                "❌"
            };
            self.p.journal.incident(
                &format!("{emoji} déploiement {} : {}", cp.alias, t.code),
                &[
                    ("operation", cp.id.clone()),
                    ("phase", "deploiement".into()),
                    ("ressource", cp.alias.clone()),
                    ("code", t.code.into()),
                    ("detail", t.detail.clone()),
                    ("delai_secondes", t.delay_s.to_string()),
                    ("etat_coolify", cp.coolify_state.clone()),
                    ("sante", cp.health.clone()),
                ],
            );
        }
        if cp.coolify_state != before_state || cp.status != before_status {
            let level = if matches!(
                cp.status,
                DeployStatus::Failed | DeployStatus::TimedOut | DeployStatus::Cancelled
            ) {
                Level::Error
            } else {
                Level::Info
            };
            let msg = if cp.is_final() {
                format!(
                    "terminé : {:?} (état Coolify « {} », santé « {} »)",
                    cp.status, cp.coolify_state, cp.health
                )
            } else {
                format!("état Coolify : {}", cp.coolify_state)
            };
            cp.trace(now, level, "Suivi", msg);
        }
        let merged = {
            let mut st = self.state.lock().unwrap();
            let out = match st.get_mut(id) {
                Some(rec) if !rec.is_final() => {
                    rec.status = cp.status;
                    rec.health = cp.health.clone();
                    rec.coolify_state = cp.coolify_state.clone();
                    rec.commit = cp.commit.clone();
                    rec.coolify_finished_at = cp.coolify_finished_at;
                    rec.finished_at = cp.finished_at;
                    rec.error = cp.error.clone();
                    rec.events = cp.events.clone();
                    let done_rollback =
                        rec.status == DeployStatus::Done && !rec.rollback_of.is_empty();
                    let parent = rec.rollback_of.clone();
                    let out = rec.clone();
                    if done_rollback {
                        if let Some(p) = st.get_mut(&parent) {
                            p.status = DeployStatus::Restored;
                            p.trace(
                                now,
                                Level::Warn,
                                "Rollback",
                                "version remplacée par un rollback réussi",
                            );
                        }
                    }
                    out
                }
                Some(rec) => rec.clone(),
                None => cp.clone(),
            };
            self.persist(&st);
            out
        };
        Ok(merged)
    }

    // ---- POST /v1/deployments/{id}/rollback ----

    pub async fn rollback(
        &self,
        m: &RequestMeta,
        cl: &Claims,
        id: &str,
    ) -> Result<Created, DeployError> {
        self.rollback_with(m, cl, id, None).await
    }

    /// Comme [`Self::rollback`], avec le point de reprise de la tâche (voir [`Self::with_identity`]).
    pub async fn rollback_with(
        &self,
        m: &RequestMeta,
        cl: &Claims,
        id: &str,
        cp: Option<&dyn Checkpoint>,
    ) -> Result<Created, DeployError> {
        let (rec, res) = self.find(m, cl, id)?;
        let var = res.variable.name.clone();
        let refuse = |code: u16, kind: DeployError, detail: &str| {
            self.audit(
                m,
                Some(cl),
                (&rec.alias, &var),
                ("refus", code),
                detail,
                vec![("id", rec.id.clone())],
            );
            Err(kind)
        };
        if !res.variable.rollback {
            return refuse(
                409,
                DeployError::Conflict("rollback non autorisé pour cette variable".into()),
                "rollback interdit",
            );
        }
        let rec = match self.refresh(&rec.id, res).await {
            Ok(r) => r,
            Err(e) => {
                return refuse(
                    502,
                    DeployError::CoolifyUnavailable("Coolify indisponible".into()),
                    &e.to_string(),
                );
            }
        };
        let now = self.p.clock.now();
        let child_id = new_id();
        {
            let mut st = self.state.lock().unwrap();
            if !rec.rollback_id.is_empty() {
                let child = st.get(&rec.rollback_id).cloned();
                drop(st);
                return match child {
                    None => refuse(
                        409,
                        DeployError::Conflict("rollback déjà demandé".into()),
                        "rollback orphelin",
                    ),
                    Some(c) => {
                        self.audit(
                            m,
                            Some(cl),
                            (&rec.alias, &var),
                            ("rejeu", 200),
                            "rollback déjà demandé",
                            vec![("id", c.id.clone())],
                        );
                        Ok(Created {
                            replay: true,
                            json: initial_json(&c),
                        })
                    }
                };
            }
            if !rec.rollback_of.is_empty() {
                drop(st);
                return refuse(
                    409,
                    DeployError::Conflict("un rollback ne peut pas être annulé".into()),
                    "rollback de rollback",
                );
            }
            if !rec.previous_known {
                drop(st);
                return refuse(
                    409,
                    DeployError::Conflict(
                        "aucune ancienne valeur mémorisée : rollback impossible".into(),
                    ),
                    "ancienne valeur absente",
                );
            }
            if !rec.is_final() {
                drop(st);
                return refuse(
                    409,
                    DeployError::Conflict("le déploiement est encore en cours".into()),
                    "déploiement actif",
                );
            }
            if st.active(&rec.alias, now, res).is_some() {
                drop(st);
                return refuse(
                    409,
                    DeployError::Conflict(
                        "un déploiement est déjà en cours sur cette ressource".into(),
                    ),
                    "verrou",
                );
            }
            let limited = self.limiter.lock().unwrap().check(
                now,
                &format!("depot:{}", cl.repository),
                self.p.options.rate_per_repository,
                &format!("ressource:{}", rec.alias),
                self.p.options.rate_per_resource,
            );
            if let Err(retry) = limited {
                drop(st);
                self.audit(
                    m,
                    Some(cl),
                    (&rec.alias, &var),
                    ("refus", 429),
                    "limite de débit",
                    vec![("id", rec.id.clone())],
                );
                return Err(DeployError::RateLimited(retry));
            }
            let mut child = Record {
                id: child_id.clone(),
                alias: rec.alias.clone(),
                repository: rec.repository.clone(),
                git_ref: cl.git_ref.clone(),
                environment: cl.environment.clone(),
                actor: cl.actor.clone(),
                value: rec.previous_value.clone(),
                previous_value: String::new(),
                previous_known: false,
                key_hash: String::new(),
                body_hash: String::new(),
                response: String::new(),
                deploy_uuid: String::new(),
                status: DeployStatus::Pending,
                health: String::new(),
                coolify_state: String::new(),
                commit: String::new(),
                error: String::new(),
                started_at: now,
                coolify_finished_at: None,
                finished_at: None,
                rollback_of: rec.id.clone(),
                rollback_id: String::new(),
                events: vec![],
                run_id: cp.map(|c| c.run_id()).unwrap_or_default(),
            };
            child.trace(
                now,
                Level::Info,
                "Rollback",
                format!(
                    "retour à la valeur précédente de {} (déploiement {})",
                    var, rec.id
                ),
            );
            if let Some(parent) = st.get_mut(&rec.id) {
                parent.rollback_id = child_id.clone();
            }
            st.add(child);
            self.persist(&st);
        }
        let value = rec.previous_value.clone();
        if let Err(err) = self.launch(&child_id, res, &value, cp).await {
            self.fail_launch(&child_id);
            {
                let mut st = self.state.lock().unwrap();
                if let Some(p) = st.get_mut(&rec.id) {
                    p.rollback_id.clear();
                }
                self.persist(&st);
            }
            self.incident(&child_id, "lancement du rollback", &rec.alias, &err);
            return refuse(
                502,
                DeployError::CoolifyUnavailable(err.summary()),
                &err.to_string(),
            );
        }
        let json = {
            let mut st = self.state.lock().unwrap();
            let child = st.get_mut(&child_id).expect("rollback créé plus haut");
            let json = initial_json(child);
            child.response = json.clone();
            self.persist(&st);
            json
        };
        self.audit(
            m,
            Some(cl),
            (&rec.alias, &var),
            ("accepte", 202),
            "rollback déclenché",
            vec![("id", child_id), ("valeur", value)],
        );
        Ok(Created {
            replay: false,
            json,
        })
    }
}

/// Dépôt inscrit sur les déploiements demandés depuis l'interface (jamais un nom de dépôt GitHub valide : pas de `/`).
pub const MANUAL_REPOSITORY: &str = "interface";

/// Détenteur du verrou d'une ressource : la tâche et le déploiement, depuis quand, et qui l'a lancé.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LockView {
    pub deploiement: String,
    /// Tâche (`run-…`) qui porte le déploiement ; vide si inconnue (déploiement antérieur à ce suivi).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tache: String,
    pub depuis: chrono::DateTime<chrono::Utc>,
    pub acteur: String,
    pub statut: DeployStatus,
}

/// Une application déployable (ressource de `ressources.yaml`) et sa valeur courante lue dans Coolify.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ApplicationView {
    pub alias: String,
    /// Déploiement qui tient le verrou de la ressource (aucun déploiement ne peut démarrer tant qu'il n'est pas terminé ou débloqué).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verrou: Option<LockView>,
    /// Identifiant de la ressource Coolify (relie l'application à sa stack du diagramme, qui porte le même `.coolify.yaml`).
    pub uuid: String,
    /// Nom du serveur déclaré dans `serveurs`.
    pub serveur: String,
    /// Nom de la paire Coolify (`COOLIFY_<NOM>_URL`), pour construire le lien vers Coolify.
    pub coolify: String,
    /// Variable écrite dans Coolify pour changer de version (tag de l'image).
    pub variable: String,
    /// Regex ancrée que la nouvelle valeur doit respecter.
    pub motif: String,
    pub rollback: bool,
    pub depots: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url_sante: String,
    /// Valeur courante de la variable ; `None` si absente ou illisible (voir `erreur`).
    pub valeur_courante: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub erreur: Option<String>,
}

impl DeploymentService {
    /// Applications déployables avec leur valeur courante, lue dans Coolify en parallèle (une lecture qui échoue donne `erreur`).
    pub async fn applications(&self) -> Vec<ApplicationView> {
        let mut set = tokio::task::JoinSet::new();
        for (alias, res) in &self.p.config.resources {
            let (client, uuid, var) = (
                self.coolify_for(res),
                res.uuid.clone(),
                res.variable.name.clone(),
            );
            let alias = alias.clone();
            set.spawn(async move {
                let r = tokio::time::timeout(
                    std::time::Duration::from_secs(10),
                    client.get_env(&uuid, &var),
                )
                .await;
                (alias, r)
            });
        }
        let mut read = HashMap::new();
        while let Some(Ok((alias, r))) = set.join_next().await {
            read.insert(alias, r);
        }
        self.p
            .config
            .resources
            .iter()
            .map(|(alias, res)| {
                let (valeur_courante, erreur) = match read.remove(alias) {
                    Some(Ok(Ok(v))) => (v, None),
                    Some(Ok(Err(e))) => (None, Some(format!("{}{}", e.summary(), e.hint()))),
                    Some(Err(_)) => (None, Some("délai dépassé en appelant Coolify".to_string())),
                    None => (None, Some("lecture interrompue".to_string())),
                };
                ApplicationView {
                    alias: alias.clone(),
                    verrou: self.lock_holder(alias).map(|r| LockView {
                        deploiement: r.id,
                        tache: r.run_id,
                        depuis: r.started_at,
                        acteur: r.actor,
                        statut: r.status,
                    }),
                    uuid: res.uuid.clone(),
                    serveur: res.server.clone(),
                    coolify: self
                        .p
                        .config
                        .servers
                        .get(&res.server)
                        .map(|s| s.coolify.clone())
                        .unwrap_or_default(),
                    variable: res.variable.name.clone(),
                    motif: res.variable.value_pattern.clone(),
                    rollback: res.variable.rollback,
                    depots: res.repositories.clone(),
                    url_sante: res.health_url.clone(),
                    valeur_courante,
                    erreur,
                }
            })
            .collect()
    }

    /// Alias des applications dont la variable de version porte ce nom (rattachement d'un tag Compose piloté par une variable).
    pub fn aliases_for_variable(&self, variable: &str) -> Vec<String> {
        self.p
            .config
            .resources
            .iter()
            .filter(|(_, res)| res.variable.name == variable)
            .map(|(alias, _)| alias.clone())
            .collect()
    }

    /// Valeur courante de la variable de version d'une application, lue dans Coolify (lecture seule).
    pub async fn current_value(&self, alias: &str) -> Result<Option<String>, String> {
        let res = self
            .p
            .config
            .resources
            .get(alias)
            .ok_or_else(|| format!("ressource inconnue : {alias}"))?;
        let client = self.coolify_for(res);
        match tokio::time::timeout(
            std::time::Duration::from_secs(10),
            client.get_env(&res.uuid, &res.variable.name),
        )
        .await
        {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(error.summary().to_string()),
            Err(_) => Err("délai dépassé en appelant Coolify".into()),
        }
    }

    /// Contrôle d'une demande venue de l'interface, sans effet : ressource connue et valeur conforme au motif.
    pub fn check_manual(&self, alias: &str, value: &str) -> Result<(), String> {
        let Some(res) = self.p.config.resources.get(alias) else {
            return Err(format!("ressource inconnue : {alias}"));
        };
        if !res.variable.accepts(value) {
            return Err(format!(
                "la valeur ne respecte pas le motif de {} : {}",
                res.variable.name, res.variable.value_pattern
            ));
        }
        Ok(())
    }

    /// Déploie `value` sur la ressource pour le compte d'un opérateur de l'interface : un seul déploiement actif par ressource,
    /// variable écrite puis déploiement Coolify déclenché. Renvoie l'identifiant du déploiement, à suivre avec [`Self::follow`].
    pub async fn start_manual(
        &self,
        alias: &str,
        value: &str,
        actor: &str,
    ) -> Result<String, DeployError> {
        self.start_manual_with(alias, value, actor, None).await
    }

    /// Comme [`Self::start_manual`], avec le point de reprise de la tâche (voir [`Self::with_identity`]).
    pub async fn start_manual_with(
        &self,
        alias: &str,
        value: &str,
        actor: &str,
        cp: Option<&dyn Checkpoint>,
    ) -> Result<String, DeployError> {
        let Some(res) = self.p.config.resources.get(alias) else {
            return Err(DeployError::NotFound);
        };
        if !res.variable.accepts(value) {
            return Err(DeployError::ValueRejected(
                "valeur non conforme à la variable déclarée".into(),
            ));
        }
        let now = self.p.clock.now();
        let id = new_id();
        {
            let mut st = self.state.lock().unwrap();
            st.purge(now);
            if let Some(holder) = st.active(alias, now, res) {
                return Err(locked_error(holder, now));
            }
            let mut rec = Record {
                id: id.clone(),
                alias: alias.into(),
                repository: MANUAL_REPOSITORY.into(),
                git_ref: String::new(),
                environment: String::new(),
                actor: actor.into(),
                value: value.into(),
                previous_value: String::new(),
                previous_known: false,
                key_hash: String::new(),
                body_hash: String::new(),
                response: String::new(),
                deploy_uuid: String::new(),
                status: DeployStatus::Pending,
                health: String::new(),
                coolify_state: String::new(),
                commit: String::new(),
                error: String::new(),
                started_at: now,
                coolify_finished_at: None,
                finished_at: None,
                rollback_of: String::new(),
                rollback_id: String::new(),
                events: vec![],
                run_id: cp.map(|c| c.run_id()).unwrap_or_default(),
            };
            rec.trace(
                now,
                Level::Info,
                "Demande",
                format!(
                    "déploiement de {alias} ({} = {value}) demandé par {actor} depuis l'interface",
                    res.variable.name
                ),
            );
            st.add(rec);
            self.persist(&st);
        }
        if let Err(err) = self.launch(&id, res, value, cp).await {
            self.fail_launch(&id);
            self.incident(&id, "lancement du déploiement", alias, &err);
            return Err(DeployError::CoolifyUnavailable(format!(
                "{}{}",
                err.summary(),
                err.hint()
            )));
        }
        let st = self.state.lock().unwrap();
        self.persist(&st);
        Ok(id)
    }

    /// Admission d'un retour arrière : le déploiement existe, appartient au dépôt appelant et à une ressource autorisée.
    pub fn admit_rollback(
        &self,
        m: &RequestMeta,
        cl: &Claims,
        id: &str,
    ) -> Result<(), DeployError> {
        self.find(m, cl, id).map(|_| ())
    }

    /// Vue d'un enregistrement (statut, santé, état Coolify, durée…), telle que la lisait `GET /v1/deployments/{id}`.
    pub fn view_of(&self, rec: &Record) -> DeploymentView {
        self.view(rec)
    }

    /// Enregistrement d'un déploiement conservé (24 h).
    pub fn record(&self, id: &str) -> Option<Record> {
        self.state.lock().unwrap().get(id).cloned()
    }

    /// La ressource figure dans `ressources.yaml`.
    pub fn knows(&self, alias: &str) -> bool {
        self.p.config.resources.contains_key(alias)
    }

    /// Libération d'un verrou par la fin de la tâche qui le tenait : voir [`Pipeline::on_finished`](crate::pipelines::Pipeline::on_finished).
    pub fn release_for_finished_run(&self, run: &deployer_domain::Run) {
        use deployer_domain::RunStatus;
        let (status, why) = match run.status {
            RunStatus::Interrupted => (
                DeployStatus::Cancelled,
                "la tâche qui le portait a été interrompue",
            ),
            RunStatus::Failed => (
                DeployStatus::Failed,
                "la tâche qui le portait s'est terminée en échec",
            ),
            _ => return,
        };
        self.release_run(&run.id, status, why);
    }

    /// Déploiement qui tient le verrou de la ressource (non terminé, dans ses délais), s'il y en a un.
    pub fn lock_holder(&self, alias: &str) -> Option<Record> {
        let res = self.p.config.resources.get(alias)?;
        let now = self.p.clock.now();
        self.state.lock().unwrap().active(alias, now, res).cloned()
    }

    /// Libère le verrou de la ressource : les déploiements non terminés prennent l'état `status` avec la raison. Renvoie ceux qui ont été libérés.
    pub fn release_resource(&self, alias: &str, status: DeployStatus, reason: &str) -> Vec<Record> {
        self.release_where(status, reason, |r| r.alias == alias)
    }

    /// La tâche `run_id` est terminée ou interrompue : les déploiements qu'elle portait et qui ne sont pas terminés sont libérés.
    pub fn release_run(&self, run_id: &str, status: DeployStatus, reason: &str) -> Vec<Record> {
        self.release_where(status, reason, |r| r.run_id == run_id)
    }

    /// Au démarrage : tout déploiement non terminé que ne porte aucune tâche reprise (`keep` : identifiants des déploiements repris) a perdu
    /// sa tâche avec l'arrêt du service ; son verrou est libéré.
    pub fn release_orphans(&self, keep: &[String], reason: &str) -> Vec<Record> {
        self.release_where(DeployStatus::Cancelled, reason, |r| !keep.contains(&r.id))
    }

    fn release_where(
        &self,
        status: DeployStatus,
        reason: &str,
        pick: impl Fn(&Record) -> bool,
    ) -> Vec<Record> {
        let now = self.p.clock.now();
        let mut st = self.state.lock().unwrap();
        let ids: Vec<String> = st
            .records()
            .filter(|r| !r.is_final() && pick(r))
            .map(|r| r.id.clone())
            .collect();
        let mut out = vec![];
        for id in &ids {
            if let Some(rec) = st.get_mut(id) {
                rec.finish(status, reason, now);
                rec.trace(now, Level::Warn, "Verrou", format!("libéré : {reason}"));
                out.push(rec.clone());
            }
        }
        if !out.is_empty() {
            self.persist(&st);
        }
        out
    }

    /// Termine l'enregistrement d'un déploiement que la reprise conclut elle-même (version attendue absente, délai dépassé…), avec la raison.
    pub fn conclude_record(&self, id: &str, status: DeployStatus, error: &str) -> Record {
        let now = self.p.clock.now();
        let mut st = self.state.lock().unwrap();
        let out = match st.get_mut(id) {
            Some(rec) => {
                // Un déploiement « terminé » côté Coolify peut être démenti par la reprise (la version attendue ne répond pas).
                if !rec.is_final()
                    || (rec.status == DeployStatus::Done && status != DeployStatus::Done)
                {
                    rec.finish(status, error, now);
                    rec.trace(
                        now,
                        if status == DeployStatus::Done {
                            Level::Info
                        } else {
                            Level::Error
                        },
                        "Reprise",
                        if error.is_empty() {
                            format!("terminé : {status:?}")
                        } else {
                            format!("terminé : {status:?} ({error})")
                        },
                    );
                }
                rec.clone()
            }
            None => unreachable!("conclude_record : enregistrement connu de l'appelant"),
        };
        self.persist(&st);
        out
    }

    /// Interroge Coolify et met à jour le déploiement (idempotent une fois terminé).
    pub async fn follow(&self, id: &str) -> Result<Record, CoolifyError> {
        let alias = self
            .state
            .lock()
            .unwrap()
            .get(id)
            .map(|r| r.alias.clone())
            .ok_or_else(|| CoolifyError::Other("enregistrement disparu".into()))?;
        let res =
            self.p.config.resources.get(&alias).ok_or_else(|| {
                CoolifyError::Other("ressource retirée de la configuration".into())
            })?;
        self.refresh(id, res).await
    }
}

/// Refus « un déploiement est déjà en cours » : dit quelle tâche tient le verrou, depuis quand, et comment le lever.
fn locked_error(holder: &Record, now: chrono::DateTime<chrono::Utc>) -> DeployError {
    let mins = (now - holder.started_at).num_minutes().max(0);
    let by = if holder.run_id.is_empty() {
        format!("déploiement {}", holder.id)
    } else {
        format!("tâche {} (/runs/{})", holder.run_id, holder.run_id)
    };
    DeployError::Locked {
        message: format!(
            "un déploiement est déjà en cours sur cette ressource : {by}, lancé par {} il y a {mins} min. Attendre sa fin, ou un opérateur peut la débloquer (bouton « Débloquer » de la page Applications ou de l'exécution)",
            holder.actor
        ),
        run_id: holder.run_id.clone(),
    }
}

fn initial_json(rec: &Record) -> String {
    let v = InitialView {
        id: &rec.id,
        statut: rec.status,
        ancienne_valeur: rec.previous_known.then_some(rec.previous_value.as_str()),
        deploiement_coolify: &rec.deploy_uuid,
        url_coolify: "",
    };
    serde_json::to_string(&v).unwrap_or_default() + "\n"
}

/// Vraie raison du refus d'un corps (champ inconnu, type, syntaxe, taille, champ manquant), sans jamais citer une valeur.
fn body_refusal(body: Option<&[u8]>) -> String {
    let Some(b) = body else {
        return "corps illisible".into();
    };
    if b.len() > MAX_BODY {
        return format!("corps trop volumineux (limite {MAX_BODY} octets)");
    }
    match serde_json::from_slice::<Demand>(b) {
        Err(e) => {
            use serde_json::error::Category;
            let msg = e.to_string();
            match e.classify() {
                Category::Syntax | Category::Eof => {
                    format!(
                        "syntaxe invalide à la ligne {}, colonne {}",
                        e.line(),
                        e.column()
                    )
                }
                // « unknown field `x` » et « missing field `x` » ne citent que des noms de champs
                _ if msg.starts_with("unknown field") || msg.starts_with("missing field") => {
                    msg.split(" at line").next().unwrap_or("").to_string()
                }
                _ => format!(
                    "type de champ inattendu à la ligne {}, colonne {}",
                    e.line(),
                    e.column()
                ),
            }
        }
        Ok(_) => "champ obligatoire absent ou vide (ressource, valeur, cle_idempotence)".into(),
    }
}
