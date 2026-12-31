//! Vue en lecture seule de Traefik, disponible même sans synchronisation configurée : routes (domaines Coolify et accès déclaré par les
//! compose du dépôt) groupées par serveur, cibles et autorisations de `traefik.yaml`, et variables à régler.
//! Jamais de valeur secrète : seulement des noms de variables et leur présence.

use deployer_domain::domaines::{
    lire_headscale, Headscale, Lecture, VueDomaines, FICHIER_HEADSCALE,
};
use serde_json::{json, Value};
use std::path::Path;

/// Variables d'environnement de la synchronisation Traefik (noms) et exemple de `.env.local` (valeurs fictives).
pub const EXAMPLE_ENV: &str = "DEPLOY_TRAEFIK_COOLIFY=INFRA\nCOOLIFY_INFRA_URL=https://coolify.example.org\nCOOLIFY_INFRA_TOKEN=<jeton Coolify de l'équipe qui voit les deux serveurs>";

fn present(env: &dyn Fn(&str) -> Option<String>, k: &str) -> bool {
    env(k).is_some_and(|v| !v.trim().is_empty())
}

/// État de la configuration : ce qui est réglé, ce qui manque (noms seulement).
pub fn configuration(env: &dyn Fn(&str) -> Option<String>) -> Value {
    let team = env("DEPLOY_TRAEFIK_COOLIFY")
        .map(|t| t.trim().to_uppercase())
        .filter(|t| !t.is_empty());
    let mut missing: Vec<String> = vec![];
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

/// Une route est « OIDC par flux » quand `reseau.yaml` déclare un flux SSO (Keycloak) pour sa stack.
fn sso_flow(path: &str, flows: &[(String, String, String)]) -> bool {
    let within = |p: &str| p == path || p.starts_with(&format!("{path}/"));
    flows
        .iter()
        .any(|(de, vers, v)| v == "sso" && (within(de) || within(vers)))
}

/// Noms (minuscules, sans fournisseur) des middlewares de type `forwardAuth` déclarés dans les fichiers dynamiques du dépôt.
fn forward_auth_names(root: &Path) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let dynamic = dynamic(root);
    for lot in dynamic["lots"].as_array().into_iter().flatten() {
        for f in lot["fichiers"].as_array().into_iter().flatten() {
            for m in f["middlewares"].as_array().into_iter().flatten() {
                if m["type"]
                    .as_str()
                    .is_some_and(|t| t.eq_ignore_ascii_case("forwardAuth"))
                {
                    if let Some(n) = m["nom"].as_str() {
                        out.insert(n.to_lowercase());
                    }
                }
            }
        }
    }
    out
}

