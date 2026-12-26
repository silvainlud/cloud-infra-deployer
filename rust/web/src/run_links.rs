//! Liens vers les ressources, ajoutés aux éléments des rapports d'exécution : `liens: [{libelle, url, type}]` (champ ajouté, anciens runs
//! inchangés). Construits à partir de la configuration (adresses d'outils réduites à schéma, hôte et port : jamais d'identifiants, de
//! chemin ni de requête) ; calculés à la lecture, rien n'est stocké dans le run.

use serde_json::{json, Value};

#[derive(Debug, Clone, Default)]
pub struct RunLinks {
    pub databasus: Option<String>,
    pub zerobyte: Option<String>,
    pub healthchecks: Option<String>,
    /// Équipe Coolify (majuscules) → adresse.
    pub coolify: Vec<(String, String)>,
    /// Remote GitHub du dépôt cloud-infra (`https://github.com/<org>/<dépôt>`), si connu.
    pub repo: Option<String>,
}

/// `https://u:p@hôte:8080/chemin?x=1` → `https://hôte:8080` ; `None` si illisible.
pub fn origin(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let full = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let u = url::Url::parse(&full).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = u.host_str()?;
    Some(match u.port() {
        Some(p) => format!("{}://{host}:{p}", u.scheme()),
        None => format!("{}://{host}", u.scheme()),
    })
}

/// Adresse (schéma, hôte, port) à montrer à l'utilisateur pour une instance Coolify : la publique si renseignée et lisible, sinon celle de l'API.
pub fn coolify_public_origin(public: Option<&str>, api: &str) -> Option<String> {
    public.and_then(origin).or_else(|| origin(api))
}

impl RunLinks {
    pub fn from_env(get: &dyn Fn(&str) -> Option<String>) -> Self {
        let mut coolify: Vec<(String, String)> = std::env::vars()
            .map(|(k, _)| k)
            .filter_map(|k| {
                let t = k
                    .strip_prefix("COOLIFY_")?
                    .strip_suffix("_URL")?
                    .to_string();
                // `COOLIFY_<NOM>_PUBLIC_URL` n'est pas une équipe : c'est l'adresse publique de `<NOM>`.
                if t.ends_with("_PUBLIC") {
                    return None;
                }
                // Lien ouvert par l'utilisateur : l'adresse publique si elle existe, sinon celle de l'API.
                let u = coolify_public_origin(
                    get(&format!("COOLIFY_{t}_PUBLIC_URL")).as_deref(),
                    &get(&k)?,
                )?;
                Some((t, u))
            })
            .collect();
        coolify.sort();
        Self {
            databasus: get("DATABASUS_URL").and_then(|u| origin(&u)),
            zerobyte: get("ZEROBYTE_URL").and_then(|u| origin(&u)),
            healthchecks: get("HC_SITE_URL")
                .or_else(|| get("HC_URL"))
                .and_then(|u| origin(&u)),
            coolify,
            repo: get("DEPLOYER_REPO_URL").and_then(|u| {
                origin(&u).map(|o| {
                    // Le chemin `org/dépôt` est utile ici : on le garde, sans requête ni identifiants.
                    let path = url::Url::parse(u.trim())
                        .ok()
                        .map(|x| x.path().trim_end_matches('/').to_string())
                        .unwrap_or_default();
                    format!("{o}{path}")
                })
            }),
        }
    }

    fn link(label: &str, url: String, kind: &str) -> Value {
        json!({"libelle": label, "url": url, "type": kind})
    }

    /// Liens d'un élément (type, clé, namespace) : outil concerné, stack du diagramme, fichier du dépôt.
    pub fn for_element(&self, kind: &str, key: &str) -> Vec<Value> {
        let mut out = vec![];
        let tool =
            |base: &Option<String>, label: &str, path: &str, ty: &str, out: &mut Vec<Value>| {
                if let Some(b) = base {
                    out.push(Self::link(label, format!("{b}{path}"), ty));
                }
            };
        match kind {
            "espace" | "stockage" | "notifier" | "base" | "planning" => tool(
                &self.databasus,
                "Ouvrir dans Databasus",
                "/",
                "databasus",
                &mut out,
            ),
            "check" => tool(
                &self.healthchecks,
                "Ouvrir dans Healthchecks",
                "/",
                "healthchecks",
                &mut out,
            ),
            "volume" => tool(
                &self.zerobyte,
                "Volumes Zerobyte",
                "/volumes",
                "zerobyte",
                &mut out,
            ),
            "depot" => tool(
                &self.zerobyte,
                "Dépôts Zerobyte",
                "/repositories",
                "zerobyte",
                &mut out,
            ),
            "tache" | "destination" => tool(
                &self.zerobyte,
                "Plannings Zerobyte",
                "/backups",
                "zerobyte",
                &mut out,
            ),
            "job database" | "job files" => {
                if let Some(r) = &self.repo {
                    out.push(Self::link(
                        "jobs.yaml dans le dépôt",
                        format!("{r}/blob/main/src/data2/backups/jobs.yaml"),
                        "depot",
                    ));
                }
            }
            "outil" => match key {
                "Databasus" => tool(
                    &self.databasus,
                    "Ouvrir Databasus",
                    "/",
                    "databasus",
                    &mut out,
                ),
                "Zerobyte" => tool(&self.zerobyte, "Ouvrir Zerobyte", "/", "zerobyte", &mut out),
                "Healthchecks" => tool(
                    &self.healthchecks,
                    "Ouvrir Healthchecks",
                    "/",
                    "healthchecks",
                    &mut out,
                ),
                _ => {}
            },
            "équipe Coolify" => {
                if let Some((_, u)) = self
                    .coolify
                    .iter()
                    .find(|(t, _)| t.eq_ignore_ascii_case(key))
                {
                    out.push(Self::link("Ouvrir Coolify", u.clone(), "coolify"));
                }
            }
            _ => {}
        }
        // Un constat de cohérence ou une ressource dont la clé est un dossier du dépôt (`serveur/stack[/…]`) : focus dans le diagramme.
        let looks_like_stack = key.split('/').count() >= 2
            && !key.contains(' ')
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'));
        if looks_like_stack {
            out.push(Self::link(
                "Voir dans le diagramme",
                format!("/diagramme?stack={}", urlencode(key)),
                "diagramme",
            ));
        }
        out
    }

