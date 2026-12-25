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
<script>SwaggerUIBundle({url: "/api/openapi.json", dom_id: "#ui", withCredentials: true});</script>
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
    #[test]
    fn la_specification_est_du_json_valide() {
        let v: serde_json::Value = serde_json::from_str(super::SPEC).unwrap();
        assert!(v["paths"]["/api/runs"].is_object());
    }
}
