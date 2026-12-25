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

/// Flux de `diagrammes/reseau.yaml` : (de, vers, via).
fn flows(root: &Path) -> Vec<(String, String, String)> {
    let Ok(t) = std::fs::read_to_string(root.join("diagrammes/reseau.yaml")) else {
        return vec![];
    };
    let Ok(y) = serde_yaml::from_str::<serde_yaml::Value>(&t) else {
        return vec![];
    };
    let get = |f: &serde_yaml::Value, k: &str| {
        f.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    y.get("flux")
        .and_then(|f| f.as_sequence())
        .map(|l| {
            l.iter()
                .map(|f| (get(f, "de"), get(f, "vers"), get(f, "via")))
                .collect()
        })
        .unwrap_or_default()
}

/// Exposition d'une stack (`serveur/stack`) : `private-app` (middleware), `public`, `tailnet`, `sso` (Keycloak), d'après endpoint.md et reseau.yaml.
fn exposure(
    path: &str,
    middlewares: &[String],
    flows: &[(String, String, String)],
) -> Vec<&'static str> {
    let within = |p: &str| p == path || p.starts_with(&format!("{path}/"));
    let mut out = vec![];
    if middlewares.iter().any(|m| m.starts_with("private-app")) {
        out.push("private-app");
    }
    let inbound = |via: &str| {
        flows
            .iter()
            .any(|(de, vers, v)| within(vers) && v == via && !within(de) && !de.contains('/'))
    };
    if inbound("public") {
        out.push("public");
    }
    if inbound("tailnet") {
        out.push("tailnet");
    }
    if flows
        .iter()
        .any(|(de, vers, v)| v == "sso" && (within(de) || within(vers)))
    {
        out.push("sso");
    }
    out
}

/// Stacks (dossiers portant un `endpoint.md`) d'un serveur, jusqu'à deux niveaux (`deployer/api`).
fn stack_dirs(server: &Path) -> Vec<(String, std::path::PathBuf)> {
    let mut out = vec![];
    let list = |p: &Path| {
        let mut v: Vec<_> = std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
            .collect();
        v.sort();
        v
    };
    for (n, p) in list(server) {
        if p.join("endpoint.md").is_file() {
            out.push((n.clone(), p.clone()));
        }
        for (m, q) in list(&p) {
            if q.join("endpoint.md").is_file() {
                out.push((format!("{n}/{m}"), q));
            }
        }
    }
    out
}

