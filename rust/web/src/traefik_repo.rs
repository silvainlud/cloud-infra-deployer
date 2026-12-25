//! Vue en lecture seule de ce que le dépôt cloud-infra déclare pour Traefik, disponible même sans synchronisation configurée :
//! routes et domaines des `endpoint.md` groupés par serveur, cibles et autorisations de `traefik.yaml`, et variables à régler.
//! Jamais de valeur secrète : seulement des noms de variables et leur présence.

use crate::endpoints::parse_endpoint_md;
use serde_json::{json, Value};
use std::path::Path;

/// Variables d'environnement de la synchronisation Traefik (noms) et exemple de `.env.local` (valeurs fictives).
pub const EXAMPLE_ENV: &str = "DEPLOY_TRAEFIK_FILE=../cloud-infra/src/project/deployer/api/config/traefik.yaml\nDEPLOY_TRAEFIK_COOLIFY=INFRA\nCOOLIFY_INFRA_URL=https://coolify.example.org\nCOOLIFY_INFRA_TOKEN=<jeton Coolify de l'équipe qui voit les deux serveurs>";

fn present(env: &dyn Fn(&str) -> Option<String>, k: &str) -> bool {
    env(k).is_some_and(|v| !v.trim().is_empty())
}

/// État de la configuration : ce qui est réglé, ce qui manque (noms seulement).
pub fn configuration(env: &dyn Fn(&str) -> Option<String>) -> Value {
    let file = present(env, "DEPLOY_TRAEFIK_FILE");
    let team = env("DEPLOY_TRAEFIK_COOLIFY")
        .map(|t| t.trim().to_uppercase())
        .filter(|t| !t.is_empty());
    let mut missing: Vec<String> = vec![];
    if !file {
        missing.push("DEPLOY_TRAEFIK_FILE".into());
    }
    match &team {
        None => missing.push("DEPLOY_TRAEFIK_COOLIFY".into()),
        Some(t) => {
            for s in ["URL", "TOKEN"] {
                let n = format!("COOLIFY_{t}_{s}");
                if !present(env, &n) {
                    missing.push(n);
                }
            }
        }
    }
    json!({
        "variables": {
            "DEPLOY_TRAEFIK_FILE": file,
            "DEPLOY_TRAEFIK_COOLIFY": team.is_some(),
        },
        "equipe_coolify": team,
        "manquant": missing,
        "complete": missing.is_empty(),
        "exemple_env": EXAMPLE_ENV,
    })
}

