//! Surface Coolify du redémarrage de clusters : redémarrer, déployer, lire l'état d'une ressource **désignée par une définition valide**.
//! Aucune autre route n'est appelée. Un jeton par équipe (`COOLIFY_<NOM>_TOKEN`), jamais journalisé : les erreurs sont celles de
//! `CoolifyError` (le message n'est jamais repris tel quel par l'application, voir `CoolifyError::summary`).
//!
//! **À vérifier sur Coolify 4.7.13** : méthode et réponse de `restart`, champ de l'API pour « Automatic Deploy », forme de la liste des
//! déploiements en cours. Les formes ci-dessous sont celles documentées de l'API v4 ; chaque écart se corrige ici, nulle part ailleurs.

use crate::coolify_deployer::HttpCoolifyDeployer;
use async_trait::async_trait;
use deployer_application::cluster::{CoolifyCluster, Liaison, StatutRessource};
use deployer_application::deploy::{CoolifyDeployer, CoolifyDeployment, CoolifyError};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct HttpCoolifyCluster {
    equipes: BTreeMap<String, Arc<HttpCoolifyDeployer>>,
}

fn echappe(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

impl HttpCoolifyCluster {
    /// `equipes` : nom d'équipe (suffixe de `COOLIFY_<NOM>_*`) → client. Une équipe absente donne une erreur claire à l'appel.
    pub fn new(equipes: BTreeMap<String, Arc<HttpCoolifyDeployer>>) -> Self {
        Self { equipes }
    }

    fn client(&self, l: &Liaison) -> Result<&Arc<HttpCoolifyDeployer>, CoolifyError> {
        crate::coolify_http::team_env_keys(&l.equipe)
            .iter()
            .find_map(|equipe| {
                self.equipes
                    .get(equipe)
                    .or_else(|| self.equipes.get(&equipe.to_lowercase()))
            })
            .ok_or_else(|| {
                CoolifyError::Other(format!(
                    "équipe Coolify {} non configurée (COOLIFY_{}_URL / _TOKEN)",
                    l.equipe, l.equipe
                ))
            })
    }

    /// Route de la ressource selon son type : seuls `application`, `service` et `database` sont admis.
    fn chemin(l: &Liaison) -> Result<String, CoolifyError> {
        let dir = match l.kind.as_str() {
            "application" => "applications",
            "service" => "services",
            "database" => "databases",
            autre => {
                return Err(CoolifyError::Other(format!(
                    "type de ressource Coolify non pris en charge : {autre}"
                )))
            }
        };
        Ok(format!("/api/v1/{dir}/{}", echappe(&l.uuid)))
    }
}

/// « Automatic Deploy » : l'API v4 le publie comme `is_auto_deploy_enabled` (parfois sous `settings` : c'est un réglage de l'application, pas
/// un champ de la ressource). Renvoie la valeur, ou la cause précise de son absence (route interrogée, champ manquant, valeur inattendue).
fn deploiement_auto(v: &serde_json::Value, chemin: &str) -> (Option<bool>, Option<String>) {
    const CHAMP: &str = "is_auto_deploy_enabled";
    let trouve = v.get(CHAMP).or_else(|| v.get("settings")?.get(CHAMP));
    match trouve {
        Some(serde_json::Value::Bool(b)) => (Some(*b), None),
        Some(serde_json::Value::Number(n)) if n.as_i64().is_some_and(|x| x == 0 || x == 1) => {
            (Some(n.as_i64() == Some(1)), None)
        }
        Some(serde_json::Value::Null) => (
            None,
            Some(format!("champ {CHAMP} nul dans la réponse de GET {chemin}")),
        ),
        Some(_) => (
            None,
            Some(format!(
                "champ {CHAMP} de GET {chemin} de type inattendu (booléen attendu)"
            )),
        ),
        None => (
            None,
            Some(format!(
                "champ {CHAMP} absent de la réponse de GET {chemin} (Coolify ne l'expose pas pour cette ressource)"
            )),
        ),
    }
}

#[async_trait]
impl CoolifyCluster for HttpCoolifyCluster {
    async fn redemarrer(&self, l: &Liaison) -> Result<Option<String>, CoolifyError> {
        #[derive(Deserialize, Default)]
        struct R {
            #[serde(default)]
            deployment_uuid: Option<String>,
        }
        let c = self.client(l)?;
        let path = format!("{}/restart", Self::chemin(l)?);
        let mut r = c
            .call("redémarrage", reqwest::Method::POST, &path, None)
            .await;
        // L'API documentée a varié (GET puis POST) : repli sur GET si POST est refusé (404/405), comme pour le déploiement.
        if matches!(
            &r,
            Err(CoolifyError::Http {
                code: 404 | 405,
                ..
            })
        ) {
            r = c
                .call("redémarrage", reqwest::Method::GET, &path, None)
                .await;
        }
        let data = r?;
        let rep: R = serde_json::from_slice(&data).unwrap_or_default();
        Ok(rep.deployment_uuid.filter(|u| !u.is_empty()))
    }

    async fn statut_deploiement(
        &self,
        l: &Liaison,
        deploiement: &str,
    ) -> Result<CoolifyDeployment, CoolifyError> {
        self.client(l)?.deployment(deploiement).await
    }

    async fn statut_ressource(&self, l: &Liaison) -> Result<StatutRessource, CoolifyError> {
        let c = self.client(l)?;
        let chemin = Self::chemin(l)?;
        let data = c
            .call("état de la ressource", reqwest::Method::GET, &chemin, None)
            .await?;
        let v: serde_json::Value = serde_json::from_slice(&data)
            .map_err(|_| CoolifyError::Other("état de la ressource: réponse illisible".into()))?;
        let texte = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
        let statut = texte("status")
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                CoolifyError::Other(format!(
                    "état de la ressource : champ status absent ou invalide dans GET {chemin}"
                ))
            })?;
        let (auto, cause) = deploiement_auto(&v, &chemin);
        Ok(StatutRessource {
            statut,
            commit: texte("git_commit_sha").filter(|s| !s.is_empty() && s != "HEAD"),
            deploiement_auto: auto,
            deploiement_auto_cause: cause,
        })
    }

    async fn deploiements_en_cours(&self, l: &Liaison) -> Result<usize, CoolifyError> {
        let c = self.client(l)?;
        let data = c
            .call(
                "déploiements en cours",
                reqwest::Method::GET,
                "/api/v1/deployments",
                None,
            )
            .await?;
        let v: serde_json::Value = serde_json::from_slice(&data)
            .map_err(|_| CoolifyError::Other("déploiements en cours: réponse illisible".into()))?;
        let liste = v.as_array().cloned().unwrap_or_default();
        Ok(liste
            .iter()
            .filter(|d| {
                ["application_uuid", "resource_uuid", "uuid"]
                    .iter()
                    .any(|k| d.get(k).and_then(|x| x.as_str()) == Some(l.uuid.as_str()))
            })
            .filter(|d| {
                matches!(
                    d.get("status").and_then(|s| s.as_str()),
                    Some("queued" | "in_progress")
                )
            })
            .count())
    }
}