/// Routes (domaines) des `endpoint.md`, par serveur puis stack, et `traefik.yaml` du proxy s'il est dans le dépôt.
pub fn depot(root: &Path) -> Value {
    let src = root.join("src");
    let flows = flows(root);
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
        for (stack, dir) in stack_dirs(&s.path()) {
            let Ok(md) = std::fs::read_to_string(dir.join("endpoint.md")) else {
                continue;
            };
            let doc = parse_endpoint_md(&md);
            let expo = exposure(&format!("{server}/{stack}"), &doc.middlewares, &flows);
            for d in &doc.domains {
                routes.push(json!({
                    "stack": stack,
                    "service": d.service,
                    "domaine": d.url,
                    "port": d.port,
                    "middlewares": doc.middlewares,
                    "exposition": expo,
                }));
            }
            if doc.domains.is_empty() {
                routes.push(json!({"stack": stack, "service": null, "domaine": null, "port": null, "middlewares": doc.middlewares, "exposition": expo}));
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
    json!({"serveurs": servers, "synchronisation": sync, "dynamique": dynamic(root)})
}

/// Dernière synchronisation réussie par cible, d'après les opérations reçues : fichiers écrits ou inchangés (noms seulement).
pub fn deployed(ops: &Value) -> Value {
    let mut out = serde_json::Map::new();
    let mut list: Vec<&Value> = ops
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    list.sort_by(|a, b| b["debut"].as_str().cmp(&a["debut"].as_str()));
    for op in list
        .iter()
        .filter(|o| o["type"] == "synchronisation" || o["type"] == "restauration")
    {
        for (target, r) in op["cibles"].as_object().into_iter().flatten() {
            if out.contains_key(target) || r["etat"] != "reussi" {
                continue;
            }
            let names = |k: &str| -> Vec<Value> {
                r["resultat"][k].as_array().cloned().unwrap_or_default()
            };
            let mut files: Vec<Value> = names("ecrits");
            files.extend(names("inchanges"));
            out.insert(target.clone(), json!({"operation": op["id"], "type": op["type"], "commit": op["commit"], "fin": op["fin"], "fichiers": files, "supprimes": names("supprimes")}));
        }
    }
    Value::Object(out)
}

/// Valeur affichable d'un paramètre de middleware : les clés qui ressemblent à un secret ne montrent que leur nom.
fn plain(k: &str, v: &Value) -> Value {
    let k = k.to_lowercase();
    if [
        "password",
        "passwd",
        "secret",
        "token",
        "users",
        "userfile",
        "usersfile",
        "key",
        "salt",
        "cert",
    ]
    .iter()
    .any(|w| k.contains(w))
    {
        return json!("(masqué)");
    }
    v.clone()
}

fn summary(def: &Value) -> (String, Value) {
    let Some(o) = def.as_object() else {
        return ("?".into(), json!({}));
    };
    let Some((ty, body)) = o.iter().next() else {
        return ("?".into(), json!({}));
    };
    let params = match body.as_object() {
        Some(b) => Value::Object(b.iter().map(|(k, v)| (k.clone(), plain(k, v))).collect()),
        None => body.clone(),
    };
    (ty.clone(), params)
}

/// Un fichier dynamique Traefik : routeurs, services, middlewares et autres sections, sans valeur secrète.
fn dynamic_file(path: &Path) -> Value {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let is_yaml = matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("yaml" | "yml")
    );
    if !is_yaml {
        return json!({"fichier": name, "genre": "autre", "taille": size});
    }
    let parsed: Result<Value, String> = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|t| serde_yaml::from_str::<serde_yaml::Value>(&t).map_err(|e| e.to_string()))
        .and_then(|y| serde_json::to_value(y).map_err(|e| e.to_string()));
    let doc = match parsed {
        Ok(d) => d,
        Err(e) => return json!({"fichier": name, "genre": "yaml", "taille": size, "erreur": e}),
    };
    let mut routers = vec![];
    let mut services = vec![];
    let mut middlewares = vec![];
    let mut others = vec![];
    for (proto, sect) in doc.as_object().into_iter().flatten() {
        let Some(sect) = sect.as_object() else {
            continue;
        };
        for (kind, items) in sect {
            let Some(items) = items.as_object() else {
                continue;
            };
            for (n, d) in items {
                match kind.as_str() {
                    "routers" => routers.push(json!({
                        "nom": n, "protocole": proto,
                        "regle": d.get("rule"), "service": d.get("service"),
                        "points_entree": d.get("entryPoints"), "middlewares": d.get("middlewares"),
                        "tls": d.get("tls").is_some(),
                    })),
                    "services" => {
                        let servers: Vec<Value> = d
                            .pointer("/loadBalancer/servers")
                            .and_then(|s| s.as_array())
                            .map(|a| {
                                a.iter()
                                    .filter_map(|s| {
                                        s.get("url").or_else(|| s.get("address")).cloned()
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        services.push(json!({"nom": n, "protocole": proto, "serveurs": servers, "transport": d.pointer("/loadBalancer/serversTransport")}));
                    }
                    "middlewares" => {
                        let (t, p) = summary(d);
                        middlewares.push(
                            json!({"nom": n, "protocole": proto, "type": t, "parametres": p}),
                        );
                    }
                    other => others.push(json!({"section": other, "nom": n})),
                }
            }
        }
    }
    json!({"fichier": name, "genre": "yaml", "taille": size, "routeurs": routers, "services": services, "middlewares": middlewares, "autres": others})
}

/// Fichiers dynamiques Traefik du dépôt (`commun/traefik/dynamic/<lot>/`), parsés ; le lot « commun » vise toutes les cibles.
pub fn dynamic(root: &Path) -> Value {
    let base = root.join("commun/traefik/dynamic");
    if !base.is_dir() {
        return json!({"present": false, "racine": "commun/traefik/dynamic",
            "note": "Aucun dossier commun/traefik/dynamic dans le dépôt : les routes ne viennent que des labels Coolify et des endpoint.md."});
    }
    let mut lots: Vec<_> = std::fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .collect();
    lots.sort_by_key(|e| e.file_name());
    let lots: Vec<Value> = lots.iter().map(|l| {
        let mut files: Vec<_> = std::fs::read_dir(l.path()).into_iter().flatten().flatten().filter(|e| e.path().is_file()).collect();
        files.sort_by_key(|e| e.file_name());
        json!({"lot": l.file_name().to_string_lossy(), "fichiers": files.iter().map(|f| dynamic_file(&f.path())).collect::<Vec<_>>()})
    }).collect();
    json!({"present": true, "racine": "commun/traefik/dynamic", "lots": lots})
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

    #[test]
    fn dynamic_files_are_parsed_without_secret_values() {
        let d = tempfile::tempdir().unwrap();
        let lot = d.path().join("commun/traefik/dynamic/data2");
        std::fs::create_dir_all(&lot).unwrap();
        std::fs::write(lot.join("app.yml"), "http:\n  routers:\n    app:\n      rule: Host(`a.example.test`)\n      service: app\n      entryPoints: [websecure]\n      middlewares: [auth]\n      tls: {}\n  services:\n    app:\n      loadBalancer:\n        servers:\n          - url: http://10.0.0.5:8123\n  middlewares:\n    auth:\n      basicAuth:\n        users: [\"admin:$apr1$SECRETHASH\"]\n        realm: zone\n").unwrap();
        std::fs::write(lot.join("bad.yaml"), "http: [unclosed\n").unwrap();
        std::fs::write(lot.join("ca.crt"), "-----BEGIN CERTIFICATE-----").unwrap();
        let v = dynamic(d.path());
        assert_eq!(v["present"], true);
        let files = v["lots"][0]["fichiers"].as_array().unwrap();
        let app = files.iter().find(|f| f["fichier"] == "app.yml").unwrap();
        assert_eq!(app["routeurs"][0]["regle"], "Host(`a.example.test`)");
        assert_eq!(app["services"][0]["serveurs"][0], "http://10.0.0.5:8123");
        assert_eq!(app["middlewares"][0]["type"], "basicAuth");
        assert_eq!(app["middlewares"][0]["parametres"]["realm"], "zone");
        assert!(!v.to_string().contains("SECRETHASH"));
        assert!(files.iter().find(|f| f["fichier"] == "bad.yaml").unwrap()["erreur"].is_string());
        assert_eq!(
            files.iter().find(|f| f["fichier"] == "ca.crt").unwrap()["genre"],
            "autre"
        );
        assert!(!v.to_string().contains("BEGIN CERTIFICATE"));
        assert_eq!(
            dynamic(tempfile::tempdir().unwrap().path())["present"],
            false
        );
    }

    #[test]
    fn deployed_keeps_the_latest_successful_sync_per_target() {
        let ops = json!([
            {"id":"op-1","type":"synchronisation","etat":"reussi","commit":"aaa","debut":"2026-12-24T10:00:00Z","cibles":{"data2":{"etat":"reussi","resultat":{"ok":true,"ecrits":["a.yml"],"inchanges":["b.yml"]}}}},
            {"id":"op-2","type":"synchronisation","etat":"echec","commit":"bbb","debut":"2026-12-25T10:00:00Z","cibles":{"data2":{"etat":"echec","erreur":"x"}}},
            {"id":"op-3","type":"synchronisation","etat":"reussi","commit":"ccc","debut":"2026-12-25T11:00:00Z","cibles":{"project":{"etat":"reussi","resultat":{"ok":true,"ecrits":["c.yml"]}}}}
        ]);
        let d = deployed(&ops);
        assert_eq!(d["data2"]["operation"], "op-1");
        assert_eq!(d["data2"]["fichiers"], json!(["a.yml", "b.yml"]));
        assert_eq!(d["project"]["commit"], "ccc");
        assert_eq!(deployed(&json!([])), json!({}));
    }

    #[test]
    fn exposure_comes_from_middlewares_and_flows() {
        let flows = vec![
            (
                "utilisateurs".to_string(),
                "project/deployer/ui".to_string(),
                "tailnet".to_string(),
            ),
            (
                "project/deployer/ui".to_string(),
                "data2/keycloak/keycloak".to_string(),
                "sso".to_string(),
            ),
            (
                "github".to_string(),
                "project/deployer/api".to_string(),
                "public".to_string(),
            ),
        ];
        let mw = vec!["private-app@file".to_string()];
        assert_eq!(
            exposure("project/deployer/ui", &mw, &flows),
            vec!["private-app", "tailnet", "sso"]
        );
        assert_eq!(
            exposure("project/deployer/api", &[], &flows),
            vec!["public"]
        );
        assert!(exposure("data2/autre", &[], &flows).is_empty());
    }
}