/// Routes (domaines Coolify) par serveur puis stack, et `traefik.yaml` du proxy s'il est dans le dépôt.
///
/// `vue` : la vue partagée des domaines, ou la cause pour laquelle elle n'a pas pu être construite. L'accès de chaque route est la
/// configuration **déclarée** par le compose du dépôt (révision indiquée) : le routage effectivement déployé n'est pas vérifié ici.
pub fn depot(root: &Path, vue: Result<&VueDomaines, String>) -> Value {
    let src = root.join("src");
    let flows = flows(root);
    let mut forward_auth = forward_auth_names(root);
    let headscale = lire_headscale(
        std::fs::read_to_string(root.join(FICHIER_HEADSCALE))
            .ok()
            .as_deref(),
    );
    let mut servers: Vec<Value> = vec![];
    let domaines = match vue {
        Err(cause) => json!({"etat": "indisponible", "cause": cause}),
        Ok(v) => {
            forward_auth.extend(v.forward_auth.iter().cloned());
            let mut par_serveur: std::collections::BTreeMap<String, Vec<Value>> =
                Default::default();
            for r in &v.routes {
                let (serveur, stack) = match &r.stack {
                    Some(s) => (s.split('/').next().unwrap_or("").to_string(), s.clone()),
                    None => (
                        "non liées".to_string(),
                        format!("{}/{}", r.team, r.ressource),
                    ),
                };
                let a = crate::status::acces_route(
                    r,
                    &forward_auth,
                    r.stack.as_deref().is_some_and(|s| sso_flow(s, &flows)),
                );
                // Règle du dépôt : tout domaine en `private-app` figure dans le DNS Headscale (ips-tailnet.yaml).
                let dns = match (&headscale, r.acces.est_restreint_vpn()) {
                    (Headscale::Domaines(h), true) => json!(h.contains(&r.exposition.hote)),
                    _ => Value::Null,
                };
                par_serveur.entry(serveur).or_default().push(json!({
                    "stack": stack,
                    "service": r.service,
                    "domaine": r.exposition.url,
                    "port": r.exposition.port_interne,
                    "middlewares": a.middlewares,
                    "reseau": a.reseau,
                    "auth": a.auth,
                    "middlewares_inconnus": a.middlewares_inconnus,
                    "acces": a.etat,
                    "acces_cause": a.cause,
                    "routeur": a.routeur,
                    "dns_headscale": dns,
                    "etat": "url",
                    "source": "coolify",
                    "ressource": r.ressource,
                    "equipe": r.team,
                    "fichier": r.fichier,
                }));
            }
            for e in &v.ressources {
                if e.nb_domaines > 0
                    || (e.kind == deployer_domain::CoolifyKind::Database
                        && matches!(e.lecture, Lecture::Complete))
                {
                    continue;
                }
                let (serveur, stack) = match &e.stack {
                    Some(s) => (s.split('/').next().unwrap_or("").to_string(), s.clone()),
                    None => ("non liées".to_string(), format!("{}/{}", e.team, e.nom)),
                };
                // Une stack sans domaine configuré (lecture complète) n'est pas une route : elle n'est pas listée.
                // Une lecture non vérifiable reste visible avec sa cause.
                let (etat, cause) = match &e.lecture {
                    Lecture::Complete => continue,
                    Lecture::NonVerifiable(c) => ("non_verifiable", json!(c)),
                };
                par_serveur.entry(serveur).or_default().push(json!({
                    "stack": stack, "service": null, "domaine": null, "port": null, "middlewares": [], "reseau": null, "auth": null,
                    "middlewares_inconnus": [], "acces": "inconnu", "acces_cause": cause, "routeur": null, "dns_headscale": null,
                    "etat": etat, "source": "coolify", "ressource": e.nom, "equipe": e.team, "fichier": null,
                }));
            }
            servers = par_serveur
                .into_iter()
                .map(|(serveur, routes)| json!({"serveur": serveur, "routes": routes}))
                .collect();
            json!({
                "etat": "lu",
                "lu_a": v.lu_a,
                "indisponibles": v.equipes_indisponibles,
                "revision": v.revision,
                "composes_illisibles": v.composes_illisibles,
                "provenance": "domaines : Coolify ; accès : labels des compose du dépôt (configuration déclarée, état déployé non vérifié)",
            })
        }
    };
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
    let headscale_etat = match &headscale {
        Headscale::Domaines(_) => json!({"etat": "lu", "fichier": FICHIER_HEADSCALE}),
        Headscale::NonVerifiable(c) => {
            json!({"etat": "non_verifiable", "cause": c, "fichier": FICHIER_HEADSCALE})
        }
    };
    json!({"serveurs": servers, "domaines": domaines, "headscale": headscale_etat, "synchronisation": sync, "dynamique": dynamic(root)})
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
            "note": "Aucun dossier commun/traefik/dynamic dans le dépôt : les routes ne viennent que des domaines Coolify et des labels des compose."});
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

    use deployer_domain::domaines::*;
    use deployer_domain::{Catalog, CoolifyKind, CoolifyLinkEntry, Node};

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let gw = d.path().join("src/project/deployer/api/config");
        std::fs::create_dir_all(&gw).unwrap();
        std::fs::write(gw.join("traefik.yaml"), "version: 1\ncibles:\n  project: { serveur: \"x\" }\n  data2: { serveur: \"y\" }\ndepots: [org/repo]\nrefs: [refs/heads/main]\nenvironnements: [infra-traefik]\nworkflows: [\".github/workflows/a.yml@refs/heads/main\"]\nhistorique: 10\n").unwrap();
        d
    }

    fn vue(compose: &str, domaines: &[(&str, &str)], lecture: Lecture) -> VueDomaines {
        let mut cat = Catalog::default();
        cat.nodes.insert(
            "project/hub".into(),
            Node {
                path: "project/hub".into(),
                server: "project".into(),
                has_compose: true,
                own_services: Default::default(),
                all_services: Default::default(),
                link: Some(CoolifyLinkEntry {
                    coolify: "project".into(),
                    server: "project".into(),
                    uuid: "u1".into(),
                    kind: "service".into(),
                    name: "hub".into(),
                }),
            },
        );
        let inv = InventaireDomaines {
            ressources: vec![RessourceDomaines {
                team: "project".into(),
                uuid: "u1".into(),
                name: "hub".into(),
                kind: CoolifyKind::Service,
                lecture,
                domaines: domaines
                    .iter()
                    .map(|(s, u)| DomaineCoolify {
                        service: Some(s.to_string()),
                        exposition: lire_exposition(u).unwrap(),
                    })
                    .collect(),
            }],
            equipes_indisponibles: [("data2".to_string(), "HTTP 403".to_string())].into(),
            lu_a: "2026-12-31T10:00:00Z".into(),
        };
        construire_vue(
            &cat,
            &inv,
            &[lire_routage_compose(
                "project/hub",
                "src/project/hub/compose.yaml",
                compose,
            )],
        )
    }

    #[test]
    fn missing_variables_are_named_without_values() {
        let c = configuration(&|_| None);
        assert_eq!(c["complete"], false);
        assert_eq!(c["manquant"], json!(["DEPLOY_TRAEFIK_COOLIFY"]));
        let env = |k: &str| match k {
            "DEPLOY_TRAEFIK_COOLIFY" => Some("infra".to_string()),
            "COOLIFY_INFRA_URL" => Some("https://secret-host.test".to_string()),
            _ => None,
        };
        let c = configuration(&env);
        assert_eq!(c["manquant"], json!(["COOLIFY_INFRA_TOKEN"]));
        assert_eq!(c["equipe_coolify"], "INFRA");
        let txt = c.to_string();
        assert!(!txt.contains("secret-host"), "{txt}");
        let all = |_: &str| Some("v".to_string());
        assert_eq!(configuration(&all)["complete"], true);
    }

    #[test]
    fn the_repository_view_lists_routes_per_server_and_the_sync_file() {
        let d = tree();
        let v = vue(
            "services:\n  hub: {}\n",
            &[("hub", "https://hub.example.test:3000")],
            Lecture::Complete,
        );
        let v = depot(d.path(), Ok(&v));
        assert_eq!(v["serveurs"][0]["serveur"], "project");
        let r = &v["serveurs"][0]["routes"][0];
        assert_eq!(r["stack"], "project/hub");
        assert_eq!(r["domaine"], "https://hub.example.test");
        assert_eq!(r["port"], "3000");
        assert_eq!(r["source"], "coolify");
        assert_eq!(r["acces"], "connu");
        assert_eq!(r["fichier"], "src/project/hub/compose.yaml");
        assert_eq!(v["domaines"]["indisponibles"]["data2"], "HTTP 403");
        assert_eq!(v["domaines"]["revision"], Value::Null);
        let s = &v["synchronisation"];
        assert_eq!(s["cibles"], json!(["data2", "project"]));
        assert_eq!(s["depots"], json!(["org/repo"]));
        assert_eq!(s["fichier"], "src/project/deployer/api/config/traefik.yaml");
        assert!(!v.to_string().contains("endpoint.md"));
    }

    #[test]
    fn an_unreadable_domain_list_is_not_reported_as_no_domain() {
        let d = tempfile::tempdir().unwrap();
        let v = vue(
            "services: {}\n",
            &[],
            Lecture::NonVerifiable("HTTP 500".into()),
        );
        let j = depot(d.path(), Ok(&v));
        let r = &j["serveurs"][0]["routes"][0];
        assert_eq!(
            (r["etat"].as_str(), r["acces_cause"].as_str()),
            (Some("non_verifiable"), Some("HTTP 500"))
        );
        let v = vue("services: {}\n", &[], Lecture::Complete);
        // lecture complète sans domaine : la stack n'apparaît pas
        assert_eq!(depot(d.path(), Ok(&v))["serveurs"], json!([]));
        // la vue partagée n'a pas pu être construite : état explicite, aucune route inventée
        let j = depot(d.path(), Err("dépôt illisible".into()));
        assert_eq!(j["serveurs"], json!([]));
        assert_eq!(j["domaines"]["etat"], "indisponible");
    }

    #[test]
    fn an_empty_or_missing_repository_gives_an_empty_view() {
        let d = tempfile::tempdir().unwrap();
        let v = depot(d.path(), Ok(&VueDomaines::default()));
        assert_eq!(v["serveurs"], json!([]));
        assert!(v["synchronisation"].is_null());
        assert_eq!(v["headscale"]["etat"], "non_verifiable");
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
    fn routes_carry_both_axes_and_the_headscale_dns_check() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        std::fs::create_dir_all(r.join("commun/headscale")).unwrap();
        std::fs::write(
            r.join("commun/headscale/ips-tailnet.yaml"),
            "domaines:\n  project:\n    - Deployer.example.test.\n",
        )
        .unwrap();
        let dynd = r.join("commun/traefik/dynamic/commun");
        std::fs::create_dir_all(&dynd).unwrap();
        std::fs::write(dynd.join("auth.yaml"), "http:\n  middlewares:\n    proxy-auth:\n      forwardAuth:\n        address: http://oauth2-proxy:4180\n").unwrap();
        let compose = "services:\n  ui:\n    labels:\n      - coolify.traefik.middlewares=private-app@file\n  ui2:\n    labels:\n      - coolify.traefik.middlewares=private-app@file,proxy-auth@file\n  api: {}\n";
        let v = vue(
            compose,
            &[
                ("ui", "https://deployer.example.test:8080"),
                ("ui2", "https://absent.example.test:8080"),
                ("api", "https://api.example.test/x:8081"),
            ],
            Lecture::Complete,
        );
        let v = depot(r, Ok(&v));
        let routes = v["serveurs"][0]["routes"].as_array().unwrap();
        let by = |dom: &str| {
            routes
                .iter()
                .find(|x| x["domaine"].as_str().is_some_and(|u| u.contains(dom)))
                .unwrap()
        };
        let a = by("deployer.example");
        assert_eq!(
            (a["reseau"].as_str(), a["auth"].as_str()),
            (Some("restreint_vpn"), Some("aucune"))
        );
        assert_eq!(a["dns_headscale"], true);
        let b = by("absent.example");
        assert_eq!(b["auth"], "oidc_forward_auth");
        assert_eq!(b["reseau"], "restreint_vpn");
        assert_eq!(b["dns_headscale"], false);
        // route publique : pas de contrôle DNS ; hôte avec chemin et port interne
        let c = by("api.example");
        assert_eq!(
            (c["reseau"].as_str(), c["dns_headscale"].is_null()),
            (Some("public"), true)
        );
        assert_eq!(c["port"], "8081");
    }
}
