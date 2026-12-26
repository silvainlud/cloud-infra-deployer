//! Swagger UI, exposé uniquement en mode développement local (`DEPLOYER_AUTH_DEV=1`).

use axum::http::header;
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use axum::Router;

const SPEC: &str = include_str!("openapi.json");

const PAGE: &str = r###"<!doctype html>
<html lang="fr"><head><meta charset="utf-8"><title>deployer — API</title>
<link rel="stylesheet" href="https://unpkg.com/swagger-ui-dist@5/swagger-ui.css"></head>
<body><div id="ui"></div>
<script src="https://unpkg.com/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
<script>SwaggerUIBundle({
  url: "/api/openapi.json", dom_id: "#ui", withCredentials: true,
  // Ordre de la spécification (tâches d'abord), sections repliées, filtre et liens directs.
  tagsSorter: undefined, operationsSorter: undefined,
  docExpansion: "none", defaultModelsExpandDepth: 0, displayRequestDuration: true,
  filter: true, deepLinking: true, persistAuthorization: true
});</script>
</body></html>"###;

pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/openapi.json", get(spec))
        .route("/api/docs", get(|| async { Html(PAGE) }))
}

async fn spec() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json")], SPEC)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    #[test]
    fn la_specification_est_du_json_valide() {
        let v: serde_json::Value = serde_json::from_str(super::SPEC).unwrap();
        assert!(v["paths"]["/api/tasks"].is_object());
    }

    /// Chaque opération a une étiquette déclarée et un identifiant unique ; « Tâches » ouvre la liste.
    #[test]
    fn les_operations_sont_etiquetees_et_ordonnees() {
        let v: serde_json::Value = serde_json::from_str(super::SPEC).unwrap();
        let tags: Vec<&str> = v["tags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(tags[0], "Tâches");
        let mut ids = BTreeSet::new();
        for (path, ops) in v["paths"].as_object().unwrap() {
            for (m, op) in ops.as_object().unwrap() {
                let etiquettes = op["tags"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{m} {path} sans tags"));
                for t in etiquettes {
                    assert!(
                        tags.contains(&t.as_str().unwrap()),
                        "{m} {path} : étiquette inconnue {t}"
                    );
                }
                let id = op["operationId"]
                    .as_str()
                    .unwrap_or_else(|| panic!("{m} {path} sans operationId"));
                assert!(ids.insert(id.to_string()), "operationId en double : {id}");
            }
        }
    }

    /// Chaque route des deux routeurs (interface et proxy de déploiement) est documentée, et inversement.
    #[test]
    fn toutes_les_routes_sont_documentees() {
        let v: serde_json::Value = serde_json::from_str(super::SPEC).unwrap();
        let documentees: BTreeSet<(String, String)> = v["paths"]
            .as_object()
            .unwrap()
            .iter()
            .flat_map(|(path, ops)| {
                ops.as_object()
                    .unwrap()
                    .keys()
                    .map(move |m| (m.to_uppercase(), path.clone()))
            })
            .collect();
        // Le retour de connexion OIDC n'est pas appelé à la main : il n'a pas de fiche.
        let sans_fiche = [("GET", "/auth/callback")];
        let routees: BTreeSet<(String, String)> = crate::routes::ROUTES
            .iter()
            .chain(crate::gateway::ROUTES)
            .filter(|r| !sans_fiche.contains(r))
            .map(|(m, p)| (m.to_string(), p.to_string()))
            .collect();
        let manquantes: Vec<_> = routees.difference(&documentees).collect();
        let en_trop: Vec<_> = documentees.difference(&routees).collect();
        assert!(
            manquantes.is_empty(),
            "routes sans fiche openapi : {manquantes:?}"
        );
        assert!(
            en_trop.is_empty(),
            "fiches openapi sans route : {en_trop:?}"
        );
    }
}
