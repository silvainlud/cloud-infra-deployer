//! Droits par périmètre : restriction, à la lecture, du résultat enregistré des tâches de lecture/collecte (Keycloak, sauvegardes).
//! Le résultat stocké est global ; chaque lecteur n'en reçoit que ce que sa propre portée couvre (objets résolus seulement, jamais de
//! rattachement approché). Les informations transversales (problèmes, orphelins, avertissements) ne sont montrées qu'avec `tous`.

use crate::access::Access;
use crate::routes::{ApiError, Shared};
use deployer_domain::access::{Permission, Resolver, Visible};
use serde_json::Value;

/// Restreint `result` (résultat d'une tâche `pipeline`) à la portée de l'appelant ; sans effet en modèle historique ou pour les autres tâches.
pub(crate) async fn restrict(
    st: &Shared,
    a: &Access,
    pipeline: &str,
    result: &mut Value,
) -> Result<(), ApiError> {
    let perm = match pipeline {
        deployer_domain::keycloak::PIPELINE_LECTURE => Permission::KeycloakRead,
        deployer_application::backups::overview::READ_PIPELINE_ID => Permission::BackupsRead,
        _ => return Ok(()),
    };
    let Some(visible) = a.visible(perm) else {
        return Ok(());
    };
    let catalog = st.queries.catalog().await?;
    let resolver = Resolver::new(&catalog);
    let admits = |reference: &str| -> bool {
        match resolver.reference(reference) {
            Ok(stack) => match &visible {
                Visible::AllResolved => true,
                Visible::Only(set) => set.contains(&stack),
            },
            Err(f) => {
                tracing::warn!(reference = %f.reference, motif = %f.reason, "droits : objet non résolu, exclu du résultat");
                false
            }
        }
    };
    let global = matches!(visible, Visible::AllResolved);
    if perm == Permission::KeycloakRead {
        filter_keycloak(result, &admits, global);
    } else {
        filter_backups(result, &admits, global);
    }
    Ok(())
}

/// Résultat de `keycloak-lecture` : ne garde que les clients dont la ressource déclarée est admise ; jamais de problème de configuration.
pub(crate) fn filter_keycloak(result: &mut Value, admits: &dyn Fn(&str) -> bool, global: bool) {
    if let Some(realms) = result
        .pointer_mut("/inventaire/realms")
        .and_then(Value::as_array_mut)
    {
        for realm in realms.iter_mut() {
            if let Some(clients) = realm.get_mut("clients").and_then(Value::as_array_mut) {
                clients.retain(|c| {
                    c.get("ressource")
                        .and_then(Value::as_str)
                        .is_some_and(admits)
                });
            }
            if !global {
                realm["erreur"] = Value::Null;
            }
        }
        // Un realm sans client dans la portée est invisible (nom et totaux compris) ; `tous` garde tout.
        if !global {
            realms.retain(|r| {
                r.get("clients")
                    .and_then(Value::as_array)
                    .is_some_and(|c| !c.is_empty())
            });
        }
    }
    if let Some(inv) = result.get_mut("inventaire").and_then(Value::as_object_mut) {
        inv.insert("problemes".into(), Value::Array(vec![]));
    }
}

/// Résultat de `sauvegardes-lecture` : un job reste visible si **toutes** ses sources sont admises ; orphelins, avertissements et erreurs de
/// configuration (transversaux) seulement avec `tous`.
pub(crate) fn filter_backups(result: &mut Value, admits: &dyn Fn(&str) -> bool, global: bool) {
    let mut kept_ns = std::collections::BTreeSet::new();
    if let Some(jobs) = result.get_mut("jobs").and_then(Value::as_array_mut) {
        jobs.retain(|j| {
            let sources: Vec<&str> = j
                .get("sources")
                .and_then(Value::as_array)
                .map(|s| s.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let ok = !sources.is_empty() && sources.iter().all(|s| admits(s));
            if ok {
                if let Some(n) = j.get("namespace").and_then(Value::as_str) {
                    kept_ns.insert(n.to_string());
                }
            }
            ok
        });
    }
    if !global {
        if let Some(ns) = result.get_mut("namespaces").and_then(Value::as_array_mut) {
            ns.retain(|n| {
                n.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|i| kept_ns.contains(i))
            });
        }
        for k in ["orphelins", "avertissements"] {
            if result.get(k).is_some() {
                result[k] = Value::Array(vec![]);
            }
        }
        if result.get("jobs_error").is_some() {
            result["jobs_error"] = Value::Null;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn only_riftbound(r: &str) -> bool {
        r.starts_with("project/riftbound")
    }

    #[test]
    fn backups_keep_only_jobs_fully_inside_the_scope() {
        let mut v = json!({
            "namespaces": [{"id": "rift", "nom": "R"}, {"id": "kc", "nom": "K"}],
            "jobs": [
                {"id": "a", "namespace": "rift", "sources": ["project/riftbound/mongodb#mongodb"]},
                {"id": "b", "namespace": "kc", "sources": ["data2/keycloak/database#postgres"]},
                {"id": "c", "namespace": "rift", "sources": ["project/riftbound/mongodb#m", "data2/keycloak/database#postgres"]},
                {"id": "d", "namespace": "rift", "sources": []}
            ],
            "orphelins": [{"cle": "x"}], "avertissements": ["secret-ish"], "jobs_error": "x"
        });
        filter_backups(&mut v, &only_riftbound, false);
        let ids: Vec<_> = v["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|j| j["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["a"]);
        assert_eq!(v["namespaces"].as_array().unwrap().len(), 1);
        assert!(
            v["orphelins"].as_array().unwrap().is_empty()
                && v["avertissements"].as_array().unwrap().is_empty()
        );
        assert!(!v.to_string().contains("keycloak"), "aucune fuite : {v}");
    }

    #[test]
    fn keycloak_keeps_only_clients_with_an_admitted_resource() {
        let mut v = json!({"inventaire": {"problemes": ["fichier illisible"], "realms": [
        {"realm": "r", "erreur": "x", "clients": [
            {"client": {"client_id": "riftbound-api"}, "ressource": "project/riftbound/api"},
            {"client": {"client_id": "paperless"}, "ressource": "data2/paperless"},
            {"client": {"client_id": "orphelin"}, "ressource": null}
        ]}]}});
        filter_keycloak(&mut v, &only_riftbound, false);
        let clients = v["inventaire"]["realms"][0]["clients"].as_array().unwrap();
        assert_eq!(clients.len(), 1);
        // un realm sans client visible disparaît ; avec `tous` il reste
        let mut w = json!({"inventaire": {"problemes": [], "realms": [
            {"realm": "vide", "erreur": null, "clients": [{"ressource": "data2/paperless"}]},
            {"realm": "plein", "erreur": null, "clients": [{"ressource": "project/riftbound/api"}]}]}});
        let mut all = w.clone();
        filter_keycloak(&mut w, &only_riftbound, false);
        let names: Vec<_> = w["inventaire"]["realms"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["realm"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["plein"]);
        filter_keycloak(&mut all, &|_| true, true);
        assert_eq!(all["inventaire"]["realms"].as_array().unwrap().len(), 2);
        assert!(v["inventaire"]["problemes"].as_array().unwrap().is_empty());
        assert!(!v.to_string().contains("paperless"));
    }
}
