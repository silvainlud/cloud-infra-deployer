//! Écriture des variables d'une ressource Coolify pour l'injection Keycloak (étape 5).
//!
//! La ressource (`data2/dozzle`) est résolue par son `.coolify.yaml` (équipe, uuid, type `application` ou `service`) ; le jeton de l'équipe
//! est `COOLIFY_<ÉQUIPE>_TOKEN` (celui du déploiement). Seules les variables **de la ressource** sont touchées, jamais les variables
//! partagées. Aucun redéploiement. Forme de l'API (POST/PATCH `…/envs`, `is_preview`, `is_literal`, `is_runtime`, `is_buildtime`) :
//! d'après la documentation de Coolify, **non vérifiée contre un vrai Coolify** (testée sur un faux serveur).

use crate::coolify_deployer::HttpCoolifyDeployer;
use crate::coolify_http::team_env_keys;
use async_trait::async_trait;
use deployer_application::deploy::CoolifyError;
use deployer_application::keycloak::{
    Constat, CoolifyVariables, EtatVariable, KeycloakError, RessourceCoolify,
};
use deployer_application::ports::InfraRepo;
use deployer_domain::coolify_link::LinkDoc;
use deployer_domain::keycloak::Secret;
use serde::Deserialize;
use std::sync::Arc;

type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct CoolifyEnvs {
    repo: Arc<dyn InfraRepo>,
    env: EnvFn,
    envs_path: String,
}

#[derive(Deserialize)]
struct EnvVar {
    key: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    is_preview: bool,
    #[serde(default)]
    is_shown_once: bool,
    #[serde(default)]
    is_sensitive: bool,
}

struct Cible {
    client: HttpCoolifyDeployer,
    chemin: String,
    ressource: RessourceCoolify,
}

fn kc(e: CoolifyError) -> KeycloakError {
    KeycloakError::Autre(e.to_string())
}

impl CoolifyEnvs {
    pub fn new(repo: Arc<dyn InfraRepo>, env: EnvFn, envs_path: &str) -> Self {
        Self {
            repo,
            env,
            envs_path: envs_path.into(),
        }
    }

    /// Résout `serveur/stack` en client Coolify de l'équipe et chemin des variables.
    async fn cible(&self, ressource: &str) -> Result<Cible, KeycloakError> {
        let fichiers = self
            .repo
            .link_files()
            .await
            .map_err(|e| KeycloakError::Autre(e.to_string()))?;
        let f = fichiers
            .iter()
            .find(|f| f.dir == ressource)
            .ok_or_else(|| KeycloakError::Autre(format!("{ressource} : aucun .coolify.yaml")))?;
        let doc = LinkDoc::parse(&f.text).map_err(KeycloakError::Autre)?;
        let res = doc.ressources.get(".").ok_or_else(|| {
            KeycloakError::Autre(format!(
                "{ressource} : ressource « . » absente du .coolify.yaml"
            ))
        })?;
        let (url, token) = team_env_keys(&doc.coolify)
            .into_iter()
            .find_map(|k| {
                Some((
                    (self.env)(&format!("COOLIFY_{k}_URL"))?,
                    (self.env)(&format!("COOLIFY_{k}_TOKEN"))?,
                ))
            })
            .ok_or_else(|| {
                KeycloakError::Autre(format!(
                    "équipe {} : COOLIFY_<ÉQUIPE>_URL / _TOKEN non définis",
                    doc.coolify
                ))
            })?;
        let client = HttpCoolifyDeployer::new(&url, &token, &self.envs_path);
        let chemin = match res.kind.as_str() {
            "application" => client.envs_path_for(&res.uuid),
            "service" => format!("/api/v1/services/{}/envs", res.uuid),
            autre => {
                return Err(KeycloakError::Autre(format!(
                    "{ressource} : type {autre} sans variables prises en charge"
                )))
            }
        };
        let ressource = RessourceCoolify {
            equipe: doc.coolify.clone(),
            uuid: res.uuid.clone(),
            kind: res.kind.clone(),
            nom: res.nom.clone(),
        };
        Ok(Cible {
            client,
            chemin,
            ressource,
        })
    }

