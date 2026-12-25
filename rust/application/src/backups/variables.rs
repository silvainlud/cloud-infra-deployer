//! Lecture des identifiants des bases dans les ressources Coolify. Le plan reçu ne peut rien faire lire d'autre que ce que la liste
//! blanche `sauvegardes.ressources` de la gateway autorise (même uuid, même type, même serveur, variables nommées).

use super::BackupError;
use crate::deploy::CoolifyError;
use async_trait::async_trait;
use deployer_domain::backups::ResourceLink;
use deployer_domain::deploy::{BackupsConfig, CoolifyResource};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

/// Valeur lue dans Coolify ; seuls `variable` et `resource` (des noms) peuvent être affichés, jamais `value`.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct VarValue {
    pub value: String,
    pub variable: String,
    pub resource: String,
    /// Provenance Coolify : `real_value` ou `value`.
    pub source: String,
    /// Guillemets englobants retirés.
    pub unquoted: bool,
    /// La valeur enregistrée est une référence (résolue si `source` = `real_value`).
    pub reference: bool,
}

impl std::fmt::Debug for VarValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VarValue")
            .field("variable", &self.variable)
            .field("resource", &self.resource)
            .field("value", &"***")
            .finish()
    }
}

/// Échec de lecture : variable absente ou erreur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarError {
    /// Aucune variable candidate trouvée dans les ressources Coolify de la stack.
    Absent(String),
    Other(BackupError),
}

impl std::fmt::Display for VarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Absent(m) => write!(f, "variable absente : {m}"),
            Self::Other(e) => e.fmt(f),
        }
    }
}

/// Cherche, pour la stack d'une source, la première variable candidate présente dans la ressource Coolify correspondante.
#[async_trait]
pub trait VariableReader: Send + Sync {
    async fn read(
        &self,
        resources: &[ResourceLink],
        candidates: &[String],
    ) -> Result<VarValue, VarError>;
}

/// Variable brute d'une ressource Coolify.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawVariable {
    pub value: String,
    pub source: String,
    pub unquoted: bool,
    pub reference: bool,
}

/// Client Coolify d'une équipe (paire `COOLIFY_<ÉQUIPE>_URL` / `_TOKEN`).
#[async_trait]
pub trait CoolifyVariableSource: Send + Sync {
    /// Variable d'une application ou d'un service (`kind` : application | service), `None` si absente.
    async fn read_variable(
        &self,
        kind: &str,
        uuid: &str,
        name: &str,
    ) -> Result<Option<RawVariable>, CoolifyError>;
    /// Variable partagée (portée `team`, `project` ou `environment`).
    async fn read_shared(
        &self,
        scope: &str,
        project: &str,
        environment: &str,
        name: &str,
    ) -> Result<Option<String>, CoolifyError>;
    /// Hôte de l'instance (journaux).
    fn host(&self) -> String {
        String::new()
    }
}

fn re_ref() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"\{\{\s*(team|project|environment)\.([A-Za-z_][A-Za-z0-9_]*)\s*\}\}").unwrap()
    })
}
fn re_any_ref() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\{\{[^}]*\}\}|\$\{[^}]*\}").unwrap())
}

/// Valeur vide, ou faite uniquement d'astérisques ou « <hidden> » (formes de masquage de Coolify).
pub fn is_masked(v: &str) -> bool {
    let t = v.trim();
    t.is_empty()
        || t.trim_matches(|c| c == '*' || c == '•').is_empty()
        || t.eq_ignore_ascii_case("<hidden>")
        || t.eq_ignore_ascii_case("hidden")
}

/// La valeur lue est encore une référence de variable partagée ({{team.X}}) : ce n'est pas le vrai mot de passe.
pub fn is_shared_reference(v: &str) -> bool {
    re_any_ref().is_match(v)
}

/// Le mot de passe contient autre chose que des lettres et chiffres (sans l'afficher).
pub fn has_special_chars(v: &str) -> bool {
    v.chars().any(|c| !c.is_ascii_alphanumeric())
}

