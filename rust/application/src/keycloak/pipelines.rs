use super::drafts::KeycloakLinkDrafts;
use super::service::{ConfirmationSuppression, ImpactSuppression, KeycloakService, LienError};
use crate::compliance::ComplianceService;
use crate::confirmations::ProposeError;
use crate::pipelines::{parallel_key, Pipeline, RunContext, StepOutcome};
use crate::task_pipelines::refusal;
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::keycloak::{
    realm_valide, PIPELINE_LECTURE, PIPELINE_LIEN, PIPELINE_LIEN_PR, PIPELINE_LIEN_RETRAIT,
    PIPELINE_RESYNC,
};
use deployer_domain::{Finding, InputSpec, PipelineSpec, Report, Severity};
use serde_json::{json, Value};
use std::sync::Arc;

/// Inventaire en lecture seule : clients de chaque realm couvert, classés. Ouverte au rôle lecteur. **Interface uniquement** (audience
/// par défaut) : le routeur exposé à GitHub ne la lance jamais.
pub struct KeycloakReadPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakReadPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_LECTURE.into(),
            title: "Lecture des clients Keycloak".into(),
            description: "Lit les clients de chaque realm couvert et les classe (système, géré, non lié, à examiner). Lecture seule, depuis l'interface uniquement.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![],
        }
    }
    fn open_to_viewers(&self) -> bool {
        true
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        parallel_key(PIPELINE_LECTURE)
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let r = ctx
            .step_with("Lecture de Keycloak", async {
                match self.service.inventaire().await {
                    Ok(inv) => {
                        let n: usize = inv.realms.iter().map(|r| r.clients.len()).sum();
                        let ko = inv.realms.iter().filter(|r| r.erreur.is_some()).count();
                        let detail = format!(
                            "{} realm(s), {n} client(s), {ko} realm(s) illisible(s)",
                            inv.realms.len()
                        );
                        let o = if ko > 0 && n == 0 {
                            StepOutcome::failed(detail)
                        } else {
                            StepOutcome::ok(detail)
                        };
                        Ok((Ok(inv), o))
                    }
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        let steps = ctx.steps.lock().unwrap().clone();
        Ok(match r {
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
            Ok(inv) => {
                let mut findings: Vec<Finding> = inv
                    .problemes
                    .iter()
                    .map(|p| {
                        Finding::new("keycloak-configuration", Severity::Warning, "", p.clone())
                    })
                    .collect();
                for r in &inv.realms {
                    if let Some(e) = &r.erreur {
                        findings.push(Finding::new(
                            "keycloak-realm-illisible",
                            Severity::Error,
                            r.realm.clone(),
                            e.clone(),
                        ));
                    }
                }
                let n: usize = inv.realms.iter().map(|r| r.clients.len()).sum();
                Report {
                    summary: format!("{n} client(s) lu(s) dans {} realm(s)", inv.realms.len()),
                    steps,
                    findings,
                    result: json!({"mode": self.service.mode, "inventaire": inv}),
                }
            }
        })
    }
}

/// Ajoute au brouillon le lien d'un client non lié à une ressource (entrée `mode: observe` du `keycloak.yaml` de la stack). N'écrit ni
/// Keycloak ni le dépôt : seule la pull request (`keycloak-lien-pull-request`) modifie cloud-infra. Réservée à l'opérateur Keycloak
/// (contrôlé à l'admission web).
pub struct KeycloakLinkPipeline {
    pub drafts: Arc<KeycloakLinkDrafts>,
}

#[async_trait]
impl Pipeline for KeycloakLinkPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_LIEN.into(),
            title: "Ajouter un lien client Keycloak au brouillon".into(),
            description: "Ajoute au brouillon l'entrée mode observe du client dans le keycloak.yaml de la stack. Rien n'est écrit dans Keycloak ni dans le dépôt (seule la pull request le modifie) ; un client système, géré, à examiner ou déjà déclaré est refusé.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![
                InputSpec::new("realm", "string", true, "Realm du client."),
                InputSpec::new("client_id", "string", true, "clientId Keycloak."),
                InputSpec::new("ressource", "string", true, "Ressource du catalogue (ex. project/bield)."),
                InputSpec::new("apercu", "boolean", false, "Vrai : prépare l'entrée complète et son rapport sans rien mettre au brouillon."),
            ],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let v = crate::pipelines::validate_inputs(&self.spec().inputs, params)?;
        let mut pb = vec![];
        let champ = |n: &str| v.get(n).and_then(Value::as_str).unwrap_or("");
        if !realm_valide(champ("realm")) {
            pb.push("realm : nom non admis".into());
        }
        for n in ["client_id", "ressource"] {
            let s = champ(n);
            if s.is_empty() || s.len() > 200 || s.chars().any(|c| c.is_control()) {
                pb.push(format!("{n} : valeur non admise"));
            }
        }
        if pb.is_empty() {
            Ok(v)
        } else {
            Err(pb)
        }
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let p = ctx.params().clone();
        let champ = |n: &str| p.get(n).and_then(Value::as_str).unwrap_or("").to_string();
        let (realm, client_id, ressource) =
            (champ("realm"), champ("client_id"), champ("ressource"));
        let par = ctx.actor();
        let apercu = p.get("apercu").and_then(Value::as_bool).unwrap_or(false);
        let r: Result<_, LienError> = ctx
            .step_with(
                if apercu {
                    "Aperçu de l'entrée"
                } else {
                    "Ajout au brouillon"
                },
                async {
                    let res = if apercu {
                        self.drafts.apercu(&realm, &client_id, &ressource).await
                    } else {
                        self.drafts
                            .ajouter(&realm, &client_id, &ressource, &par)
                            .await
                    };
                    match res {
                        Ok(l) => {
                            let d = format!("{realm}/{client_id} → {}", l.fichier);
                            Ok((Ok(l), StepOutcome::ok(d)))
                        }
                        Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                    }
                },
            )
            .await?;
        Ok(match r {
            Ok(l) => Report {
                summary: format!(
                    "{}/{} : changement prêt dans {}",
                    l.realm, l.client_id, l.fichier
                ),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"lien": l}),
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}

/// Resynchronise le `keycloak.yaml` d'un client lié d'après l'instance Keycloak (sens inverse du plan). Trois étapes : `ecarts` (lecture
/// seule), `apercu` (diff du fichier avec les écarts choisis, rien n'est mis au brouillon), `brouillon` (met le changement au brouillon
/// du fichier ; seule la pull request modifie cloud-infra). N'écrit jamais dans Keycloak. Opérateur Keycloak.
pub struct KeycloakResyncPipeline {
    pub drafts: Arc<KeycloakLinkDrafts>,
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakResyncPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_RESYNC.into(),
            title: "Resynchroniser un keycloak.yaml d'après Keycloak".into(),
            description: "Compare l'entrée d'un client lié avec le client réel et propose les écarts ; les écarts choisis modifient le bloc du client dans le brouillon (puis la pull request). Rien n'est écrit dans Keycloak ni directement dans le dépôt ; un client système est refusé.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![
                InputSpec::new("realm", "string", true, "Realm du client."),
                InputSpec::new("client_id", "string", true, "clientId Keycloak d'un client déjà lié."),
                InputSpec::new("etape", "string", false, "ecarts (défaut), apercu ou brouillon."),
                InputSpec::new("ecarts", "array", false, "Clés des écarts à appliquer (apercu, brouillon)."),
            ],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let v = crate::pipelines::validate_inputs(&self.spec().inputs, params)?;
        let mut pb = vec![];
        let champ = |n: &str| v.get(n).and_then(Value::as_str).unwrap_or("");
        if !realm_valide(champ("realm")) {
            pb.push("realm : nom non admis".into());
        }
        let c = champ("client_id");
        if c.is_empty() || c.len() > 200 || c.chars().any(|x| x.is_control()) {
            pb.push("client_id : valeur non admise".into());
        }
        let etape = v.get("etape").and_then(Value::as_str).unwrap_or("ecarts");
        if !["ecarts", "apercu", "brouillon"].contains(&etape) {
            pb.push("etape : ecarts, apercu ou brouillon attendu".into());
        }
        let ecarts = v.get("ecarts").filter(|l| !l.is_null());
        if let Some(l) = ecarts {
            if !l.as_array().is_some_and(|a| {
                a.len() <= 500 && a.iter().all(|x| x.as_str().is_some_and(|t| t.len() <= 400))
            }) {
                pb.push("ecarts : liste de chaînes attendue".into());
            }
        }
        if etape != "ecarts"
            && ecarts
                .and_then(Value::as_array)
                .is_none_or(|a| a.is_empty())
        {
            pb.push("ecarts : au moins un écart à appliquer".into());
        }
        if pb.is_empty() {
            Ok(v)
        } else {
            Err(pb)
        }
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let p = ctx.params().clone();
        let champ = |n: &str| p.get(n).and_then(Value::as_str).unwrap_or("").to_string();
        let (realm, client_id) = (champ("realm"), champ("client_id"));
        let etape = p
            .get("etape")
            .and_then(Value::as_str)
            .unwrap_or("ecarts")
            .to_string();
        let cles: Vec<String> = p
            .get("ecarts")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let par = ctx.actor();
        let titre = match etape.as_str() {
            "apercu" => "Aperçu du fichier resynchronisé",
            "brouillon" => "Ajout de la resynchronisation au brouillon",
            _ => "Lecture des écarts avec Keycloak",
        };
        let r: Result<Value, LienError> = ctx
            .step_with(titre, async {
                let res: Result<(Value, String), LienError> = match etape.as_str() {
                    "apercu" => self
                        .drafts
                        .apercu_resync(&realm, &client_id, &cles)
                        .await
                        .map(|r| {
                            let d = format!("{} → {}", r.ecarts.len(), r.fichier);
                            (json!({"resync": r}), d)
                        }),
                    "brouillon" => self
                        .drafts
                        .ajouter_resync(&realm, &client_id, &cles, &par, "operateur-keycloak")
                        .await
                        .map(|r| {
                            let d = format!("{} → {}", r.ecarts.len(), r.fichier);
                            (json!({"resync": r}), d)
                        }),
                    _ => self
                        .service
                        .resync_ecarts(&realm, &client_id)
                        .await
                        .map(|r| {
                            let d = format!("{} écart(s) dans {}", r.ecarts.len(), r.fichier);
                            (json!({"ecarts": r}), d)
                        }),
                };
                match res {
                    Ok((v, d)) => Ok((Ok(v), StepOutcome::ok(d))),
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        Ok(match r {
            Ok(v) => Report {
                summary: format!("{realm}/{client_id} : {etape} prêt"),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: v,
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}

/// Retire du brouillon tous les liens en attente d'un `keycloak.yaml`.
pub struct KeycloakLinkRemovePipeline {
    pub drafts: Arc<KeycloakLinkDrafts>,
}

#[async_trait]
impl Pipeline for KeycloakLinkRemovePipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_LIEN_RETRAIT.into(),
            title: "Retirer un fichier du brouillon des liens Keycloak".into(),
            description: "Retire du brouillon les liens en attente d'un keycloak.yaml. Rien n'est écrit dans Keycloak ni dans le dépôt.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![InputSpec::new("fichier", "string", true, "Chemin du keycloak.yaml (src/<serveur>/<stack>/keycloak.yaml).")],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let v = crate::pipelines::validate_inputs(&self.spec().inputs, params)?;
        let f = v.get("fichier").and_then(Value::as_str).unwrap_or("");
        let p: Vec<&str> = f.split('/').collect();
        let ok = (4..=7).contains(&p.len())
            && p[0] == "src"
            && p[p.len() - 1] == "keycloak.yaml"
            && p[1..p.len() - 1].iter().all(|c| {
                !c.is_empty()
                    && !c.starts_with('.')
                    && c.chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
            });
        if ok {
            Ok(v)
        } else {
            Err(vec!["fichier : chemin non admis".into()])
        }
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let f = ctx
            .params()
            .get("fichier")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        ctx.step_with("Retrait du brouillon", async {
            Ok(((), StepOutcome::ok(f.clone())))
        })
        .await?;
        self.drafts.retirer(&f)?;
        Ok(Report {
            summary: format!("brouillon de {f} retiré"),
            steps: ctx.steps.lock().unwrap().clone(),
            findings: vec![],
            result: json!({"fichier": f}),
        })
    }
}

/// Propose en une pull request (branche `liens-keycloak/…`) les liens du brouillon. Seule voie d'écriture vers cloud-infra.
pub struct KeycloakLinkPrPipeline {
    pub service: Arc<ComplianceService>,
}

#[async_trait]
impl Pipeline for KeycloakLinkPrPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_LIEN_PR.into(),
            title: "Pull request des liens Keycloak".into(),
            description: "Propose en une pull request (branche liens-keycloak/…) les liens client Keycloak du brouillon (keycloak.yaml). Aucune écriture dans Keycloak.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let by = ctx.actor();
        let r = self.service.propose(&by).await;
        ctx.step_with("Pull request des liens Keycloak", async {
            let o = match &r {
                Ok(pr) => StepOutcome::ok(format!("pull request #{} : {}", pr.number, pr.url)),
                Err(ProposeError::Refused(m)) | Err(ProposeError::Remote(m)) => {
                    StepOutcome::failed(m.clone())
                }
                Err(ProposeError::App(e)) => StepOutcome::failed(e.to_string()),
            };
            Ok(((), o))
        })
        .await?;
        match r {
            Ok(pr) => Ok(Report {
                summary: format!("pull request #{} créée : {}", pr.number, pr.url),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"url": pr.url, "numero": pr.number, "branche": pr.branch}),
            }),
            Err(ProposeError::Refused(m)) => Ok(refusal(ctx, "proposition_impossible", 409, m)),
            Err(ProposeError::Remote(m)) => Ok(refusal(ctx, "github_indisponible", 502, m)),
            Err(ProposeError::App(e)) => Err(e),
        }
    }
}

