//! Synchronisation du catalogue de rôles du client Keycloak du deployer au démarrage (DROITS-PERIMETRES.md §6.4).
//!
//! Le plan est calculé par le domaine (`deployer_domain::access::catalog`) ; ici : verrou de coordination, vérification de la
//! cible, application dans l'ordre (créations, descriptions, suppressions en dernier), contrôle final par relecture, et un état
//! explicite. Un succès partiel n'est jamais annoncé comme une synchronisation réussie.

use async_trait::async_trait;
use deployer_domain::access::catalog::{self, PlanError, RemoteRole, RoleSpec, SyncPlan};
use deployer_domain::access::defaults::{default_groups, DefaultGroup};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncError(pub String);

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Rôles lus dans le client. `complete` n'est vrai que si toutes les pages ont été parcourues sans erreur.
#[derive(Debug, Clone)]
pub struct RoleInventory {
    pub roles: Vec<RemoteRole>,
    pub complete: bool,
}

/// Administration des **rôles du client deployer** uniquement (jamais d'autre client, jamais de rôle de realm).
#[async_trait]
pub trait RoleAdmin: Send + Sync {
    /// Vérifie le realm et le client cibles (identité, pas seulement l'existence) avant toute écriture.
    async fn verify_target(&self) -> Result<(), SyncError>;
    async fn list_roles(&self) -> Result<RoleInventory, SyncError>;
    async fn create_role(&self, spec: &RoleSpec) -> Result<(), SyncError>;
    /// Met à jour la description **sans recréer** le rôle (les affectations sont conservées).
    async fn update_description(&self, name: &str, description: &str) -> Result<(), SyncError>;
    /// Supprime le rôle : Keycloak retire aussi ses affectations et ses composites.
    async fn delete_role(&self, name: &str) -> Result<(), SyncError>;
}

/// Groupes de premier niveau déjà présents côté Keycloak, vus sous l'angle des groupes par défaut.
#[derive(Debug, Clone, Default)]
pub struct DefaultInventory {
    /// Valeurs de l'attribut `deployer_default` rencontrées (identifiant technique stable).
    pub keys: std::collections::BTreeSet<String>,
    /// Noms de tous les groupes de premier niveau (Keycloak refuse deux groupes de même nom au même niveau).
    pub names: std::collections::BTreeSet<String>,
}

/// Création des groupes par défaut. Jamais de modification ni de suppression d'un groupe existant, jamais de retrait de membre.
#[async_trait]
pub trait DefaultGroupAdmin: Send + Sync {
    /// Erreur si la lecture est incomplète (aucune décision sur un état partiel).
    async fn inventory(&self) -> Result<DefaultInventory, SyncError>;
    /// Crée le groupe (attributs, rôles) ; en cas d'échec partiel, ne laisse pas de groupe à moitié configuré.
    async fn create(&self, group: &DefaultGroup) -> Result<(), SyncError>;
    /// Montée de version d'un groupe par défaut **existant** (reconnu par `deployer_default`) : ajoute les rôles du profil qui lui
    /// manquent, **sans jamais en retirer** ni toucher aux membres, aux attributs ou au nom. Renvoie le nombre de rôles ajoutés.
    async fn add_missing_roles(&self, _group: &DefaultGroup) -> Result<usize, SyncError> {
        Ok(0)
    }
    /// Montée de version, **une seule fois par groupe** (marqueur d'attribut), des groupes périmétrés de profil : un groupe nommé
    /// exactement `Deployer | <périmètre> - Viewer|Operator`, à périmètre valide, dont les rôles contiennent déjà tous ceux du profil
    /// sauf `keycloak.read`, reçoit ce rôle. Un groupe aux droits volontairement réduits, personnalisé ou renommé n'est jamais touché ;
    /// un rôle retiré ensuite à la main n'est pas remis (marqueur). Renvoie le nombre de rôles ajoutés.
    async fn upgrade_profile_groups(&self, _profiles: &[DefaultGroup]) -> Result<usize, SyncError> {
        Ok(0)
    }
}

/// Coordination entre instances : `None` si une autre synchronisation est en cours.
#[async_trait]
pub trait SyncLock: Send + Sync {
    async fn try_acquire(&self) -> Result<Option<Box<dyn SyncGuard>>, SyncError>;
}