/// Remplace les références `{{team|project|environment.NOM}}` par celles des variables partagées Coolify (profondeur maximale 3,
/// cycles détectés ; seules les variables nommées dans `variables` ou `variables_partagees` sont lues). Renvoie les portées
/// utilisées. Les messages d'erreur ne contiennent jamais de valeur.
pub async fn resolve_references(
    c: &dyn CoolifyVariableSource,
    r: &CoolifyResource,
    value: &str,
) -> Result<(String, Vec<String>), String> {
    let allowed: BTreeSet<&str> = r
        .variables
        .iter()
        .chain(r.shared_variables.iter())
        .map(String::as_str)
        .collect();
    let mut scopes: Vec<String> = vec![];
    let mut seen: BTreeSet<String> = BTreeSet::new();

    #[allow(clippy::too_many_arguments)]
    fn walk<'a>(
        c: &'a dyn CoolifyVariableSource,
        r: &'a CoolifyResource,
        allowed: &'a BTreeSet<&'a str>,
        s: String,
        depth: u8,
        seen: &'a mut BTreeSet<String>,
        scopes: &'a mut Vec<String>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send + 'a>>
    {
        Box::pin(async move {
            let mut out = String::new();
            let mut last = 0;
            let matches: Vec<(usize, usize, String, String)> = re_ref()
                .captures_iter(&s)
                .map(|g| {
                    let m = g.get(0).unwrap();
                    (m.start(), m.end(), g[1].to_string(), g[2].to_string())
                })
                .collect();
            for (start, end, scope, name) in matches {
                out.push_str(&s[last..start]);
                last = end;
                let key = format!("{scope}.{name}");
                if depth >= 3 {
                    return Err(format!(
                        "références imbriquées sur plus de 3 niveaux ({{{{{key}}}}})"
                    ));
                }
                if seen.contains(&key) {
                    return Err(format!("référence circulaire ({{{{{key}}}}})"));
                }
                if !allowed.contains(name.as_str()) {
                    return Err(format!("variable partagée {name} non autorisée : ajoutez-la à sauvegardes.ressources.<ressource>.variables_partagees"));
                }
                seen.insert(key.clone());
                let val = c
                    .read_shared(&scope, &r.project, &r.environment, &name)
                    .await
                    .map_err(|e| format!("lecture de la variable partagée {{{{{key}}}}} : {e}"))?
                    .ok_or_else(|| {
                        format!("variable partagée {{{{{key}}}}} introuvable (portée {scope})")
                    })?;
                if is_masked(&val) {
                    return Err(format!("variable partagée {{{{{key}}}}} : valeur vide ou masquée (jeton sans read:sensitive ?)"));
                }
                scopes.push(scope);
                let sub = walk(c, r, allowed, val, depth + 1, seen, scopes).await?;
                seen.remove(&key);
                out.push_str(&sub);
            }
            out.push_str(&s[last..]);
            Ok(out)
        })
    }

    let out = walk(c, r, &allowed, value.to_string(), 0, &mut seen, &mut scopes).await?;
    let mut uniq: Vec<String> = vec![];
    for s in scopes {
        if !uniq.contains(&s) {
            uniq.push(s);
        }
    }
    Ok((out, uniq))
}

/// Lecteur appuyé sur la liste blanche `sauvegardes.ressources` et un client Coolify par équipe.
pub struct AliasVariableReader {
    pub cfg: BackupsConfig,
    pub clients: BTreeMap<String, Arc<dyn CoolifyVariableSource>>,
    pub op: String,
}

impl AliasVariableReader {
    fn allowed<'a>(&'a self, rl: &ResourceLink) -> Option<(&'a String, &'a CoolifyResource)> {
        self.cfg.resources.iter().find(|(_, r)| {
            r.uuid == rl.uuid && r.kind == rl.kind && (r.server.is_empty() || r.server == rl.server)
        })
    }

    /// Contrôle, avant tout appel, que toutes les ressources du plan sont dans la liste blanche.
    pub fn verify(&self, resources: &[ResourceLink]) -> Result<(), BackupError> {
        for rl in resources {
            if self.allowed(rl).is_none() {
                return Err(BackupError::config(format!(
                    "ressource Coolify {} ({} {}, stack {}) absente de sauvegardes.ressources de ressources.yaml de la gateway : ajoutez-la (alias libre, même serveur, même type, liste de variables)",
                    rl.uuid, rl.kind, rl.server, rl.stack
                )));
            }
        }
        Ok(())
    }

    /// Lit une variable ; sur un 404 (uuid inconnu de cette instance pour ce type), essaie l'autre type (application ↔ service).
    async fn read_one(
        &self,
        c: &dyn CoolifyVariableSource,
        alias: &str,
        r: &CoolifyResource,
        name: &str,
    ) -> Result<Option<RawVariable>, BackupError> {
        let first = c.read_variable(&r.kind, &r.uuid, name).await;
        let err = match first {
            Ok(v) => return Ok(v),
            Err(e @ CoolifyError::Http { code: 404, .. })
                if r.kind == "application" || r.kind == "service" =>
            {
                e
            }
            Err(e) => return Err(e.into()),
        };
        let other = if r.kind == "service" {
            "application"
        } else {
            "service"
        };
        match c.read_variable(other, &r.uuid, name).await {
            Ok(v) => {
                tracing::warn!(operation = %self.op, ressource = alias, type_declare = %r.kind, type_reel = other, instance = %r.team,
                    hote_coolify = %c.host(), "⚠️ ressource Coolify trouvée sous un autre type : corrigez type: dans .coolify.yaml et dans sauvegardes.ressources");
                Ok(v)
            }
            Err(_) => {
                tracing::error!(operation = %self.op, ressource = alias, uuid = %r.uuid, type_declare = %r.kind, equipe = %r.team,
                    hote_coolify = %c.host(), "❌ ressource Coolify introuvable dans l'équipe (application et service)");
                Err(BackupError::from(err).annotate(format!(
                    "ressource Coolify {alias} introuvable dans l'équipe {} : mauvais jeton/équipe ? (champ equipe)",
                    r.team
                )))
            }
        }
    }
}