    /// Ajoute `liens` aux éléments des étapes d'un run sérialisé.
    pub fn enrich(&self, run: &mut Value) {
        let Some(steps) = run
            .pointer_mut("/report/steps")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        for s in steps {
            let Some(els) = s.get_mut("elements").and_then(Value::as_array_mut) else {
                continue;
            };
            for e in els {
                let kind = e
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let key = e
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let l = self.for_element(&kind, &key);
                if !l.is_empty() {
                    e["liens"] = Value::Array(l);
                }
            }
        }
    }
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coolify_links_prefer_the_public_address_and_fall_back_to_the_api_one() {
        assert_eq!(
            coolify_public_origin(
                Some("https://coolify.silvain.eu/"),
                "http://host.docker.internal:8000"
            )
            .unwrap(),
            "https://coolify.silvain.eu"
        );
        assert_eq!(
            coolify_public_origin(None, "http://host.docker.internal:8000").unwrap(),
            "http://host.docker.internal:8000"
        );
        assert_eq!(
            coolify_public_origin(Some("  "), "http://10.0.0.2:8000/api/").unwrap(),
            "http://10.0.0.2:8000"
        );
    }

    fn links() -> RunLinks {
        RunLinks {
            databasus: origin("https://user:pw@db.example.test:8443/x?token=SECRET"),
            zerobyte: origin("zb.example.test"),
            healthchecks: origin("https://hc.example.test/"),
            coolify: vec![("INFRA".into(), "https://c.example.test".into())],
            repo: Some("https://github.com/org/depot".into()),
        }
    }

    #[test]
    fn origins_drop_credentials_paths_and_queries() {
        assert_eq!(
            origin("https://user:pw@db.example.test:8443/x?token=SECRET").unwrap(),
            "https://db.example.test:8443"
        );
        assert_eq!(
            origin("zb.example.test").unwrap(),
            "https://zb.example.test"
        );
        assert_eq!(origin("ftp://x"), None);
        assert_eq!(origin(""), None);
    }

    #[test]
    fn elements_get_links_to_their_tool_and_stack() {
        let l = links();
        let base = l.for_element("base", "immich");
        assert_eq!(base[0]["url"], "https://db.example.test:8443/");
        assert_eq!(base[0]["type"], "databasus");
        assert_eq!(
            l.for_element("volume", "x")[0]["url"],
            "https://zb.example.test/volumes"
        );
        assert_eq!(
            l.for_element("check", "db-x")[0]["url"],
            "https://hc.example.test/"
        );
        assert_eq!(
            l.for_element("équipe Coolify", "infra")[0]["url"],
            "https://c.example.test"
        );
        let stack = l.for_element("diagramme-service-inconnu", "data2/immich/nope");
        assert_eq!(stack[0]["url"], "/diagramme?stack=data2/immich/nope");
        assert!(l
            .for_element("check", "a → b")
            .iter()
            .all(|x| x["type"] != "diagramme"));
        assert!(l.for_element("inconnu", "x").is_empty());
        let j = l.for_element("job database", "immich").remove(0);
        assert_eq!(
            j["url"],
            "https://github.com/org/depot/blob/main/src/data2/backups/jobs.yaml"
        );
        assert!(!format!("{:?}", links()).contains("SECRET"));
    }

    #[test]
    fn enrich_adds_liens_only_to_elements_that_have_some() {
        let mut run = json!({"pipeline":"sauvegardes-sync","report":{"steps":[{"name":"a","elements":[{"kind":"base","key":"k"},{"kind":"zzz","key":"k"}]},{"name":"b"}]}});
        links().enrich(&mut run);
        assert_eq!(
            run["report"]["steps"][0]["elements"][0]["liens"][0]["libelle"],
            "Ouvrir dans Databasus"
        );
        assert!(run["report"]["steps"][0]["elements"][1]
            .get("liens")
            .is_none());
        let mut none = json!({"pipeline":"x"});
        links().enrich(&mut none);
    }
}