/// Libère le verrou à sa destruction.
pub trait SyncGuard: Send {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncState {
    NeverRun,
    /// Synchronisé et vérifié par relecture ; `changes` : écritures effectuées.
    Synchronized {
        changes: usize,
    },
    /// Une autre instance synchronise : rien n'a été fait ici.
    Skipped,
    /// Refus sans écriture (catalogue plus récent côté Keycloak, inventaire incomplet…).
    Refused(String),
    /// Échec ; `applied` : écritures déjà faites (état partiel). Jamais présenté comme un succès.
    Failed {
        stage: String,
        message: String,
        applied: usize,
    },
}

impl SyncState {
    pub fn is_ok(&self) -> bool {
        matches!(self, SyncState::Synchronized { .. })
    }
}

pub struct RoleSync {
    admin: Arc<dyn RoleAdmin>,
    lock: Arc<dyn SyncLock>,
    wanted: Vec<RoleSpec>,
    groups: Option<Arc<dyn DefaultGroupAdmin>>,
    state: Mutex<SyncState>,
}

impl RoleSync {
    pub fn new(admin: Arc<dyn RoleAdmin>, lock: Arc<dyn SyncLock>) -> Self {
        Self::with_catalog(admin, lock, catalog::catalog())
    }

    pub fn with_catalog(
        admin: Arc<dyn RoleAdmin>,
        lock: Arc<dyn SyncLock>,
        wanted: Vec<RoleSpec>,
    ) -> Self {
        Self {
            admin,
            lock,
            wanted,
            groups: None,
            state: Mutex::new(SyncState::NeverRun),
        }
    }

    /// Crée aussi, après le catalogue, les groupes par défaut (`Deployer | Viewer|Operator|Administrator`) qui manquent.
    pub fn with_default_groups(mut self, groups: Arc<dyn DefaultGroupAdmin>) -> Self {
        self.groups = Some(groups);
        self
    }

    pub fn state(&self) -> SyncState {
        self.state.lock().unwrap().clone()
    }

    fn set(&self, s: SyncState) -> SyncState {
        match &s {
            SyncState::Synchronized { changes } => tracing::info!(
                changements = changes,
                "droits : catalogue de rôles synchronisé"
            ),
            SyncState::Skipped => {
                tracing::info!("droits : synchronisation du catalogue déjà en cours ailleurs")
            }
            SyncState::Refused(m) => {
                tracing::error!(motif = %m, "droits : synchronisation du catalogue refusée")
            }
            SyncState::Failed {
                stage,
                message,
                applied,
            } => {
                tracing::error!(etape = %stage, erreur = %message, ecritures_deja_faites = applied, "droits : synchronisation du catalogue en échec (état partiel possible)")
            }
            SyncState::NeverRun => {}
        }
        *self.state.lock().unwrap() = s.clone();
        s
    }

    pub async fn run(&self) -> SyncState {
        let guard = match self.lock.try_acquire().await {
            Ok(Some(g)) => g,
            Ok(None) => return self.set(SyncState::Skipped),
            Err(e) => {
                return self.set(SyncState::Failed {
                    stage: "verrou".into(),
                    message: e.0,
                    applied: 0,
                })
            }
        };
        let result = self.run_locked().await;
        drop(guard);
        self.set(result)
    }