#[async_trait]
impl VariableReader for AliasVariableReader {
    async fn read(
        &self,
        resources: &[ResourceLink],
        candidates: &[String],
    ) -> Result<VarValue, VarError> {
        self.verify(resources).map_err(VarError::Other)?;
        let mut refused: BTreeSet<String> = BTreeSet::new();
        let mut names: Vec<String> = vec![];
        for rl in resources {
            let (alias, r) = self.allowed(rl).expect("vérifié");
            names.push(alias.clone());
            let Some(c) = self.clients.get(&r.team) else {
                let known: Vec<&str> = self.clients.keys().map(String::as_str).collect();
                return Err(VarError::Other(BackupError::config(format!(
                    "équipe Coolify {:?} inconnue pour la ressource {alias} ; équipes disponibles : {} (COOLIFY_<ÉQUIPE>_URL / _TOKEN dans l'environnement de la gateway)",
                    r.team,
                    known.join(", ")
                ))));
            };
            for name in candidates {
                if !r.variables.contains(name) {
                    refused.insert(name.clone());
                    continue;
                }
                let found = self
                    .read_one(c.as_ref(), alias, r, name)
                    .await
                    .map_err(|e| {
                        VarError::Other(match e {
                            BackupError::Annotated { .. } => e,
                            e => BackupError::config(format!(
                                "lecture de {name} dans la ressource Coolify {alias} : {e}"
                            )),
                        })
                    })?;
                let Some(mut raw) = found else { continue };
                if !is_masked(&raw.value) && re_ref().is_match(&raw.value) {
                    match resolve_references(c.as_ref(), r, &raw.value).await {
                        Ok((nv, scopes)) => {
                            raw.value = nv;
                            raw.source = format!("variable partagée ({})", scopes.join(", "));
                            raw.reference = true;
                        }
                        Err(e) => {
                            return Err(VarError::Other(BackupError::config(format!(
                                "variable {name} de la ressource Coolify {alias} : la valeur est une référence de variable partagée que la gateway n'a pas pu résoudre (équipe {}) : {e} ; repli : une variable littérale propre à la ressource, nommée dans sauvegardes.ressources.{alias}.variables et dans identifiants du job (jobs.yaml)",
                                r.team
                            ))))
                        }
                    }
                }
                if is_masked(&raw.value) {
                    return Err(VarError::Other(BackupError::config(format!(
                        "variable {name} de la ressource Coolify {alias} : valeur vide ou masquée : le jeton Coolify de l'équipe {} doit avoir la permission read:sensitive",
                        r.team
                    ))));
                }
                if is_shared_reference(&raw.value) {
                    return Err(VarError::Other(BackupError::config(format!(
                        "variable {name} de la ressource Coolify {alias} : la valeur est la référence {{{{...}}}} / ${{...}} (variable partagée, source {}) que l'API Coolify ne résout pas ici : fournissez la valeur autrement, par exemple une variable propre à la ressource Coolify (valeur littérale) dont le nom est déclaré dans sauvegardes.ressources.{alias}.variables et dans identifiants.utilisateur / identifiants.mot_de_passe du job (jobs.yaml) ; équipe {}",
                        raw.source, r.team
                    ))));
                }
                return Ok(VarValue {
                    value: raw.value,
                    variable: name.clone(),
                    resource: alias.clone(),
                    source: raw.source,
                    unquoted: raw.unquoted,
                    reference: raw.reference,
                });
            }
        }
        let mut msg = format!(
            "aucune des variables candidates ({}) trouvée dans les ressources Coolify {}",
            candidates.join(", "),
            names.join(", ")
        );
        if !refused.is_empty() {
            msg += &format!(
                " ; non autorisées par la liste blanche (à ajouter à sauvegardes.ressources.<alias>.variables si besoin) : {}",
                refused.into_iter().collect::<Vec<_>>().join(", ")
            );
        }
        Err(VarError::Absent(msg))
    }
}

