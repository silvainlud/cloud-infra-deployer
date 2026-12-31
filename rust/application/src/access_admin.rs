//! Gestion des accès (`access.manage`) : groupes périmétrés et membres, via un port d'administration Keycloak.
//!
//! La décision (anti-escalade, pas d'auto-modification, noms explicites uniques) est celle du domaine
//! (`deployer_domain::access::delegation::decide`) ; ici : lecture de l'état réel, décision, application, relecture de contrôle
//! et audit. Une écriture Keycloak partielle est signalée comme échec, jamais comme succès.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_domain::access::delegation::{decide, Change, Effect, ManagedGroup, Refusal};
use deployer_domain::access::AccessGrants;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminError(pub String);

impl std::fmt::Display for AdminError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Utilisateur proposé à la sélection des membres.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct UserRef {
    /// Sujet OIDC (`sub`).
    pub subject: String,
    pub name: String,
}

/// Administration Keycloak des groupes de droits **périmétrés** du client deployer. L'implémentation ne voit que les groupes
/// portant l'attribut `perimetre` valide ; les groupes globaux et tous les autres lui sont invisibles.
#[async_trait]
pub trait GroupAdmin: Send + Sync {
    /// État complet ; `Err` si la lecture est incomplète (aucune décision n'est prise sur un état partiel).
    async fn list_groups(&self) -> Result<Vec<ManagedGroup>, AdminError>;
    /// Applique un changement déjà autorisé. Renvoie l'identifiant du groupe créé pour `Create`.
    async fn apply(&self, change: &Change) -> Result<Option<String>, AdminError>;
    /// Recherche d'utilisateurs (nom, borné à 20 résultats).
    async fn search_users(&self, query: &str) -> Result<Vec<UserRef>, AdminError>;
}

/// Journal d'audit des modifications d'accès.
pub trait AccessAudit: Send + Sync {
    fn record(&self, entry: &AuditEntry);
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AuditEntry {
    pub at: DateTime<Utc>,
    pub actor: String,
    pub change: String,
    pub target: String,
    pub affected_members: usize,
    /// `ok`, `refuse`, `echec`.
    pub outcome: String,
    pub detail: Option<String>,
}

/// Audit structuré dans le journal du service (sans donnée sensible).
pub struct TracingAudit;

impl AccessAudit for TracingAudit {
    fn record(&self, e: &AuditEntry) {
        tracing::info!(
            audit = "acces",
            acteur = %e.actor, changement = %e.change, cible = %e.target,
            membres_affectes = e.affected_members, resultat = %e.outcome,
            detail = e.detail.as_deref().unwrap_or(""),
            "gestion des accès"
        );
    }
}

#[derive(Debug)]
pub enum AccessAdminError {
    Refused(Refusal),
    Backend(AdminError),
}

pub struct AccessAdmin {
    admin: Arc<dyn GroupAdmin>,
    audit: Arc<dyn AccessAudit>,
    /// Une écriture à la fois : la décision repose sur l'état lu juste avant.
    write: tokio::sync::Mutex<()>,
}

fn describe(c: &Change) -> (String, String) {
    match c {
        Change::Create { name, .. } => ("creation".into(), name.clone()),
        Change::Update { id, .. } => ("modification".into(), id.clone()),
        Change::Delete { id } => ("suppression".into(), id.clone()),
        Change::AddMember { id, .. } => ("ajout_membre".into(), id.clone()),
        Change::RemoveMember { id, .. } => ("retrait_membre".into(), id.clone()),
    }
}

impl AccessAdmin {
    pub fn new(admin: Arc<dyn GroupAdmin>, audit: Arc<dyn AccessAudit>) -> Self {
        Self {
            admin,
            audit,
            write: tokio::sync::Mutex::new(()),
        }
    }

    pub async fn groups(&self) -> Result<Vec<ManagedGroup>, AccessAdminError> {
        self.admin
            .list_groups()
            .await
            .map_err(AccessAdminError::Backend)
    }

    pub async fn search_users(&self, q: &str) -> Result<Vec<UserRef>, AccessAdminError> {
        self.admin
            .search_users(q)
            .await
            .map_err(AccessAdminError::Backend)
    }