    async fn run_locked(&self) -> SyncState {
        let fail = |stage: &str, e: SyncError, applied: usize| SyncState::Failed {
            stage: stage.into(),
            message: e.0,
            applied,
        };
        if let Err(e) = self.admin.verify_target().await {
            return fail("cible", e, 0);
        }
        let plan = match self.read_plan().await {
            Ok(p) => p,
            Err(s) => return s,
        };
        let mut applied = 0usize;
        for spec in &plan.create {
            if let Err(e) = self.admin.create_role(spec).await {
                return fail("creation", e, applied);
            }
            applied += 1;
        }
        for c in &plan.update_description {
            if let Err(e) = self.admin.update_description(&c.name, &c.to).await {
                return fail("description", e, applied);
            }
            applied += 1;
        }
        // Suppressions en dernier : une erreur plus tôt n'a retiré aucune affectation.
        for name in &plan.delete {
            tracing::warn!(role = %name, "droits : suppression d'un rôle absent du catalogue (ses affectations aux groupes, utilisateurs et composites sont retirées par Keycloak)");
            if let Err(e) = self.admin.delete_role(name).await {
                return fail("suppression", e, applied);
            }
            applied += 1;
        }
        // Contrôle final : l'état relu doit être conforme, sinon ce n'est pas une synchronisation réussie.
        match self.read_plan().await {
            Ok(p) if p.is_noop() => self.ensure_default_groups(applied).await,
            Ok(_) => fail(
                "verification",
                SyncError("l'état relu après écriture n'est pas conforme au catalogue".into()),
                applied,
            ),
            Err(SyncState::Failed { stage, message, .. }) => SyncState::Failed {
                stage,
                message,
                applied,
            },
            Err(other) => other,
        }
    }

    /// Étape finale : les rôles existent et sont conformes. Crée les groupes par défaut absents (reconnus par `deployer_default`).
    async fn ensure_default_groups(&self, mut applied: usize) -> SyncState {
        let Some(admin) = &self.groups else {
            return SyncState::Synchronized { changes: applied };
        };
        let fail = |message: String, applied: usize| SyncState::Failed {
            stage: "groupes".into(),
            message,
            applied,
        };
        let inv = match admin.inventory().await {
            Ok(i) => i,
            Err(e) => return fail(e.0, applied),
        };
        for g in default_groups() {
            if inv.keys.contains(g.key) {
                match admin.add_missing_roles(&g).await {
                    Ok(0) => {}
                    Ok(n) => {
                        tracing::info!(groupe = %g.name, ajoutes = n, "droits : rôles ajoutés au groupe par défaut (jamais retirés)");
                        applied += n;
                    }
                    Err(e) => return fail(e.0, applied),
                }
                continue;
            }
            if inv.names.contains(&g.name) {
                return fail(
                    format!(
                        "un groupe nommé « {} » existe sans l'attribut deployer_default={} : ajoutez l'attribut ou renommez le groupe",
                        g.name, g.key
                    ),
                    applied,
                );
            }
            if let Err(e) = admin.create(&g).await {
                return fail(e.0, applied);
            }
            tracing::info!(groupe = %g.name, "droits : groupe par défaut créé (sans membre)");
            applied += 1;
        }
        match admin.upgrade_profile_groups(&default_groups()).await {
            Ok(n) => applied += n,
            Err(e) => return fail(e.0, applied),
        }
        SyncState::Synchronized { changes: applied }
    }

    async fn read_plan(&self) -> Result<SyncPlan, SyncState> {
        let inv = self
            .admin
            .list_roles()
            .await
            .map_err(|e| SyncState::Failed {
                stage: "lecture".into(),
                message: e.0,
                applied: 0,
            })?;
        catalog::plan(&self.wanted, &inv.roles, inv.complete).map_err(|e| match e {
            PlanError::IncompleteInventory
            | PlanError::NewerCatalog { .. }
            | PlanError::AmbiguousMarker
            | PlanError::DuplicateRemoteRole(_) => SyncState::Refused(e.to_string()),
            PlanError::InvalidCatalog(_) => SyncState::Refused(e.to_string()),
        })
    }
}

/// Verrou local au processus (tests, exécution mono-instance). Plusieurs instances partagent un verrou en base.
#[derive(Default)]
pub struct LocalLock {
    held: Arc<Mutex<bool>>,
}

struct LocalGuard(Arc<Mutex<bool>>);
impl SyncGuard for LocalGuard {}
impl Drop for LocalGuard {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = false;
    }
}

