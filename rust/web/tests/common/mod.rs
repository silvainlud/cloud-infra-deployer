//! Aides communes des tests de l'écoute GitHub : soumission d'une tâche avec un jeton, lecture du résultat jusqu'à la fin.
#![allow(dead_code)]

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use deployer_application::RunService;
use deployer_web::{gateway_router, GatewayState};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

pub struct Reply {
    pub status: StatusCode,
    pub headers: axum::http::HeaderMap,
    pub json: Value,
}

pub async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> Reply {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let resp = app
        .clone()
        .oneshot(b.body(Body::from(body.unwrap_or("").to_string())).unwrap())
        .await
        .unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        headers,
        json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

/// `POST /api/tasks` avec le jeton donné.
pub async fn submit(
    gw: &axum::Router,
    token: Option<&str>,
    pipeline: &str,
    params: &Value,
) -> Reply {
    let body = json!({"pipeline": pipeline, "params": params}).to_string();
    send(gw, "POST", "/api/tasks", token, Some(&body)).await
}

/// Relit `GET /api/tasks/{id}/result` jusqu'à la fin de la tâche (tout code autre que 202).
pub async fn finished(gw: &axum::Router, token: &str, id: &str) -> Reply {
    for _ in 0..2000 {
        let r = send(
            gw,
            "GET",
            &format!("/api/tasks/{id}/result"),
            Some(token),
            None,
        )
        .await;
        if r.status != StatusCode::ACCEPTED {
            return r;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("tâche {id} non terminée");
}

/// Soumet et attend : renvoie le résultat de la tâche (ou le refus d'admission tel quel).
pub async fn run(gw: &axum::Router, token: &str, pipeline: &str, params: &Value) -> Reply {
    let r = submit(gw, Some(token), pipeline, params).await;
    if r.status != StatusCode::ACCEPTED {
        return r;
    }
    finished(gw, token, r.json["id"].as_str().unwrap()).await
}

/// Routeur de l'écoute GitHub sur un répartiteur de tâches.
pub fn gateway(
    service: Arc<deployer_application::deploy::DeploymentService>,
    runs: Arc<RunService>,
) -> axum::Router {
    gateway_router(GatewayState {
        service,
        runs,
        version: "t".into(),
    })
}