/// Faux client Coolify d'une équipe.
#[derive(Default)]
pub struct FakeVariableSource {
    /// (uuid, nom) → valeur brute, pour le type indiqué.
    vars: std::sync::Mutex<BTreeMap<(String, String, String), RawVariable>>,
    shared: std::sync::Mutex<BTreeMap<(String, String), String>>,
}

impl FakeVariableSource {
    pub fn set(&self, kind: &str, uuid: &str, name: &str, value: &str) {
        self.vars.lock().unwrap().insert(
            (kind.into(), uuid.into(), name.into()),
            RawVariable {
                value: value.into(),
                source: "value".into(),
                ..Default::default()
            },
        );
    }
    pub fn set_shared(&self, scope: &str, name: &str, value: &str) {
        self.shared
            .lock()
            .unwrap()
            .insert((scope.into(), name.into()), value.into());
    }
}

#[async_trait]
impl CoolifyVariableSource for FakeVariableSource {
    async fn read_variable(
        &self,
        kind: &str,
        uuid: &str,
        name: &str,
    ) -> Result<Option<RawVariable>, CoolifyError> {
        let known = self
            .vars
            .lock()
            .unwrap()
            .keys()
            .any(|(k, u, _)| k == kind && u == uuid);
        if !known {
            return Err(CoolifyError::Http {
                code: 404,
                op: "lecture variable".into(),
                method: "GET".into(),
                path: "/envs".into(),
                message: "not found".into(),
            });
        }
        let mut v = self
            .vars
            .lock()
            .unwrap()
            .get(&(kind.into(), uuid.into(), name.into()))
            .cloned();
        if let Some(r) = v.as_mut() {
            r.reference = is_shared_reference(&r.value);
        }
        Ok(v)
    }
    async fn read_shared(
        &self,
        scope: &str,
        _p: &str,
        _e: &str,
        name: &str,
    ) -> Result<Option<String>, CoolifyError> {
        Ok(self
            .shared
            .lock()
            .unwrap()
            .get(&(scope.into(), name.into()))
            .cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deployer_domain::deploy::ResourcesConfig;

    const Y: &str = r#"
version: 1
serveurs:
  project: { coolify: PROJECT }
ressources:
  riftbound-api:
    serveur: project
    uuid: "abcdefghijklmnop12345678"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9]+$' }
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra-sauvegardes]
  workflows: [".github/workflows/sauvegardes.yml@refs/heads/main"]
  namespaces: [infra]
  databasus_url: https://d.test
  healthchecks_url: https://h.test
  healthchecks_ping_url: https://h.test/ping
  ressources:
    kc-db: { equipe: INFRA, uuid: abcdef12, type: service, variables: [POSTGRES_USER, POSTGRES_PASSWORD], variables_partagees: [DB_PASS] }
"#;

    fn link(kind: &str) -> ResourceLink {
        ResourceLink {
            stack: "keycloak".into(),
            server: "data2".into(),
            kind: kind.into(),
            uuid: "abcdef12".into(),
        }
    }

    fn reader(src: Arc<FakeVariableSource>) -> AliasVariableReader {
        let cfg = ResourcesConfig::parse(Y).unwrap().backups.unwrap();
        let mut clients: BTreeMap<String, Arc<dyn CoolifyVariableSource>> = BTreeMap::new();
        clients.insert("INFRA".into(), src);
        AliasVariableReader {
            cfg,
            clients,
            op: "op1".into(),
        }
    }

