//! Sources des logos à publier : clients déclarés dans les `keycloak.yaml` (gérés et observés) et image retenue pour chacun
//! (voir `logo::resoudre_source`, qui partage sa résolution avec l'écriture de `logoUri`).

use async_trait::async_trait;
use deployer_application::keycloak::{
    KeycloakError, KeycloakReader, KeycloakService, LogoKeycloak,
};
use deployer_application::logos::{CibleLogo, Classement, SourceLogo, SourceLogos};
use deployer_domain::keycloak::logo_declare_et_stack_depuis;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub struct SourceLogosKeycloak {
    keycloak: Arc<KeycloakService>,
    reader: Arc<dyn KeycloakReader>,
    racine: Option<std::path::PathBuf>,
    cdn: String,
    http: reqwest::Client,
}

impl SourceLogosKeycloak {
    pub fn new(
        keycloak: Arc<KeycloakService>,
        reader: Arc<dyn KeycloakReader>,
        racine: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            keycloak,
            reader,
            racine,
            cdn: deployer_domain::keycloak::ICONS_CDN.to_string(),
            http: crate::logo::client(),
        }
    }
}

#[async_trait]
impl SourceLogos for SourceLogosKeycloak {
    async fn cibles(&self) -> Result<Vec<CibleLogo>, String> {
        let (_, stacks, problemes) = self.keycloak.liens().await;
        if stacks.is_empty() && !problemes.is_empty() {
            return Err(format!(
                "keycloak.yaml illisibles : {}",
                problemes.join(" ; ")
            ));
        }
        let mut vues = BTreeSet::new();
        let mut v = vec![];
        for s in &stacks {
            for c in &s.contenu.clients {
                if !vues.insert((c.realm.clone(), c.client_id.clone())) {
                    continue; // doublon déclaré : signalé ailleurs, une seule publication
                }
                let (declare, stack) = logo_declare_et_stack_depuis(c, &s.fichier);
                v.push(CibleLogo {
                    realm: c.realm.clone(),
                    client_id: c.client_id.clone(),
                    declare,
                    stack,
                    observe: c.observe(),
                });
            }
        }
        v.sort_by(|a, b| (&a.realm, &a.client_id).cmp(&(&b.realm, &b.client_id)));
        Ok(v)
    }

    async fn resoudre(&self, cibles: &[CibleLogo]) -> Vec<Result<Option<SourceLogo>, String>> {
        // un appel par realm : logos posés dans Keycloak ; un realm illisible rend la source incertaine (jamais un « sans image »)
        let mut par_realm: BTreeMap<String, Result<BTreeMap<String, LogoKeycloak>, KeycloakError>> =
            BTreeMap::new();
        for r in cibles
            .iter()
            .map(|c| c.realm.clone())
            .collect::<BTreeSet<_>>()
        {
            let lus = self.reader.logos(&r).await;
            par_realm.insert(r, lus);
        }
        let mut sorties = Vec::with_capacity(cibles.len());
        for c in cibles {
            let kc = match &par_realm[&c.realm] {
                Ok(m) => m.get(&c.client_id),
                Err(e) => {
                    sorties.push(Err(format!(
                        "realm {} : logos Keycloak illisibles : {e}",
                        c.realm
                    )));
                    continue;
                }
            };
            sorties.push(
                crate::logo::resoudre_source(&self.http, self.racine.as_deref(), &self.cdn, c, kc)
                    .await,
            );
        }
        sorties
    }

    async fn classement(&self) -> Result<Classement, String> {
        let inv = self
            .keycloak
            .inventaire()
            .await
            .map_err(|e| format!("inventaire Keycloak illisible : {e}"))?;
        let mut c = Classement::default();
        for r in inv.realms {
            if r.erreur.is_some() {
                continue; // realm illisible : ses clients restent « classement inconnu », aucune suppression
            }
            c.realms_lus.insert(r.realm.clone());
            for l in r.clients {
                if l.classe.est_systeme() {
                    c.systemes.insert((r.realm.clone(), l.client.client_id));
                }
            }
        }
        Ok(c)
    }
}
