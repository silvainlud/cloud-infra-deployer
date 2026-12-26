//! Mode de lancement unique testé sur le vrai binaire : validation de configuration, sonde de santé, interface et API des tâches
//! (session sur un port, jeton GitHub sur l'autre) dans le même processus.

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

/// Requête HTTP/1.0 avec en-têtes et corps ; renvoie la réponse brute.
fn request(port: u16, method: &str, path: &str, headers: &[&str], body: &str) -> Option<String> {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let extra: String = headers.iter().map(|h| format!("{h}\r\n")).collect();
    write!(
        s,
        "{method} {path} HTTP/1.0\r\nHost: localhost\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .ok()?;
    let mut buf = String::new();
    s.read_to_string(&mut buf).ok()?;
    Some(buf)
}

fn body_of(r: &str) -> &str {
    r.split_once("\r\n\r\n").map_or("", |(_, b)| b)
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
fn the_old_mode_variable_and_the_gateway_subcommand_are_refused_with_exit_code_2() {
    for mode in ["ui", "gateway", "all", "proxy"] {
        let out = command(&["serve"], &[("DEPLOYER_MODE", mode.into())])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{mode}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("DEPLOYER_MODE"),
            "{mode}"
        );
    }
    let out = command(&["gateway"], &[]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("gateway"));
}

#[test]
fn serve_requires_oidc_but_not_the_deployment_variables() {
    let out = command(&["serve"], &[]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("OIDC_ISSUER"));
}

#[test]
fn serve_without_a_resources_file_has_no_github_listener() {
    let (port, dir) = (free_port(), tempfile::tempdir().unwrap());
    let env = [
        ("DEPLOYER_AUTH_DEV", "1".to_string()),
        ("DEPLOYER_LISTEN", format!("127.0.0.1:{port}")),
        ("DEPLOYER_DATA_DIR", dir.path().display().to_string()),
        ("CLOUD_INFRA_DIR", dir.path().display().to_string()),
    ];
    let mut g = Guard(command(&["serve"], &env).spawn().unwrap());
    wait_up(port, &mut g);
    // L'API existe (401 sans session) ; sans fichier de ressources, aucune tâche GitHub n'est ouverte.
    assert!(get(port, "/api/me").unwrap().contains(" 401"));
    // La sonde du conteneur suit le port de l'interface.
    assert!(command(&["sante"], &env).status().unwrap().success());
}

/// Interface et API des tâches (deux écouteurs) dans un seul processus : une tâche lancée par l'API est tracée et son résultat se lit.
#[test]
fn one_process_serves_the_interface_and_the_task_api_on_both_listeners() {
    let (ui_port, gw_port, dir) = (free_port(), free_port(), tempfile::tempdir().unwrap());
    // ressources.yaml est lu dans le dépôt lu : aucune variable dédiée.
    let cfg_dir = dir.path().join("src/project/deployer/config");
    std::fs::create_dir_all(&cfg_dir).unwrap();
    std::fs::write(cfg_dir.join("ressources.yaml"), RESOURCES).unwrap();
    let env = [
        ("DEPLOYER_AUTH_DEV", "1".to_string()),
        ("DEPLOYER_LISTEN", format!("127.0.0.1:{ui_port}")),
        ("DEPLOY_LISTEN", format!("127.0.0.1:{gw_port}")),
        ("DEPLOY_OWNER_IDS", "1".into()),
        ("DEPLOY_OIDC_JWKS_URL", "http://127.0.0.1:1/jwks".into()),
        ("COOLIFY_PROJECT_URL", "http://127.0.0.1:1".into()),
        ("COOLIFY_PROJECT_TOKEN", "jeton-de-test".into()),
        (
            "DEPLOYER_DATA_DIR",
            dir.path().join("data").display().to_string(),
        ),
        ("CLOUD_INFRA_DIR", dir.path().display().to_string()),
    ];
    let mut g = Guard(command(&["serve"], &env).spawn().unwrap());
    wait_up(ui_port, &mut g);
    wait_up(gw_port, &mut g);
    // Le port GitHub exige un jeton OIDC ; l'interface exige une session ; les anciennes routes /v1 n'existent plus.
    assert!(status_line(&get(gw_port, "/api/pipelines").unwrap()).contains(" 401"));
    assert!(status_line(&get(gw_port, "/api/tasks/x").unwrap()).contains(" 401"));
    assert!(status_line(&get(gw_port, "/v1/deployments/x").unwrap()).contains(" 404"));
    assert!(status_line(&get(ui_port, "/api/tasks").unwrap()).contains(" 401"));
    // Connexion de développement : le cookie de session.
    let login = get(ui_port, "/auth/login").unwrap();
    let cookie = login
        .lines()
        .find_map(|l| {
            l.strip_prefix("set-cookie: ")
                .or_else(|| l.strip_prefix("Set-Cookie: "))
        })
        .and_then(|c| c.split(';').next())
        .expect("cookie de session")
        .to_string();
    let cookie_h = format!("Cookie: {cookie}");
    let post_h = "X-Requested-With: deployer";
    // Soumission : 202 avec l'identifiant (et pas de résultat inline).
    let r = request(
        ui_port,
        "POST",
        "/api/tasks",
        &[&cookie_h, post_h, "Content-Type: application/json"],
        r#"{"pipeline":"verification-coherence"}"#,
    )
    .unwrap();
    assert!(status_line(&r).contains(" 202"), "{r}");
    let v: serde_json::Value = serde_json::from_str(body_of(&r)).unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    // Entrées invalides : 422 avant toute exécution ; pipeline inconnue : 404.
    let r = request(
        ui_port,
        "POST",
        "/api/tasks",
        &[&cookie_h, post_h],
        r#"{"pipeline":"verification-coherence","params":{"x":1}}"#,
    )
    .unwrap();
    assert!(status_line(&r).contains(" 422"), "{r}");
    let r = request(
        ui_port,
        "POST",
        "/api/tasks",
        &[&cookie_h, post_h],
        r#"{"pipeline":"nope"}"#,
    )
    .unwrap();
    assert!(status_line(&r).contains(" 404"), "{r}");
    // Résultat : 202 tant que la tâche tourne, puis 200 avec le statut.
    let t = Instant::now();
    loop {
        let r = request(
            ui_port,
            "GET",
            &format!("/api/tasks/{id}/result"),
            &[&cookie_h],
            "",
        )
        .unwrap();
        if status_line(&r).contains(" 200") {
            let v: serde_json::Value = serde_json::from_str(body_of(&r)).unwrap();
            assert_eq!(v["termine"], true);
            assert_eq!(v["pipeline"], "verification-coherence");
            break;
        }
        assert!(status_line(&r).contains(" 202"), "{r}");
        assert!(t.elapsed() < Duration::from_secs(20), "tâche trop longue");
        std::thread::sleep(Duration::from_millis(100));
    }
    // L'exécution est relue en détail : traces et étapes.
    let r = request(
        ui_port,
        "GET",
        &format!("/api/tasks/{id}"),
        &[&cookie_h],
        "",
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(body_of(&r)).unwrap();
    assert!(v["events"].as_array().is_some_and(|e| !e.is_empty()), "{v}");
    assert!(command(&["sante"], &env).status().unwrap().success());
    assert!(dir.path().join("data/deployer.db").exists());
}