#[async_trait]
impl SyncLock for LocalLock {
    async fn try_acquire(&self) -> Result<Option<Box<dyn SyncGuard>>, SyncError> {
        let mut h = self.held.lock().unwrap();
        if *h {
            return Ok(None);
        }
        *h = true;
        Ok(Some(Box::new(LocalGuard(self.held.clone()))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Doublure d'un client Keycloak : rôles, descriptions et **affectations** (pour vérifier leur conservation / suppression).
    #[derive(Default)]
    struct Fake {
        roles: Mutex<BTreeMap<String, Option<String>>>,
        assignments: Mutex<BTreeMap<String, Vec<String>>>,
        calls: Mutex<Vec<String>>,
        /// Échoue à la n-ième écriture (1 = première).
        fail_write_at: Mutex<Option<usize>>,
        fail_list: Mutex<bool>,
        incomplete: Mutex<bool>,
        bad_target: Mutex<bool>,
        writes: Mutex<usize>,
    }

    impl Fake {
        fn with(roles: &[(&str, Option<&str>)]) -> Arc<Self> {
            let f = Arc::new(Fake::default());
            for (n, d) in roles {
                f.roles
                    .lock()
                    .unwrap()
                    .insert(n.to_string(), d.map(String::from));
            }
            f
        }
        fn conforming() -> Arc<Self> {
            let f = Arc::new(Fake::default());
            for s in catalog::catalog() {
                f.roles.lock().unwrap().insert(s.name, Some(s.description));
            }
            f
        }
        fn write(&self, what: String) -> Result<(), SyncError> {
            let mut w = self.writes.lock().unwrap();
            *w += 1;
            if *self.fail_write_at.lock().unwrap() == Some(*w) {
                return Err(SyncError("coupure réseau simulée".into()));
            }
            self.calls.lock().unwrap().push(what);
            Ok(())
        }
        fn writes_made(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl RoleAdmin for Fake {
        async fn verify_target(&self) -> Result<(), SyncError> {
            if *self.bad_target.lock().unwrap() {
                return Err(SyncError("client inattendu".into()));
            }
            Ok(())
        }
        async fn list_roles(&self) -> Result<RoleInventory, SyncError> {
            if *self.fail_list.lock().unwrap() {
                return Err(SyncError("HTTP 500".into()));
            }
            Ok(RoleInventory {
                roles: self
                    .roles
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(n, d)| RemoteRole {
                        name: n.clone(),
                        description: d.clone(),
                    })
                    .collect(),
                complete: !*self.incomplete.lock().unwrap(),
            })
        }
        async fn create_role(&self, spec: &RoleSpec) -> Result<(), SyncError> {
            self.write(format!("create {}", spec.name))?;
            self.roles
                .lock()
                .unwrap()
                .insert(spec.name.clone(), Some(spec.description.clone()));
            Ok(())
        }
        async fn update_description(&self, name: &str, description: &str) -> Result<(), SyncError> {
            self.write(format!("update {name}"))?;
            self.roles
                .lock()
                .unwrap()
                .insert(name.into(), Some(description.into()));
            Ok(())
        }
        async fn delete_role(&self, name: &str) -> Result<(), SyncError> {
            self.write(format!("delete {name}"))?;
            self.roles.lock().unwrap().remove(name);
            self.assignments.lock().unwrap().remove(name);
            Ok(())
        }
    }

    fn sync(f: &Arc<Fake>) -> RoleSync {
        RoleSync::new(f.clone(), Arc::new(LocalLock::default()))
    }

    #[tokio::test]
    async fn empty_client_gets_every_role_then_second_start_writes_nothing() {
        let f = Fake::with(&[]);
        let s = sync(&f);
        assert_eq!(
            s.run().await,
            SyncState::Synchronized {
                changes: catalog::catalog().len()
            }
        );
        let first = f.writes_made().len();
        assert_eq!(first, catalog::catalog().len());
        assert_eq!(s.run().await, SyncState::Synchronized { changes: 0 });
        assert_eq!(
            f.writes_made().len(),
            first,
            "idempotence : aucune écriture au second démarrage"
        );
    }

    #[tokio::test]
    async fn descriptions_are_updated_without_recreating_and_assignments_survive() {
        let f = Fake::conforming();
        f.roles
            .lock()
            .unwrap()
            .insert("backups.read".into(), Some("vieille".into()));
        f.assignments
            .lock()
            .unwrap()
            .insert("backups.read".into(), vec!["groupe-losc".into()]);
        assert_eq!(sync(&f).run().await, SyncState::Synchronized { changes: 1 });
        assert_eq!(f.writes_made(), vec!["update backups.read".to_string()]);
        assert_eq!(
            f.assignments.lock().unwrap()["backups.read"],
            vec!["groupe-losc".to_string()]
        );
    }

    #[tokio::test]
    async fn obsolete_roles_are_deleted_with_their_assignments_and_kept_ones_are_preserved() {
        let f = Fake::conforming();
        f.roles
            .lock()
            .unwrap()
            .insert("ancien.role".into(), Some("x".into()));
        f.assignments
            .lock()
            .unwrap()
            .insert("ancien.role".into(), vec!["g1".into()]);
        f.assignments
            .lock()
            .unwrap()
            .insert("crons.read".into(), vec!["g2".into()]);
        assert_eq!(sync(&f).run().await, SyncState::Synchronized { changes: 1 });
        assert_eq!(f.writes_made(), vec!["delete ancien.role".to_string()]);
        assert!(!f.assignments.lock().unwrap().contains_key("ancien.role"));
        assert_eq!(
            f.assignments.lock().unwrap()["crons.read"],
            vec!["g2".to_string()]
        );
    }

    #[tokio::test]
    async fn a_rename_is_a_deletion_plus_a_creation_without_transferring_assignments() {
        let f = Fake::conforming();
        f.roles.lock().unwrap().remove("diagram.read");
        f.roles
            .lock()
            .unwrap()
            .insert("diagramme.read".into(), Some("d".into()));
        f.assignments
            .lock()
            .unwrap()
            .insert("diagramme.read".into(), vec!["g".into()]);
        assert!(sync(&f).run().await.is_ok());
        assert_eq!(
            f.writes_made(),
            vec![
                "create diagram.read".to_string(),
                "delete diagramme.read".to_string()
            ]
        );
        assert!(f.assignments.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn incomplete_or_failed_reads_never_delete_anything() {
        let f = Fake::conforming();
        f.roles.lock().unwrap().insert("autre".into(), None);
        *f.incomplete.lock().unwrap() = true;
        let s = sync(&f);
        assert!(matches!(s.run().await, SyncState::Refused(_)));
        assert!(f.writes_made().is_empty());
        *f.incomplete.lock().unwrap() = false;
        *f.fail_list.lock().unwrap() = true;
        assert!(
            matches!(s.run().await, SyncState::Failed { ref stage, applied: 0, .. } if stage == "lecture")
        );
        assert!(f.writes_made().is_empty());
    }

    #[tokio::test]
    async fn wrong_target_stops_before_any_read_or_write() {
        let f = Fake::with(&[]);
        *f.bad_target.lock().unwrap() = true;
        let s = sync(&f);
        assert!(
            matches!(s.run().await, SyncState::Failed { ref stage, applied: 0, .. } if stage == "cible")
        );
        assert!(f.writes_made().is_empty());
    }

    #[tokio::test]
    async fn an_interruption_is_reported_as_partial_never_as_success_and_a_rerun_recovers() {
        for at in 1..=3 {
            let f = Fake::conforming();
            {
                let mut r = f.roles.lock().unwrap();
                r.remove("crons.read");
                r.remove("crons.operate");
                r.insert("obsolete".into(), None);
            }
            *f.fail_write_at.lock().unwrap() = Some(at);
            let s = sync(&f);
            let st = s.run().await;
            assert!(!st.is_ok(), "étape {at} : {st:?}");
            assert!(
                matches!(st, SyncState::Failed { applied, .. } if applied == at - 1),
                "{st:?}"
            );
            // l'ordre garantit qu'aucune suppression n'a eu lieu tant que les créations ne sont pas terminées
            if at <= 2 {
                assert!(f.roles.lock().unwrap().contains_key("obsolete"));
            }
            *f.fail_write_at.lock().unwrap() = None;
            assert!(s.run().await.is_ok(), "reprise sûre après l'étape {at}");
            assert!(!f.roles.lock().unwrap().contains_key("obsolete"));
        }
    }

    #[tokio::test]
    async fn a_newer_catalog_in_the_client_is_never_erased() {
        let f = Fake::conforming();
        {
            let mut r = f.roles.lock().unwrap();
            r.remove(&catalog::marker_name(catalog::CATALOG_VERSION));
            r.insert(catalog::marker_name(catalog::CATALOG_VERSION + 1), None);
            r.insert("role.du.futur".into(), None);
        }
        assert!(matches!(sync(&f).run().await, SyncState::Refused(_)));
        assert!(f.writes_made().is_empty());
        assert!(f.roles.lock().unwrap().contains_key("role.du.futur"));
    }

    #[tokio::test]
    async fn simultaneous_starts_do_not_both_write() {
        let f = Fake::with(&[]);
        let lock = Arc::new(LocalLock::default());
        let held = lock.try_acquire().await.unwrap().expect("verrou pris");
        let s = RoleSync::new(f.clone(), lock.clone());
        assert_eq!(s.run().await, SyncState::Skipped);
        assert!(f.writes_made().is_empty());
        drop(held);
        assert!(s.run().await.is_ok());
    }

    #[tokio::test]
    async fn a_state_not_conforming_after_writes_is_a_failure() {
        // Doublure qui ignore les créations : la relecture finale doit le détecter.
        struct Lossy(Arc<Fake>);
        #[async_trait]
        impl RoleAdmin for Lossy {
            async fn verify_target(&self) -> Result<(), SyncError> {
                self.0.verify_target().await
            }
            async fn list_roles(&self) -> Result<RoleInventory, SyncError> {
                self.0.list_roles().await
            }
            async fn create_role(&self, _: &RoleSpec) -> Result<(), SyncError> {
                Ok(())
            }
            async fn update_description(&self, n: &str, d: &str) -> Result<(), SyncError> {
                self.0.update_description(n, d).await
            }
            async fn delete_role(&self, n: &str) -> Result<(), SyncError> {
                self.0.delete_role(n).await
            }
        }
        let f = Fake::with(&[]);
        let s = RoleSync::new(Arc::new(Lossy(f)), Arc::new(LocalLock::default()));
        assert!(
            matches!(s.run().await, SyncState::Failed { ref stage, .. } if stage == "verification")
        );
    }

    #[tokio::test]
    async fn state_is_exposed() {
        let f = Fake::with(&[]);
        let s = sync(&f);
        assert_eq!(s.state(), SyncState::NeverRun);
        s.run().await;
        assert!(s.state().is_ok());
    }

    /// Nom, clé `deployer_default` et membres d'un groupe de la doublure.
    type FakeGroup = (String, Option<String>, Vec<String>);

    /// Doublure des groupes : nom, clé `deployer_default` et membres de chaque groupe de premier niveau.
    #[derive(Default)]
    struct FakeGroups {
        groups: Mutex<Vec<FakeGroup>>,
        created: Mutex<Vec<String>>,
        fail_create: Mutex<bool>,
        incomplete: Mutex<bool>,
        /// Rôles manquants à ajouter (une fois) aux groupes existants.
        missing: Mutex<usize>,
        profile_missing: Mutex<usize>,
    }

    #[async_trait]
    impl DefaultGroupAdmin for FakeGroups {
        async fn inventory(&self) -> Result<DefaultInventory, SyncError> {
            if *self.incomplete.lock().unwrap() {
                return Err(SyncError("lecture des groupes incomplète".into()));
            }
            let g = self.groups.lock().unwrap();
            Ok(DefaultInventory {
                keys: g.iter().filter_map(|(_, k, _)| k.clone()).collect(),
                names: g.iter().map(|(n, _, _)| n.clone()).collect(),
            })
        }
        async fn create(&self, group: &DefaultGroup) -> Result<(), SyncError> {
            if *self.fail_create.lock().unwrap() {
                return Err(SyncError("refus Keycloak".into()));
            }
            self.created.lock().unwrap().push(group.name.clone());
            self.groups
                .lock()
                .unwrap()
                .push((group.name.clone(), Some(group.key.into()), vec![]));
            Ok(())
        }
        async fn add_missing_roles(&self, _group: &DefaultGroup) -> Result<usize, SyncError> {
            Ok(std::mem::take(&mut *self.missing.lock().unwrap()))
        }
        async fn upgrade_profile_groups(&self, _p: &[DefaultGroup]) -> Result<usize, SyncError> {
            Ok(std::mem::take(&mut *self.profile_missing.lock().unwrap()))
        }
    }

    fn sync_with_groups(f: &Arc<Fake>, g: &Arc<FakeGroups>) -> RoleSync {
        sync(f).with_default_groups(g.clone())
    }

    #[tokio::test]
    async fn default_groups_are_created_after_the_catalogue_then_never_again() {
        let f = Fake::with(&[]);
        let g = Arc::new(FakeGroups::default());
        let s = sync_with_groups(&f, &g);
        let roles = catalog::catalog().len();
        assert_eq!(
            s.run().await,
            SyncState::Synchronized { changes: roles + 3 }
        );
        assert_eq!(
            *g.created.lock().unwrap(),
            [
                "Deployer | Viewer",
                "Deployer | Operator",
                "Deployer | Administrator"
            ]
        );
        assert_eq!(s.run().await, SyncState::Synchronized { changes: 0 });
        assert_eq!(
            g.created.lock().unwrap().len(),
            3,
            "idempotent : aucun doublon"
        );
    }

    #[tokio::test]
    async fn a_renamed_default_group_is_recognised_and_members_are_preserved() {
        let f = Fake::conforming();
        let g = Arc::new(FakeGroups::default());
        g.groups.lock().unwrap().push((
            "Nom changé à la main".into(),
            Some("viewer".into()),
            vec!["alice".into()],
        ));
        let s = sync_with_groups(&f, &g);
        assert_eq!(s.run().await, SyncState::Synchronized { changes: 2 });
        assert_eq!(
            *g.created.lock().unwrap(),
            ["Deployer | Operator", "Deployer | Administrator"]
        );
        let groups = g.groups.lock().unwrap();
        assert_eq!(
            groups[0].2,
            ["alice"],
            "membres intacts, groupe non modifié"
        );
    }

    #[tokio::test]
    async fn existing_default_groups_are_upgraded_by_adding_roles_only() {
        let f = Fake::conforming();
        let g = Arc::new(FakeGroups::default());
        for (n, k) in [
            ("Deployer | Viewer", "viewer"),
            ("Deployer | Operator", "operator"),
            ("Deployer | Administrator", "administrator"),
        ] {
            g.groups
                .lock()
                .unwrap()
                .push((n.into(), Some(k.into()), vec!["alice".into()]));
        }
        *g.missing.lock().unwrap() = 2;
        let s = sync_with_groups(&f, &g);
        assert_eq!(s.run().await, SyncState::Synchronized { changes: 2 });
        assert!(g.created.lock().unwrap().is_empty(), "aucun groupe recréé");
        assert_eq!(
            s.run().await,
            SyncState::Synchronized { changes: 0 },
            "idempotent"
        );
        assert!(
            g.groups.lock().unwrap().iter().all(|x| x.2 == ["alice"]),
            "membres intacts"
        );
    }

    #[tokio::test]
    async fn a_name_clash_without_the_technical_key_is_refused_without_writing() {
        let f = Fake::conforming();
        let g = Arc::new(FakeGroups::default());
        g.groups
            .lock()
            .unwrap()
            .push(("Deployer | Viewer".into(), None, vec![]));
        let s = sync_with_groups(&f, &g);
        assert!(matches!(
            s.run().await,
            SyncState::Failed { stage, applied: 0, .. } if stage == "groupes"
        ));
        assert!(g.created.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn group_errors_are_never_reported_as_success() {
        for (fail_create, incomplete) in [(true, false), (false, true)] {
            let f = Fake::conforming();
            let g = Arc::new(FakeGroups::default());
            *g.fail_create.lock().unwrap() = fail_create;
            *g.incomplete.lock().unwrap() = incomplete;
            let s = sync_with_groups(&f, &g);
            let r = s.run().await;
            assert!(
                matches!(&r, SyncState::Failed { stage, .. } if stage == "groupes"),
                "{r:?}"
            );
            assert!(!s.state().is_ok());
        }
    }

    #[tokio::test]
    async fn groups_are_skipped_when_the_catalogue_is_refused() {
        let f = Fake::with(&[]);
        *f.incomplete.lock().unwrap() = true;
        let g = Arc::new(FakeGroups::default());
        let s = sync_with_groups(&f, &g);
        assert!(!s.run().await.is_ok());
        assert!(g.created.lock().unwrap().is_empty());
    }
}
