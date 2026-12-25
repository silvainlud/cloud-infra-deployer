//! Zerobyte v0.47.1 : `GET /volumes` mêle des volumes `managed` (config renseignée) et `filesystem` (config `null`, sourceLocation renseignée).
//! Une réponse illisible dit l'étape, le statut, le type de contenu, le champ fautif et un extrait sans secret.

use axum::http::{header, StatusCode};
use axum::routing::get;
use axum::Router;
use deployer_adapters::HttpZerobyte;
use deployer_application::backups::zerobyte::ZerobytePort;

async fn serve(status: StatusCode, content_type: &'static str, body: &'static str) -> String {
    let app = Router::new().route(
        "/api/v1/volumes",
        get(move || async move { (status, [(header::CONTENT_TYPE, content_type)], body) }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

const VOLUMES: &str = r#"[
 {"id":1,"shortId":"abc123","name":"immich","sourceKind":"managed","config":{"backend":"directory","path":"/data","password":"***"},
  "createdAt":1,"updatedAt":2,"lastHealthCheck":3,"type":"directory","status":"mounted","lastError":null,"autoRemount":true,
  "agentId":"local","trustedRootId":null,"relativePath":null,"sourceLocation":null},
 {"id":2,"shortId":"def456","name":"bield","sourceKind":"filesystem","config":null,
  "createdAt":1,"updatedAt":2,"lastHealthCheck":3,"type":null,"status":"mounted","lastError":null,"autoRemount":false,
  "agentId":"agent-1","trustedRootId":"root-1","relativePath":"bield","sourceLocation":{"machine":"project","location":"app-data","path":"app-data/bield"}}
]"#;

#[tokio::test]
async fn managed_and_filesystem_volumes_are_both_decoded() {
    let url = serve(StatusCode::OK, "application/json", VOLUMES).await;
    let v = HttpZerobyte::new(&url, "k").volumes().await.unwrap();
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].config.backend, "directory");
    assert_eq!(v[1].source_kind, "filesystem");
    assert_eq!(v[1].config.backend, "");
    assert_eq!(v[1].source_location.as_ref().unwrap().machine, "project");
}

#[tokio::test]
async fn an_html_answer_is_named_as_such_with_status_and_content_type() {
    let url = serve(
        StatusCode::OK,
        "text/html; charset=utf-8",
        "<!doctype html><html><body>Connexion <input name=password value=hunter2></body></html>",
    )
    .await;
    let e = HttpZerobyte::new(&url, "k")
        .volumes()
        .await
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("décodage de la liste des volumes impossible"),
        "{e}"
    );
    assert!(e.contains("HTTP 200") && e.contains("text/html"), "{e}");
    assert!(e.contains("page HTML"), "{e}");
    assert!(e.chars().count() < 600, "{e}");
    assert!(!e.contains("illisible"), "{e}");
}

#[tokio::test]
async fn a_json_of_another_shape_names_the_faulty_field_without_its_value() {
    let url = serve(
        StatusCode::OK,
        "application/json",
        r#"[{"id":1,"shortId":42,"name":"x","token":"SECRET-TOKEN-VALUE","password":"SECRET-PW"}]"#,
    )
    .await;
    let e = HttpZerobyte::new(&url, "k")
        .volumes()
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("[0].shortId") || e.contains("shortId"), "{e}");
    assert!(
        e.contains("HTTP 200") && e.contains("application/json"),
        "{e}"
    );
    assert!(
        !e.contains("SECRET-TOKEN-VALUE") && !e.contains("SECRET-PW"),
        "{e}"
    );
    assert!(e.contains("extrait"), "{e}");
}

#[tokio::test]
async fn an_empty_body_and_a_non_json_body_are_distinguished() {
    let url = serve(StatusCode::OK, "application/json", "").await;
    let e = HttpZerobyte::new(&url, "k")
        .volumes()
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("réponse vide"), "{e}");
    let url = serve(StatusCode::OK, "text/plain", "pas du json").await;
    let e = HttpZerobyte::new(&url, "k")
        .volumes()
        .await
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("JSON invalide") && e.contains("text/plain"),
        "{e}"
    );
}