/// Routes (domaines) des `endpoint.md`, par serveur puis stack, et `traefik.yaml` du proxy s'il est dans le dépôt.
pub fn depot(root: &Path) -> Value {
    let src = root.join("src");
    let mut servers = vec![];
    let mut dirs: Vec<_> = std::fs::read_dir(&src)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    dirs.sort_by_key(|e| e.file_name());
    for s in dirs {
        let server = s.file_name().to_string_lossy().to_string();
        let mut routes = vec![];
        let mut stacks: Vec<_> = std::fs::read_dir(s.path())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .collect();
        stacks.sort_by_key(|e| e.file_name());
        for st in stacks {
            let stack = st.file_name().to_string_lossy().to_string();
            let Ok(md) = std::fs::read_to_string(st.path().join("endpoint.md")) else {
                continue;
            };
            let doc = parse_endpoint_md(&md);
            for d in &doc.domains {
                routes.push(json!({
                    "stack": stack,
                    "service": d.service,
                    "domaine": d.url,
                    "port": d.port,
                    "middlewares": doc.middlewares,
                }));
            }
            if doc.domains.is_empty() {
                routes.push(json!({"stack": stack, "service": null, "domaine": null, "port": null, "middlewares": doc.middlewares}));
            }
        }
        if !routes.is_empty() {
            servers.push(json!({"serveur": server, "routes": routes}));
        }
    }
    let proxy = std::fs::read_dir(&src)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|e| {
            // `deployer/api` (stack mère deployer) ; `deploy-gateway` : ancien emplacement, encore lu si le dépôt n'est pas migré.
            [
                "deployer/api/config/traefik.yaml",
                "deploy-gateway/config/traefik.yaml",
            ]
            .map(|rel| e.path().join(rel))
        })
        .find(|p| p.is_file());
    let sync = proxy.and_then(|p| {
        let y: serde_yaml::Value = serde_yaml::from_str(&std::fs::read_to_string(&p).ok()?).ok()?;
        let j: Value = serde_json::to_value(&y).ok()?;
        Some(json!({
            "fichier": p.strip_prefix(root).unwrap_or(&p).to_string_lossy(),
            "cibles": j.get("cibles").and_then(|c| c.as_object()).map(|c| c.keys().cloned().collect::<Vec<_>>()).unwrap_or_default(),
            "depots": j.get("depots"),
            "refs": j.get("refs"),
            "environnements": j.get("environnements"),
            "workflows": j.get("workflows"),
            "historique": j.get("historique"),
            "proxy": j.get("proxy").map(|p| json!({"workflows": p.get("workflows"), "ordre": p.get("ordre")})),
        }))
    });
    json!({"serveurs": servers, "synchronisation": sync})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let hub = d.path().join("src/project/hub");
        std::fs::create_dir_all(&hub).unwrap();
        std::fs::write(hub.join("endpoint.md"), "# Endpoint\n\n## Domaine à saisir\n\n| Service | Domaine (avec port interne) | Port interne |\n|---|---|---|\n| hub | `https://hub.example.test:3000` | 3000 |\n").unwrap();
        let gw = d.path().join("src/project/deployer/api/config");
        std::fs::create_dir_all(&gw).unwrap();
        std::fs::write(gw.join("traefik.yaml"), "version: 1\ncibles:\n  project: { serveur: \"x\" }\n  data2: { serveur: \"y\" }\ndepots: [org/repo]\nrefs: [refs/heads/main]\nenvironnements: [infra-traefik]\nworkflows: [\".github/workflows/a.yml@refs/heads/main\"]\nhistorique: 10\n").unwrap();
        d
    }

    #[test]
    fn missing_variables_are_named_without_values() {
        let c = configuration(&|_| None);
        assert_eq!(c["complete"], false);
        assert_eq!(
            c["manquant"],
            json!(["DEPLOY_TRAEFIK_FILE", "DEPLOY_TRAEFIK_COOLIFY"])
        );
        let env = |k: &str| match k {
            "DEPLOY_TRAEFIK_FILE" => Some("/x/traefik.yaml".to_string()),
            "DEPLOY_TRAEFIK_COOLIFY" => Some("infra".to_string()),
            "COOLIFY_INFRA_URL" => Some("https://secret-host.test".to_string()),
            _ => None,
        };
        let c = configuration(&env);
        assert_eq!(c["manquant"], json!(["COOLIFY_INFRA_TOKEN"]));
        assert_eq!(c["equipe_coolify"], "INFRA");
        let txt = c.to_string();
        assert!(
            !txt.contains("secret-host") && !txt.contains("/x/traefik"),
            "{txt}"
        );
        let all = |_: &str| Some("v".to_string());
        assert_eq!(configuration(&all)["complete"], true);
    }

    #[test]
    fn the_repository_view_lists_routes_per_server_and_the_sync_file() {
        let d = tree();
        let v = depot(d.path());
        assert_eq!(v["serveurs"][0]["serveur"], "project");
        let r = &v["serveurs"][0]["routes"][0];
        assert_eq!(r["stack"], "hub");
        assert_eq!(r["domaine"], "https://hub.example.test");
        assert_eq!(r["port"], "3000");
        let s = &v["synchronisation"];
        assert_eq!(s["cibles"], json!(["data2", "project"]));
        assert_eq!(s["depots"], json!(["org/repo"]));
        assert_eq!(s["fichier"], "src/project/deployer/api/config/traefik.yaml");
    }

    #[test]
    fn an_empty_or_missing_repository_gives_an_empty_view() {
        let d = tempfile::tempdir().unwrap();
        let v = depot(d.path());
        assert_eq!(v["serveurs"], json!([]));
        assert!(v["synchronisation"].is_null());
    }
}
