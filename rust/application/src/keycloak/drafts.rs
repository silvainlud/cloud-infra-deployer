//! Brouillon des liens client Keycloak → ressource : un `keycloak.yaml` par fichier, accumulé jusqu'à la pull request (branche
//! `liens-keycloak/…`). Même mécanique que « Liens Coolify » (`ChangeSource` + `ComplianceService`) : rien n'est écrit dans le dépôt
//! hors pull request, ni dans Keycloak.

use super::ports::ConfigSource;
use super::service::{ajouter_entree, KeycloakService, LienError, LienPrepare};
use crate::compliance::{ChangeSource, LinkDraft, LinkDraftStore, Pending};
use crate::confirmations::FileChange;
use crate::{AppError, Clock};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use std::sync::Arc;

pub struct KeycloakLinkDrafts {
    service: Arc<KeycloakService>,
    store: Arc<dyn LinkDraftStore>,
    config: Arc<dyn ConfigSource>,
    clock: Arc<dyn Clock>,
}

impl KeycloakLinkDrafts {
    pub fn new(
        service: Arc<KeycloakService>,
        store: Arc<dyn LinkDraftStore>,
        config: Arc<dyn ConfigSource>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            service,
            store,
            config,
            clock,
        }
    }

    /// Ajoute le lien au brouillon (validé comme `preparer_lien` : le client est relu et reclassé). Retourne le changement préparé,
    /// avec le contenu cumulé du fichier si d'autres liens y sont déjà au brouillon.
    pub async fn ajouter(
        &self,
        realm: &str,
        client_id: &str,
        ressource: &str,
        par: &str,
    ) -> Result<LienPrepare, LienError> {
        let mut prep = self
            .service
            .preparer_lien(realm, client_id, ressource)
            .await?;
        let etiquette = format!("{realm}/{client_id}");
        let interne = |e: AppError| LienError::Interne(e.to_string());
        let existant = self
            .store
            .list()
            .map_err(interne)?
            .into_iter()
            .find(|d| d.fichier == prep.fichier);
        let mut stacks = vec![];
        let mut explications = vec![];
        let (base, content) = match existant {
            Some(d) if d.pr_url.is_none() => {
                if d.stacks.contains(&etiquette) {
                    return Err(LienError::DejaAuBrouillon {
                        fichier: prep.fichier.clone(),
                        par: d.by.clone(),
                        le: d.at.format("%d/%m/%Y %H:%M UTC").to_string(),
                    });
                }
                // Le brouillon doit encore partir du texte actuel du dépôt, sinon il est obsolète : à retirer d'abord.
                if d.base != prep.base {
                    return Err(LienError::FichierNonModifiable(format!(
                        "{} a changé dans le dépôt depuis le brouillon : retirez le brouillon de ce fichier puis recommencez",
                        prep.fichier
                    )));
                }
                stacks = d.stacks;
                explications = d.explications;
                let cumul =
                    ajouter_entree(&prep.fichier, ressource, Some(&d.content), &prep.entree)
                        .map_err(LienError::FichierNonModifiable)?;
                (d.base, cumul)
            }
            _ => (prep.base.clone(), prep.contenu.clone()),
        };
        stacks.push(etiquette.clone());
        explications.push(format!(
            "lien de `{etiquette}` à `{ressource}` (mode observe)"
        ));
        self.store
            .put(&LinkDraft {
                fichier: prep.fichier.clone(),
                stacks,
                base,
                content: content.clone(),
                explications,
                by: par.into(),
                at: self.clock.now(),
                pr_url: None,
            })
            .map_err(interne)?;
        prep.contenu = content;
        Ok(prep)
    }

    /// Aperçu : l'entrée complète et son rapport, **sans** rien mettre au brouillon.
    pub async fn apercu(
        &self,
        realm: &str,
        client_id: &str,
        ressource: &str,
    ) -> Result<LienPrepare, LienError> {
        self.service
            .preparer_lien(realm, client_id, ressource)
            .await
    }

    /// Retire le brouillon d'un fichier (tous ses liens en attente).
    pub fn retirer(&self, fichier: &str) -> Result<(), AppError> {
        self.store.remove(fichier)
    }

    /// Brouillons en attente (sans ceux déjà proposés).
    pub fn liste(&self) -> Result<Vec<LinkDraft>, AppError> {
        Ok(self
            .store
            .list()?
            .into_iter()
            .filter(|d| d.pr_url.is_none())
            .collect())
    }
}

#[async_trait]
impl ChangeSource for KeycloakLinkDrafts {
    fn id(&self) -> &'static str {
        "keycloak"
    }
    fn libelle(&self) -> &'static str {
        "Liens Keycloak"
    }

    async fn pending(&self) -> Result<Pending, AppError> {
        let mut out = Pending::default();
        let mut obsoletes = vec![];
        for d in self.store.list()? {
            if d.pr_url.is_some() {
                continue;
            }
            let actuel = self
                .config
                .lire_fichier(&d.fichier)
                .await
                .map_err(|e| AppError::Other(format!("{} : {e}", d.fichier)))?;
            if actuel != d.base {
                obsoletes.push(d.fichier);
                continue;
            }
            out.nombre += d.stacks.len();
            out.ids.push(d.fichier.clone());
            for e in &d.explications {
                out.notes.push_str(&format!("- `{}` : {e}\n", d.fichier));
            }
            out.changes.push(FileChange {
                path: d.fichier,
                before: d.base.unwrap_or_default(),
                after: d.content,
            });
        }
        if !obsoletes.is_empty() {
            out.erreur = Some(format!(
                "brouillon obsolète (le fichier a changé dans le dépôt) : {} ; retirez-le puis recommencez",
                obsoletes.join(", ")
            ));
        }
        Ok(out)
    }

    async fn mark_proposed(&self, ids: &[String], pr_url: &str) -> Result<(), AppError> {
        self.store.mark_proposed(ids, pr_url)
    }

    async fn last_pr(&self) -> Result<Option<(DateTime<Utc>, String)>, AppError> {
        Ok(self
            .store
            .list()?
            .into_iter()
            .filter_map(|d| d.pr_url.map(|u| (d.at, u)))
            .max_by_key(|(at, _)| *at))
    }
}
