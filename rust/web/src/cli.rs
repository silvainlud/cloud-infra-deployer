//! Sous-commandes en ligne de commande du binaire : `valider`, `diagnostic`, `sante`, `version`.
//! Les mêmes que le deploy-gateway Go, avec les mêmes sorties et variables d'environnement.

use crate::gateway_config::{coolify_pair, load_resources, EnvFn};
use deployer_adapters::coolify_deployer::DEFAULT_ENVS_PATH;
use deployer_adapters::HttpCoolifyDeployer;
use deployer_application::deploy::diagnose_resource;
use std::io::Write;

fn resources_path(env: EnvFn, arg: Option<&String>) -> String {
    arg.cloned()
        .or_else(|| env("DEPLOY_RESSOURCES_FILE"))
        .unwrap_or_else(|| "/config/ressources.yaml".into())
}

/// `valider <ressources.yaml>` : utilisé par la CI de cloud-infra.
pub fn validate(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    let [path] = args else {
        return Err("usage: deployer-web valider <ressources.yaml>".into());
    };
    let c = load_resources(std::path::Path::new(path))?;
    let _ = writeln!(
        out,
        "OK: {} ressource(s), sha256={}",
        c.resources.len(),
        c.sha256
    );
    Ok(())
}

/// `diagnostic <alias> [ressources.yaml]` : lecture seule de Coolify. Nécessite `COOLIFY_<NOM>_URL` et `_TOKEN`.
pub async fn diagnostic(
    args: &[String],
    env: EnvFn<'_>,
    out: &mut dyn Write,
) -> Result<(), String> {
    if args.is_empty() || args.len() > 2 {
        return Err("usage: deployer-web diagnostic <alias> [ressources.yaml]".into());
    }
    let cfg = load_resources(std::path::Path::new(&resources_path(env, args.get(1))))?;
    let alias = &args[0];
    let res = cfg
        .resources
        .get(alias)
        .ok_or_else(|| format!("alias {alias:?} absent du fichier"))?;
    let name = &cfg.servers[&res.server].coolify;
    let (url, token) = coolify_pair(env, name)?;
    let envs_path = env("DEPLOY_COOLIFY_ENVS_PATH").unwrap_or_else(|| DEFAULT_ENVS_PATH.into());
    let client = HttpCoolifyDeployer::new(&url, &token, &envs_path);
    let (ok, report) = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        diagnose_resource(alias, res, &client, client.base(), &envs_path),
    )
    .await
    .map_err(|_| "diagnostic : délai dépassé".to_string())?;
    let _ = out.write_all(report.as_bytes());
    if ok {
        Ok(())
    } else {
        Err("diagnostic : problème détecté".into())
    }
}

/// `sante` : interroge `/healthz` en local (HEALTHCHECK du conteneur, sans curl).
pub async fn health(env: EnvFn<'_>) -> Result<(), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // Port sondé selon le mode : ui → DEPLOYER_LISTEN (8080), gateway → DEPLOY_LISTEN (8081), all/absent → DEPLOY_LISTEN (8080).
    let mode = crate::config::Mode::parse(env("DEPLOYER_MODE").as_deref())?;
    let (var, default) = match mode {
        crate::config::Mode::Ui => ("DEPLOYER_LISTEN", "0.0.0.0:8080"),
        crate::config::Mode::Gateway => ("DEPLOY_LISTEN", "0.0.0.0:8081"),
        crate::config::Mode::All => ("DEPLOY_LISTEN", ":8080"),
    };
    let listen = env(var).unwrap_or_else(|| default.into());
    let port = listen
        .rsplit(':')
        .next()
        .filter(|p| p.parse::<u16>().is_ok())
        .ok_or(format!("{var} invalide"))?;
    let probe = async {
        let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
            .await
            .map_err(|e| e.to_string())?;
        s.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")
            .await
            .map_err(|e| e.to_string())?;
        let mut buf = String::new();
        s.read_to_string(&mut buf)
            .await
            .map_err(|e| e.to_string())?;
        let line = buf.lines().next().unwrap_or("").to_string();
        if line.contains(" 200") {
            Ok(())
        } else {
            Err(format!("healthz: {line}"))
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(4), probe)
        .await
        .map_err(|_| "healthz: délai dépassé".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn write_file(content: &str) -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.yaml");
        std::fs::write(&p, content).unwrap();
        let s = p.to_string_lossy().to_string();
        (d, s)
    }

    #[test]
    fn validate_prints_the_count_and_the_digest() {
        let (_d, p) = write_file(include_str!("../../domain/testdata/valide.yaml"));
        let mut out = vec![];
        validate(&[p], &mut out).unwrap();
        let t = String::from_utf8(out).unwrap();
        assert!(
            t.starts_with("OK: 1 ressource(s), sha256=")
                && t.trim_end().len() == "OK: 1 ressource(s), sha256=".len() + 64,
            "{t}"
        );
    }

    #[test]
    fn validate_refuses_invalid_files_and_wrong_usage() {
        let (_d, p) = write_file("version: 3\n");
        assert!(validate(&[p], &mut vec![]).is_err());
        assert!(validate(&[], &mut vec![]).unwrap_err().contains("usage"));
        assert!(validate(&["a".into(), "b".into()], &mut vec![]).is_err());
        assert!(validate(&["/nonexistent.yaml".into()], &mut vec![]).is_err());
    }

    #[tokio::test]
    async fn diagnostic_checks_usage_alias_and_credentials_before_any_network_call() {
        let (_d, p) = write_file(include_str!("../../domain/testdata/valide.yaml"));
        assert!(diagnostic(&[], &no_env, &mut vec![])
            .await
            .unwrap_err()
            .contains("usage"));
        let e = diagnostic(&["inconnu".into(), p.clone()], &no_env, &mut vec![])
            .await
            .unwrap_err();
        assert!(e.contains("absent du fichier"), "{e}");
        let e = diagnostic(&["x-api".into(), p], &no_env, &mut vec![])
            .await
            .unwrap_err();
        assert!(e.contains("COOLIFY_PROJECT_URL"), "{e}");
    }

    #[tokio::test]
    async fn health_probe_succeeds_only_against_a_healthy_server() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            for code in ["200 OK", "503 Service Unavailable"] {
                let (mut s, _) = l.accept().await.unwrap();
                let mut req = [0u8; 256];
                let _ = s.read(&mut req).await;
                let _ = s
                    .write_all(format!("HTTP/1.0 {code}\r\n\r\n").as_bytes())
                    .await;
            }
        });
        let env = move |k: &str| (k == "DEPLOY_LISTEN").then(|| format!(":{port}"));
        assert!(health(&env).await.is_ok());
        assert!(health(&env).await.unwrap_err().contains("503"));
        let down = |k: &str| (k == "DEPLOY_LISTEN").then(|| ":1".to_string());
        assert!(health(&down).await.is_err());
    }
}
