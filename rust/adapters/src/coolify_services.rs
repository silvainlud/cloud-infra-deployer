//! Surface « services » et « proxy » de l'API Coolify, utilisée seulement par la synchronisation Traefik. Les routes viennent de
//! l'OpenAPI de la branche v4.x : à confirmer sur la version installée.

use crate::coolify_deployer::HttpCoolifyDeployer;
use async_trait::async_trait;
use base64::Engine;
use deployer_application::deploy::CoolifyError;
use deployer_application::traefik::{CreateService, ProxyState, ServiceInfo, TraefikCoolify};
use serde::Deserialize;

fn esc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

fn unreadable(op: &str) -> CoolifyError {
    CoolifyError::Other(format!("{op}: réponse illisible"))
}

#[async_trait]
impl TraefikCoolify for HttpCoolifyDeployer {
    async fn create_service(&self, s: CreateService) -> Result<String, CoolifyError> {
        let body = serde_json::json!({
            "name": s.name,
            "project_uuid": s.project_uuid,
            "environment_name": s.environment,
            "server_uuid": s.server_uuid,
            "instant_deploy": true,
            "docker_compose_raw": b64(&s.compose),
        });
        let op = "création du service";
        let data = self
            .call(op, reqwest::Method::POST, "/api/v1/services", Some(body))
            .await?;
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            uuid: String,
        }
        let r: R = serde_json::from_slice(&data).map_err(|_| unreadable(op))?;
        if r.uuid.is_empty() {
            return Err(CoolifyError::Other("service non créé".into()));
        }
        Ok(r.uuid)
    }

    async fn service_logs(
        &self,
        uuid: &str,
        sub: &str,
        lines: u32,
    ) -> Result<String, CoolifyError> {
        let op = "logs du service";
        let path = format!(
            "/api/v1/services/{}/logs?sub_service_name={}&lines={lines}",
            esc(uuid),
            esc(sub)
        );
        let data = self.call(op, reqwest::Method::GET, &path, None).await?;
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            logs: String,
        }
        Ok(serde_json::from_slice::<R>(&data)
            .map_err(|_| unreadable(op))?
            .logs)
    }

    async fn delete_service(&self, uuid: &str) -> Result<(), CoolifyError> {
        let path = format!(
            "/api/v1/services/{}?delete_configurations=true&delete_volumes=true&docker_cleanup=true&delete_connected_networks=true",
            esc(uuid)
        );
        self.call(
            "suppression du service",
            reqwest::Method::DELETE,
            &path,
            None,
        )
        .await
        .map(|_| ())
    }

    async fn list_services(&self) -> Result<Vec<ServiceInfo>, CoolifyError> {
        let op = "liste des services";
        let data = self
            .call(op, reqwest::Method::GET, "/api/v1/services", None)
            .await?;
        #[derive(Deserialize)]
        struct S {
            #[serde(default)]
            uuid: String,
            #[serde(default)]
            name: String,
            #[serde(default)]
            status: String,
        }
        let l: Vec<S> = serde_json::from_slice(&data).map_err(|_| unreadable(op))?;
        Ok(l.into_iter()
            .map(|s| ServiceInfo {
                uuid: s.uuid,
                name: s.name,
                status: s.status,
            })
            .collect())
    }

    async fn read_proxy(&self, server: &str) -> Result<ProxyState, CoolifyError> {
        let op = "lecture du proxy";
        let data = self
            .call(
                op,
                reqwest::Method::GET,
                &format!("/api/v1/servers/{}/proxy", esc(server)),
                None,
            )
            .await?;
        #[derive(Deserialize)]
        struct P {
            #[serde(default)]
            proxy_type: Option<String>,
            #[serde(default)]
            status: Option<String>,
            #[serde(default)]
            configuration: Option<String>,
        }
        let p: P = serde_json::from_slice(&data).map_err(|_| unreadable(op))?;
        Ok(ProxyState {
            kind: p.proxy_type.unwrap_or_default(),
            status: p.status.unwrap_or_default(),
            configuration: p.configuration.unwrap_or_default(),
        })
    }

    async fn write_proxy_configuration(
        &self,
        server: &str,
        compose: &str,
    ) -> Result<(), CoolifyError> {
        let body = serde_json::json!({"configuration": b64(compose)});
        self.call(
            "écriture de la configuration du proxy",
            reqwest::Method::PUT,
            &format!("/api/v1/servers/{}/proxy/configuration", esc(server)),
            Some(body),
        )
        .await
        .map(|_| ())
    }

    async fn restart_proxy(&self, server: &str) -> Result<(), CoolifyError> {
        self.call(
            "redémarrage du proxy",
            reqwest::Method::POST,
            &format!("/api/v1/servers/{}/proxy/restart", esc(server)),
            None,
        )
        .await
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::http::{Method, Uri};
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

    async fn serve(reply: fn(&str, &str) -> (u16, &'static str)) -> (String, Seen) {
        let seen: Seen = Arc::default();
        let s2 = seen.clone();
        let app = axum::Router::new().fallback(move |m: Method, u: Uri, b: Bytes| {
            let seen = s2.clone();
            async move {
                let pq = u
                    .path_and_query()
                    .map(|p| p.to_string())
                    .unwrap_or_default();
                seen.lock().unwrap().push((
                    m.to_string(),
                    pq.clone(),
                    String::from_utf8_lossy(&b).to_string(),
                ));
                let (code, body) = reply(m.as_str(), &pq);
                (axum::http::StatusCode::from_u16(code).unwrap(), body)
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (format!("http://{addr}/"), seen)
    }

    fn client(base: &str) -> HttpCoolifyDeployer {
        HttpCoolifyDeployer::new(base, "SECRET-TOKEN", "/api/v1/applications/{uuid}/envs")
    }

    #[tokio::test]
    async fn a_service_is_created_with_a_base64_compose_and_deleted_with_its_volumes() {
        let (base, seen) = serve(|m, _| match m {
            "POST" => (201, r#"{"uuid":"svc1"}"#),
            _ => (200, "{}"),
        })
        .await;
        let c = client(&base);
        let uuid = c
            .create_service(CreateService {
                name: "traefik-sync-x".into(),
                project_uuid: "p".into(),
                environment: "production".into(),
                server_uuid: "s".into(),
                compose: "services: {}\n".into(),
            })
            .await
            .unwrap();
        assert_eq!(uuid, "svc1");
        c.delete_service("svc1").await.unwrap();
        let s = seen.lock().unwrap();
        let body: serde_json::Value = serde_json::from_str(&s[0].2).unwrap();
        assert_eq!(body["instant_deploy"], true);
        assert_eq!(body["docker_compose_raw"], b64("services: {}\n"));
        assert_eq!(
            (s[0].0.as_str(), s[0].1.as_str()),
            ("POST", "/api/v1/services")
        );
        assert!(
            s[1].1.starts_with(
                "/api/v1/services/svc1?delete_configurations=true&delete_volumes=true"
            ),
            "{}",
            s[1].1
        );
        assert_eq!(s[1].0, "DELETE");
    }

    #[tokio::test]
    async fn a_missing_uuid_means_the_service_was_not_created() {
        let (base, _) = serve(|_, _| (200, "{}")).await;
        let e = client(&base)
            .create_service(CreateService {
                name: "n".into(),
                project_uuid: "p".into(),
                environment: "e".into(),
                server_uuid: "s".into(),
                compose: "x".into(),
            })
            .await
            .unwrap_err();
        assert!(e.to_string().contains("non créé"));
    }

    #[tokio::test]
    async fn logs_services_and_proxy_are_read() {
        let (base, seen) = serve(|_, p| {
            if p.contains("/logs") {
                (200, r#"{"logs":"ligne"}"#)
            } else if p.contains("/proxy") {
                (
                    200,
                    r#"{"proxy_type":"TRAEFIK","status":"running","configuration":"name: x"}"#,
                )
            } else {
                (
                    200,
                    r#"[{"uuid":"u","name":"traefik-sync-a","status":"running"}]"#,
                )
            }
        })
        .await;
        let c = client(&base);
        assert_eq!(
            c.service_logs("svc 1", "traefik-writer", 50).await.unwrap(),
            "ligne"
        );
        assert_eq!(c.list_services().await.unwrap()[0].name, "traefik-sync-a");
        let p = c.read_proxy("srv").await.unwrap();
        assert_eq!(
            (p.status.as_str(), p.configuration.as_str()),
            ("running", "name: x")
        );
        assert_eq!(
            seen.lock().unwrap()[0].1,
            "/api/v1/services/svc%201/logs?sub_service_name=traefik-writer&lines=50"
        );
    }

    #[tokio::test]
    async fn the_proxy_configuration_is_put_in_base64_and_restart_is_a_post() {
        let (base, seen) = serve(|_, _| (200, "{}")).await;
        let c = client(&base);
        c.write_proxy_configuration("srv", "name: coolify-proxy\n")
            .await
            .unwrap();
        c.restart_proxy("srv").await.unwrap();
        let s = seen.lock().unwrap();
        assert_eq!(
            (s[0].0.as_str(), s[0].1.as_str()),
            ("PUT", "/api/v1/servers/srv/proxy/configuration")
        );
        let body: serde_json::Value = serde_json::from_str(&s[0].2).unwrap();
        assert_eq!(body["configuration"], b64("name: coolify-proxy\n"));
        assert_eq!(
            (s[1].0.as_str(), s[1].1.as_str()),
            ("POST", "/api/v1/servers/srv/proxy/restart")
        );
    }

    #[tokio::test]
    async fn errors_never_carry_the_token() {
        let (base, _) = serve(|_, _| (403, r#"{"message":"forbidden"}"#)).await;
        let e = client(&base).read_proxy("srv").await.unwrap_err();
        assert!(
            e.to_string().contains("HTTP 403") && !e.to_string().contains("SECRET-TOKEN"),
            "{e}"
        );
    }
}