    /// Décide puis applique. Toute décision (acceptée, refusée, échouée) est auditée.
    pub async fn apply(
        &self,
        actor: &AccessGrants,
        actor_subject: &str,
        change: &Change,
        now: DateTime<Utc>,
    ) -> Result<Effect, AccessAdminError> {
        let _one_at_a_time = self.write.lock().await;
        let (kind, target) = describe(change);
        let entry = |outcome: &str, affected: usize, detail: Option<String>| AuditEntry {
            at: now,
            actor: actor_subject.to_string(),
            change: kind.clone(),
            target: target.clone(),
            affected_members: affected,
            outcome: outcome.into(),
            detail,
        };
        let groups = match self.admin.list_groups().await {
            Ok(g) => g,
            Err(e) => {
                self.audit
                    .record(&entry("echec", 0, Some(format!("lecture : {e}"))));
                return Err(AccessAdminError::Backend(e));
            }
        };
        let effect = match decide(actor, actor_subject, &groups, change, now) {
            Ok(e) => e,
            Err(r) => {
                self.audit
                    .record(&entry("refuse", 0, Some(format!("{r:?}"))));
                return Err(AccessAdminError::Refused(r));
            }
        };
        match self.admin.apply(change).await {
            Ok(_) => {
                self.audit
                    .record(&entry("ok", effect.affected_members, None));
                Ok(effect)
            }
            Err(e) => {
                self.audit.record(&entry(
                    "echec",
                    effect.affected_members,
                    Some(e.to_string()),
                ));
                Err(AccessAdminError::Backend(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deployer_domain::access::{expand, GrantScope, GroupGrant, Permission, Scope};
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        groups: Mutex<Vec<ManagedGroup>>,
        applied: Mutex<Vec<Change>>,
        fail_apply: bool,
    }
    #[async_trait]
    impl GroupAdmin for Fake {
        async fn list_groups(&self) -> Result<Vec<ManagedGroup>, AdminError> {
            Ok(self.groups.lock().unwrap().clone())
        }
        async fn apply(&self, c: &Change) -> Result<Option<String>, AdminError> {
            if self.fail_apply {
                return Err(AdminError("panne".into()));
            }
            self.applied.lock().unwrap().push(c.clone());
            Ok(None)
        }
        async fn search_users(&self, _: &str) -> Result<Vec<UserRef>, AdminError> {
            Ok(vec![])
        }
    }
    #[derive(Default)]
    struct Log(Mutex<Vec<AuditEntry>>);
    impl AccessAudit for Log {
        fn record(&self, e: &AuditEntry) {
            self.0.lock().unwrap().push(e.clone());
        }
    }

    fn now() -> DateTime<Utc> {
        "2026-01-01T00:00:00Z".parse().unwrap()
    }
    fn actor() -> AccessGrants {
        let g = |id: &str, scope: GrantScope, p: BTreeSet<Permission>| GroupGrant {
            id: id.into(),
            name: id.into(),
            scope,
            permissions: p,
        };
        AccessGrants::from_groups(
            &[
                g("g", GrantScope::Global, [Permission::AccessManage].into()),
                g(
                    "l",
                    GrantScope::Scoped(Scope::parse("losc").unwrap()),
                    expand([Permission::BackupsOperate]),
                ),
            ],
            now() + chrono::Duration::minutes(5),
        )
    }
    fn create(scope: &str, p: Permission) -> Change {
        Change::Create {
            name: format!("Deployer | {scope} - Sauvegardes"),
            scope: Scope::parse(scope).unwrap(),
            permissions: [p].into(),
        }
    }

    #[tokio::test]
    async fn accepted_change_is_applied_and_audited() {
        let fake = Arc::new(Fake::default());
        let log = Arc::new(Log::default());
        let svc = AccessAdmin::new(fake.clone(), log.clone());
        svc.apply(
            &actor(),
            "alice",
            &create("losc", Permission::BackupsRead),
            now(),
        )
        .await
        .unwrap();
        assert_eq!(fake.applied.lock().unwrap().len(), 1);
        assert_eq!(log.0.lock().unwrap()[0].outcome, "ok");
    }

    #[tokio::test]
    async fn escalation_is_refused_without_any_write_and_is_audited() {
        let fake = Arc::new(Fake::default());
        let log = Arc::new(Log::default());
        let svc = AccessAdmin::new(fake.clone(), log.clone());
        for c in [
            create("rcl", Permission::BackupsRead),
            create("losc", Permission::ClustersOperate),
            create("tous", Permission::BackupsRead),
        ] {
            assert!(matches!(
                svc.apply(&actor(), "alice", &c, now()).await,
                Err(AccessAdminError::Refused(_))
            ));
        }
        assert!(fake.applied.lock().unwrap().is_empty());
        assert!(log.0.lock().unwrap().iter().all(|e| e.outcome == "refuse"));
    }

    #[tokio::test]
    async fn backend_failure_is_reported_and_audited_never_as_success() {
        let fake = Arc::new(Fake {
            fail_apply: true,
            ..Default::default()
        });
        let log = Arc::new(Log::default());
        let svc = AccessAdmin::new(fake, log.clone());
        let r = svc
            .apply(
                &actor(),
                "alice",
                &create("losc", Permission::BackupsRead),
                now(),
            )
            .await;
        assert!(matches!(r, Err(AccessAdminError::Backend(_))));
        assert_eq!(log.0.lock().unwrap()[0].outcome, "echec");
    }
}
