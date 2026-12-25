//! Modes de démarrage `DEPLOYER_MODE` testés sur le vrai binaire : validation de configuration, sonde de santé, routes exposées.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_deployer-web");
const RESOURCES: &str = r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  api-prod:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$', rollback: true }
"#;

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn command(args: &[&str], env: &[(&str, String)]) -> Command {
    let mut c = Command::new(BIN);
    // Hors du dépôt : le binaire ne doit pas charger le `.env.local` de développement.
    c.args(args)
        .current_dir("/")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

/// Tue le processus à la sortie du test, même en cas d'échec d'assertion.
struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn get(port: u16, path: &str) -> Option<String> {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    write!(s, "GET {path} HTTP/1.0\r\nHost: localhost\r\n\r\n").ok()?;
    let mut buf = String::new();
    s.read_to_string(&mut buf).ok()?;
    Some(buf)
}

fn wait_up(port: u16, child: &mut Guard) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(20) {
        if let Some(r) = get(port, "/healthz") {
            if r.starts_with("HTTP/1.0 200") || r.starts_with("HTTP/1.1 200") {
                return;
            }
        }
        if let Some(st) = child.0.try_wait().unwrap() {
            let mut err = String::new();
            if let Some(mut e) = child.0.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            panic!("processus arrêté trop tôt : {st} : {err}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("le serveur n'a pas démarré");
}

fn status_line(r: &str) -> &str {
    r.lines().next().unwrap_or("")
}

#[test]
fn unknown_mode_is_refused_with_exit_code_2() {
    let out = command(&["serve"], &[("DEPLOYER_MODE", "proxy".into())])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("DEPLOYER_MODE"));
}

#[test]
fn ui_mode_requires_oidc_but_not_the_deployment_variables() {
    let out = command(&["serve"], &[("DEPLOYER_MODE", "ui".into())])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("OIDC_ISSUER"));
}

#[test]
fn ui_mode_starts_without_deploy_variables_and_does_not_expose_the_proxy() {
    let (port, dir) = (free_port(), tempfile::tempdir().unwrap());
    let env = [
        ("DEPLOYER_MODE", "ui".to_string()),
        ("DEPLOYER_AUTH_DEV", "1".into()),
        ("DEPLOYER_LISTEN", format!("127.0.0.1:{port}")),
        ("DEPLOYER_DATA_DIR", dir.path().display().to_string()),
        ("CLOUD_INFRA_DIR", dir.path().display().to_string()),
    ];
    let mut g = Guard(command(&["serve"], &env).spawn().unwrap());
    wait_up(port, &mut g);
    // L'API existe (401 sans session) ; le proxy /v1 n'est pas servi.
    assert!(get(port, "/api/me").unwrap().contains(" 401"));
    assert!(get(port, "/v1/deployments/x").unwrap().contains(" 404"));
    // La sonde du conteneur suit le port de l'interface.
    assert!(command(&["sante"], &env).status().unwrap().success());
}

#[test]
fn gateway_mode_needs_no_keycloak_and_exposes_only_the_proxy() {
    let (port, dir) = (free_port(), tempfile::tempdir().unwrap());
    let file = dir.path().join("ressources.yaml");
    std::fs::write(&file, RESOURCES).unwrap();
    let env = [
        ("DEPLOYER_MODE", "gateway".to_string()),
        ("DEPLOY_LISTEN", format!("127.0.0.1:{port}")),
        ("DEPLOY_RESSOURCES_FILE", file.display().to_string()),
        ("DEPLOY_OWNER_IDS", "1".into()),
        ("DEPLOY_OIDC_JWKS_URL", "http://127.0.0.1:1/jwks".into()),
        ("COOLIFY_PROJECT_URL", "http://127.0.0.1:1".into()),
        ("COOLIFY_PROJECT_TOKEN", "jeton-de-test".into()),
        ("DEPLOYER_DATA_DIR", dir.path().display().to_string()),
    ];
    let mut g = Guard(command(&["serve"], &env).spawn().unwrap());
    wait_up(port, &mut g);
    let me = get(port, "/api/me").unwrap();
    assert!(status_line(&me).contains(" 404"), "{}", status_line(&me));
    assert!(command(&["sante"], &env).status().unwrap().success());
    assert!(dir.path().join("deployer.db").exists());
}

#[test]
fn ui_and_gateway_processes_start_together_on_the_same_data_directory() {
    let (ui_port, gw_port, dir) = (free_port(), free_port(), tempfile::tempdir().unwrap());
    let file = dir.path().join("ressources.yaml");
    std::fs::write(&file, RESOURCES).unwrap();
    let data = dir.path().join("data");
    let common = |mode: &'static str, port_var: &'static str, port: u16| {
        vec![
            ("DEPLOYER_MODE", mode.to_string()),
            (port_var, format!("127.0.0.1:{port}")),
            ("DEPLOYER_DATA_DIR", data.display().to_string()),
            ("CLOUD_INFRA_DIR", dir.path().display().to_string()),
        ]
    };
    let mut ui_env = common("ui", "DEPLOYER_LISTEN", ui_port);
    ui_env.push(("DEPLOYER_AUTH_DEV", "1".into()));
    let mut gw_env = common("gateway", "DEPLOY_LISTEN", gw_port);
    gw_env.extend([
        ("DEPLOY_RESSOURCES_FILE", file.display().to_string()),
        ("DEPLOY_OWNER_IDS", "1".into()),
        ("DEPLOY_OIDC_JWKS_URL", "http://127.0.0.1:1/jwks".into()),
        ("COOLIFY_PROJECT_URL", "http://127.0.0.1:1".into()),
        ("COOLIFY_PROJECT_TOKEN", "jeton-de-test".into()),
    ]);
    // Démarrage simultané : ouverture et migration concurrentes de la même base.
    let mut ui = Guard(command(&["serve"], &ui_env).spawn().unwrap());
    let mut gw = Guard(command(&["serve"], &gw_env).spawn().unwrap());
    wait_up(ui_port, &mut ui);
    wait_up(gw_port, &mut gw);
    assert!(data.join("deployer.db").exists());
}