    fn c(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[tokio::test]
    async fn reads_the_first_candidate_present_in_the_whitelist() {
        let s = Arc::new(FakeVariableSource::default());
        s.set("service", "abcdef12", "POSTGRES_PASSWORD", "s3cr3t");
        let v = reader(s)
            .read(&[link("service")], &c(&["DB_X", "POSTGRES_PASSWORD"]))
            .await
            .unwrap();
        assert_eq!(
            (v.variable.as_str(), v.resource.as_str(), v.value.as_str()),
            ("POSTGRES_PASSWORD", "kc-db", "s3cr3t")
        );
        assert!(
            !format!("{v:?}").contains("s3cr3t"),
            "Debug ne montre jamais la valeur"
        );
    }

    #[tokio::test]
    async fn a_resource_outside_the_whitelist_is_refused_before_any_call() {
        let s = Arc::new(FakeVariableSource::default());
        let mut other = link("service");
        other.uuid = "zzzzzzzz".into();
        let e = reader(s)
            .read(&[other], &c(&["POSTGRES_PASSWORD"]))
            .await
            .unwrap_err();
        assert!(
            e.to_string().contains("absente de sauvegardes.ressources"),
            "{e}"
        );
    }

    #[tokio::test]
    async fn variables_outside_the_whitelist_are_never_read() {
        let s = Arc::new(FakeVariableSource::default());
        s.set("service", "abcdef12", "SECRET_OTHER", "x");
        let e = reader(s)
            .read(&[link("service")], &c(&["SECRET_OTHER"]))
            .await
            .unwrap_err();
        assert!(
            matches!(&e, VarError::Absent(m) if m.contains("non autorisées par la liste blanche") && m.contains("SECRET_OTHER")),
            "{e}"
        );
    }

    #[tokio::test]
    async fn the_other_resource_type_is_tried_on_a_404() {
        let s = Arc::new(FakeVariableSource::default());
        s.set("application", "abcdef12", "POSTGRES_USER", "kc");
        let v = reader(s)
            .read(&[link("service")], &c(&["POSTGRES_USER"]))
            .await
            .unwrap();
        assert_eq!(v.value, "kc");
        let e = reader(Arc::new(FakeVariableSource::default()))
            .read(&[link("service")], &c(&["POSTGRES_USER"]))
            .await
            .unwrap_err();
        assert!(
            e.to_string().contains("introuvable dans l'équipe INFRA"),
            "{e}"
        );
    }

    #[tokio::test]
    async fn masked_values_and_unresolved_references_are_explicit() {
        let s = Arc::new(FakeVariableSource::default());
        s.set("service", "abcdef12", "POSTGRES_PASSWORD", "******");
        let e = reader(s.clone())
            .read(&[link("service")], &c(&["POSTGRES_PASSWORD"]))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("read:sensitive"), "{e}");
        s.set("service", "abcdef12", "POSTGRES_PASSWORD", "${DB_PASS}");
        let e = reader(s)
            .read(&[link("service")], &c(&["POSTGRES_PASSWORD"]))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("variable partagée"), "{e}");
    }

    #[tokio::test]
    async fn shared_references_are_resolved_within_the_whitelist() {
        let s = Arc::new(FakeVariableSource::default());
        s.set(
            "service",
            "abcdef12",
            "POSTGRES_PASSWORD",
            "{{team.DB_PASS}}",
        );
        s.set_shared("team", "DB_PASS", "vrai-mdp");
        let v = reader(s.clone())
            .read(&[link("service")], &c(&["POSTGRES_PASSWORD"]))
            .await
            .unwrap();
        assert_eq!(v.value, "vrai-mdp");
        assert!(v.source.contains("team") && v.reference);
        // variable partagée non listée, cycle
        s.set("service", "abcdef12", "POSTGRES_PASSWORD", "{{team.AUTRE}}");
        s.set_shared("team", "AUTRE", "x");
        let e = reader(s.clone())
            .read(&[link("service")], &c(&["POSTGRES_PASSWORD"]))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("non autorisée"), "{e}");
        s.set(
            "service",
            "abcdef12",
            "POSTGRES_PASSWORD",
            "{{team.DB_PASS}}",
        );
        s.set_shared("team", "DB_PASS", "{{team.DB_PASS}}");
        let e = reader(s)
            .read(&[link("service")], &c(&["POSTGRES_PASSWORD"]))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("circulaire"), "{e}");
    }

    #[test]
    fn helpers() {
        assert!(is_masked("") && is_masked("  ***") && is_masked("<HIDDEN>") && !is_masked("abc"));
        assert!(has_special_chars("a-b") && !has_special_chars("ab12"));
    }
}