    async fn lire(c: &Cible) -> Result<Vec<EnvVar>, KeycloakError> {
        let data = c
            .client
            .call("lecture variables", reqwest::Method::GET, &c.chemin, None)
            .await
            .map_err(kc)?;
        serde_json::from_slice(&data)
            .map_err(|_| KeycloakError::Autre("variables : réponse illisible".into()))
    }
}

#[async_trait]
impl CoolifyVariables for CoolifyEnvs {
    /// Constat sur la variable de la ressource. Une valeur absente de la réponse (`value` null) pour une variable présente = valeur masquée
    /// par Coolify (`read:sensitive` manquant, `is_shown_once`) : jamais interprétée comme « absente ». Les variables `is_preview` ne comptent pas.
    async fn etat(
        &self,
        ressource: &str,
        variable: &str,
        voulu: Option<&Secret>,
    ) -> Result<Constat, KeycloakError> {
        let c = self.cible(ressource).await?;
        let liste = Self::lire(&c).await?;
        let (mut hors_preview, mut preview) = (vec![], false);
        for e in liste.iter().filter(|e| e.key == variable) {
            if e.is_preview {
                preview = true;
            } else {
                hors_preview.push(e);
            }
        }
        let (etat, motif) = if hors_preview.is_empty() {
            let proche = liste
                .iter()
                .any(|e| !e.is_preview && e.key.eq_ignore_ascii_case(variable));
            let m = if preview {
                "absente (seule une variable « preview » de ce nom existe)".to_string()
            } else if proche {
                "absente sous ce nom exact (une variable de même nom existe avec une autre casse)"
                    .to_string()
            } else {
                format!(
                    "absente des {} variable(s) de la ressource interrogée",
                    liste.len()
                )
            };
            (EtatVariable::Absent, m)
        } else {
            // plusieurs entrées (build/runtime) : une valeur lisible identique suffit
            let lisibles: Vec<&&EnvVar> =
                hors_preview.iter().filter(|e| e.value.is_some()).collect();
            match voulu {
                None => (
                    EtatVariable::NonVerifiable,
                    "présente ; valeur voulue non calculable".into(),
                ),
                Some(w) if lisibles.is_empty() => {
                    let _ = w;
                    (EtatVariable::Illisible, "présente, mais Coolify masque la valeur (droit read:sensitive du jeton ou variable « affichée une fois »)".into())
                }
                Some(w)
                    if lisibles.iter().any(|e| {
                        Secret::new(e.value.clone().unwrap_or_default()).constant_time_eq(w)
                    }) =>
                {
                    (EtatVariable::Ok, "présente et identique".into())
                }
                Some(_)
                    if hors_preview.iter().all(|e| {
                        (e.is_shown_once || e.is_sensitive)
                            && e.value.as_deref().unwrap_or("").is_empty()
                    }) =>
                {
                    (
                        EtatVariable::Illisible,
                        "présente, valeur vide ou masquée par Coolify".into(),
                    )
                }
                Some(_) => (EtatVariable::Divergent, "présente et différente".into()),
            }
        };
        Ok(Constat {
            etat,
            ressource: c.ressource,
            motif,
        })
    }

    async fn ecrire(
        &self,
        ressource: &str,
        variable: &str,
        valeur: &Secret,
        _secret: bool,
    ) -> Result<(), KeycloakError> {
        let c = self.cible(ressource).await?;
        let existe = Self::lire(&c)
            .await?
            .iter()
            .any(|e| e.key == variable && !e.is_preview);
        let methode = if existe {
            reqwest::Method::PATCH
        } else {
            reqwest::Method::POST
        };
        // `is_shown_once` n'est volontairement pas posé : Coolify ne renverrait plus la valeur et l'état ok/divergent serait inobservable.
        let corps = serde_json::json!({
            "key": variable, "value": valeur.expose(), "is_preview": false,
            "is_literal": true, "is_runtime": true, "is_buildtime": false,
        });
        c.client
            .call("écriture variable", methode, &c.chemin, Some(corps))
            .await
            .map(|_| ())
            .map_err(kc)
    }
}