/// Plan sans écriture : valide le dépôt, lit Keycloak et dit ce qui serait fait (empreinte, expiration 15 min). Opérateur Keycloak.
pub struct KeycloakPlanPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakPlanPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: deployer_domain::keycloak::PIPELINE_PLAN.into(),
            title: "Plan des clients Keycloak (sans écriture)".into(),
            description: "Valide les keycloak.yaml du clone, lit les clients de chaque realm concerné et calcule ce qui serait créé ou mis à jour. Rien n'est écrit ; le plan expire après 15 minutes.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        parallel_key(deployer_domain::keycloak::PIPELINE_PLAN)
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let r = ctx
            .step_with("Calcul du plan", async {
                match self.service.planifier().await {
                    Ok(p) => {
                        let d = format!(
                            "{} ligne(s), {} changement(s), empreinte {}",
                            p.lignes.len(),
                            p.changements(),
                            &p.empreinte[..12]
                        );
                        Ok((Ok(p), StepOutcome::ok(d)))
                    }
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        Ok(match r {
            Ok(p) => Report {
                summary: format!(
                    "plan : {} changement(s), valable jusqu'à {}",
                    p.changements(),
                    p.expire_a.format("%H:%M:%S")
                ),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"plan": p}),
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}

/// Applique **un plan précis** (voir `KeycloakService::appliquer`). Refusée hors mode `ecriture`. Opérateur Keycloak.
pub struct KeycloakApplyPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakApplyPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: deployer_domain::keycloak::PIPELINE_APPLICATION.into(),
            title: "Appliquer un plan Keycloak".into(),
            description: "Applique le plan désigné par son empreinte (créations et mises à jour de clients gérés seulement). Exige DEPLOYER_KEYCLOAK_MODE=ecriture, un plan non expiré, jamais appliqué et inchangé ; relit chaque client avant d'écrire ; journalise dans l'audit chaîné.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![
                InputSpec::new("empreinte", "string", true, "Empreinte du plan à appliquer."),
                InputSpec::new("confirmation_forte", "boolean", false, "Requise au-delà du seuil de validation supplémentaire."),
                InputSpec::new("lignes", "array", false, "Identifiants (realm/client_id) des lignes à appliquer ; absent = toutes les lignes applicables."),
            ],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let v = crate::pipelines::validate_inputs(&self.spec().inputs, params)?;
        let e = v.get("empreinte").and_then(Value::as_str).unwrap_or("");
        let mut problemes = vec![];
        if !(e.len() == 64 && e.chars().all(|c| c.is_ascii_hexdigit())) {
            problemes.push("empreinte : 64 caractères hexadécimaux attendus".to_string());
        }
        if let Some(l) = v.get("lignes").filter(|l| !l.is_null()) {
            if !l.as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
                problemes.push("lignes : liste de chaînes (realm/client_id) attendue".to_string());
            }
        }
        if problemes.is_empty() {
            Ok(v)
        } else {
            Err(problemes)
        }
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let p = ctx.params().clone();
        let empreinte = p
            .get("empreinte")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let forte = p
            .get("confirmation_forte")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let selection: Option<Vec<String>> = p.get("lignes").and_then(Value::as_array).map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        });
        let par = ctx.actor();
        let r: Result<_, LienError> = ctx
            .step_with("Application du plan", async {
                match self
                    .service
                    .appliquer_selection(
                        &empreinte,
                        selection.as_deref(),
                        forte,
                        &par,
                        "operateur-keycloak",
                    )
                    .await
                {
                    Ok(f) => {
                        let d = format!("{} changement(s) écrit(s)", f.len());
                        Ok((Ok(f), StepOutcome::ok(d)))
                    }
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        Ok(match r {
            Ok(f) => Report {
                summary: format!("plan appliqué : {} changement(s)", f.len()),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"appliques": f}),
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}

/// Écrit les variables Keycloak manquantes ou divergentes dans les ressources Coolify (étape 5). Reprise = relancer la même tâche.
pub struct KeycloakInjectionPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakInjectionPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: deployer_domain::keycloak::PIPELINE_INJECTION.into(),
            title: "Injecter les variables Keycloak dans Coolify".into(),
            description: "Écrit dans les ressources Coolify les variables listées dans keycloak.yaml qui sont absentes ou divergentes (le secret est relu dans Keycloak à chaque essai, jamais conservé ni journalisé). Trois essais par variable ; ne redéploie pas. Exige DEPLOYER_KEYCLOAK_MODE=ecriture.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![InputSpec::new("lignes", "array", false, "Variables à écrire (ressource:variable) ; absent = toutes les variables absentes ou divergentes.")],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let v = crate::pipelines::validate_inputs(&self.spec().inputs, params)?;
        match v.get("lignes").filter(|l| !l.is_null()) {
            Some(l) if !l.as_array().is_some_and(|a| a.iter().all(Value::is_string)) => Err(vec![
                "lignes : liste de chaînes (ressource:variable) attendue".into(),
            ]),
            _ => Ok(v),
        }
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let par = ctx.actor();
        let selection: Option<Vec<String>> = ctx
            .params()
            .get("lignes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            });
        let r: Result<_, LienError> = ctx
            .step_with("Écriture des variables", async {
                match self
                    .service
                    .injecter_selection(&par, "operateur-keycloak", selection.as_deref())
                    .await
                {
                    Ok(f) => {
                        let d = format!("{} variable(s) écrite(s)", f.len());
                        Ok((Ok(f), StepOutcome::ok(d)))
                    }
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        Ok(match r {
            Ok(f) => Report {
                summary: format!("{} variable(s) écrite(s)", f.len()),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"ecrites": f}),
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}

pub struct KeycloakAdoptionPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakAdoptionPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: deployer_domain::keycloak::PIPELINE_ADOPTION.into(),
            title: "Adopter un client Keycloak".into(),
            description: "Marque un client existant (deployer.managed, deployer.id) et l'aligne sur sa déclaration. Administrateur Keycloak ; mode ecriture ; refuse un client protégé ou déjà marqué.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![InputSpec::new("realm", "string", true, "Realm du client."), InputSpec::new("client_id", "string", true, "client_id Keycloak.")],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        crate::pipelines::validate_inputs(&self.spec().inputs, params)
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let p = ctx.params().clone();
        let texte = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (realm, client_id) = (texte("realm"), texte("client_id"));
        let par = ctx.actor();
        let r: Result<(), LienError> = ctx
            .step_with("Adopter un client Keycloak", async {
                match self
                    .service
                    .adopter(&realm, &client_id, &par, "administrateur-keycloak")
                    .await
                {
                    Ok(()) => Ok((Ok(()), StepOutcome::ok(format!("{realm}/{client_id}")))),
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        Ok(match r {
            Ok(()) => Report {
                summary: format!("client adopté : {realm}/{client_id}"),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"realm": realm, "client_id": client_id}),
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}

pub struct KeycloakSuppressionPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakSuppressionPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: deployer_domain::keycloak::PIPELINE_SUPPRESSION.into(),
            title: "Supprimer un client Keycloak".into(),
            description: "Supprime un client créé par le deployer et retiré de tout keycloak.yaml. Administrateur Keycloak ; mode ecriture ; connexion récente ; confirmation forte (client_id et realm retapés, case cochée, étape finale ouverte par keycloak-suppression-preparation depuis au moins quelques secondes).".into(),
            launchable: true,
            read_only: false,
            inputs: vec![InputSpec::new("realm", "string", true, "Realm du client."), InputSpec::new("client_id", "string", true, "client_id Keycloak."), InputSpec::new("confirmation", "string", true, "Retapez le client_id pour confirmer."), InputSpec::new("confirmation_realm", "string", true, "Retapez le nom du realm pour confirmer."), InputSpec::new("comprend", "boolean", true, "Case cochée : la suppression est irréversible.")],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        crate::pipelines::validate_inputs(&self.spec().inputs, params)
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let p = ctx.params().clone();
        let texte = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (realm, client_id) = (texte("realm"), texte("client_id"));
        let conf = ConfirmationSuppression {
            client_id: texte("confirmation"),
            realm: texte("confirmation_realm"),
            comprend: p.get("comprend").and_then(Value::as_bool).unwrap_or(false),
        };
        let par = ctx.actor();
        let r: Result<(), LienError> = ctx
            .step_with("Supprimer un client Keycloak", async {
                match self
                    .service
                    .supprimer(&realm, &client_id, &conf, &par, "administrateur-keycloak")
                    .await
                {
                    Ok(()) => Ok((Ok(()), StepOutcome::ok(format!("{realm}/{client_id}")))),
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        Ok(match r {
            Ok(()) => Report {
                summary: format!("client supprimé : {realm}/{client_id}"),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"realm": realm, "client_id": client_id}),
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}

/// Ouvre l'étape finale d'une suppression (administrateur Keycloak, connexion récente) : impact, sans aucune écriture dans Keycloak.
pub struct KeycloakSuppressionPreparationPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakSuppressionPreparationPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: deployer_domain::keycloak::PIPELINE_SUPPRESSION_PREPARATION.into(),
            title: "Préparer la suppression d'un client Keycloak".into(),
            description: "Revérifie qu'un client peut être supprimé, calcule l'impact (redirections, rôles, mappers, variables) et démarre le délai minimal avant la suppression. N'écrit rien dans Keycloak.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![InputSpec::new("realm", "string", true, "Realm du client."), InputSpec::new("client_id", "string", true, "client_id Keycloak.")],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        crate::pipelines::validate_inputs(&self.spec().inputs, params)
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let p = ctx.params().clone();
        let texte = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (realm, client_id) = (texte("realm"), texte("client_id"));
        let par = ctx.actor();
        let r: Result<ImpactSuppression, LienError> = ctx
            .step_with("Calculer l'impact de la suppression", async {
                match self
                    .service
                    .preparer_suppression(&realm, &client_id, &par, "administrateur-keycloak")
                    .await
                {
                    Ok(i) => Ok((Ok(i), StepOutcome::ok(format!("{realm}/{client_id}")))),
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        Ok(match r {
            Ok(i) => Report {
                summary: format!("suppression préparée : {realm}/{client_id}"),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({ "impact": i }),
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}
