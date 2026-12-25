//! Commande traefik-writer : écrit la configuration dynamique de Traefik (image minimale du service éphémère).
//!
//! ```text
//! traefik-writer appliquer        lit FICHIERS_B64 (base64 d'un JSON {"commit","fichiers":{nom:base64}}), sauvegarde puis écrit
//! traefik-writer restaurer <id>   remet l'état d'une entrée d'historique
//! traefik-writer lister           liste l'historique
//! ```
//!
//! Variables : CIBLE (dossier surveillé), HISTORIQUE (hors CIBLE), HISTORIQUE_MAX (1 à 50, défaut 10).
//! La dernière ligne de la sortie standard est un JSON de résultat ; code de sortie 0 si ok, 1 sinon.

use base64::Engine;
use deployer_adapters::FsWriter;
use deployer_domain::traefik::{Batch, WriterResult};
use std::io::Write;

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

fn main() {
    std::process::exit(run(
        &std::env::args().skip(1).collect::<Vec<_>>(),
        &env,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    ));
}

fn read_batch(b64: &str) -> Result<Batch, String> {
    if b64.is_empty() {
        return Err("FICHIERS_B64 absent".into());
    }
    let raw = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("FICHIERS_B64 : {e}"))?;
    serde_json::from_slice(&raw).map_err(|e| format!("lot illisible : {e}"))
}

fn finish(out: &mut dyn Write, mut res: WriterResult, err: Option<String>) -> i32 {
    if let Some(e) = err {
        res.ok = false;
        res.error = e;
    }
    let _ = writeln!(out, "{}", serde_json::to_string(&res).unwrap_or_default());
    if res.ok {
        0
    } else {
        1
    }
}

fn run(
    args: &[String],
    env: &dyn Fn(&str) -> String,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(cmd) = args.first() else {
        let _ = writeln!(
            err,
            "usage: traefik-writer appliquer | restaurer <id> | lister | version"
        );
        return 2;
    };
    if cmd == "version" {
        let _ = writeln!(
            out,
            "{}",
            option_env!("TRAEFIK_WRITER_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
        );
        return 0;
    }
    let max = match env("HISTORIQUE_MAX").as_str() {
        "" => 10,
        v => match v.parse::<usize>() {
            Ok(n) => n,
            Err(_) => {
                return finish(
                    out,
                    WriterResult::default(),
                    Some("HISTORIQUE_MAX invalide".into()),
                )
            }
        },
    };
    let w = FsWriter::new(env("CIBLE"), env("HISTORIQUE"), max);
    match cmd.as_str() {
        "appliquer" => match read_batch(&env("FICHIERS_B64")) {
            Err(e) => finish(out, WriterResult::default(), Some(e)),
            Ok(b) => {
                let (res, r) = w.apply(&b);
                finish(out, res, r.err())
            }
        },
        "restaurer" => match args {
            [_, id] => {
                let (res, r) = w.restore(id);
                finish(out, res, r.err())
            }
            _ => finish(out, WriterResult::default(), Some("restaurer <id>".into())),
        },
        "lister" => match w.list() {
            Err(e) => finish(out, WriterResult::default(), Some(e)),
            Ok(ids) => {
                let _ = writeln!(
                    out,
                    "{}",
                    serde_json::json!({"ok": true, "historique": ids})
                );
                0
            }
        },
        _ => {
            let _ = writeln!(err, "commande inconnue");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn run_with(args: &[&str], vars: &[(&str, String)]) -> (i32, String) {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        let env = move |k: &str| {
            vars.iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let mut out = vec![];
        let code = run(&s(args), &env, &mut out, &mut vec![]);
        (code, String::from_utf8(out).unwrap())
    }

    fn payload(files: &[(&str, &str)]) -> String {
        base64::engine::general_purpose::STANDARD
            .encode(serde_json::to_vec(&Batch::new("abc", files)).unwrap())
    }

    #[test]
    fn apply_prints_a_json_result_line_and_list_shows_the_history() {
        let root = tempfile::tempdir().unwrap();
        let vars = vec![
            (
                "CIBLE",
                root.path().join("dynamic").to_string_lossy().to_string(),
            ),
            (
                "HISTORIQUE",
                root.path().join("histo").to_string_lossy().to_string(),
            ),
            ("FICHIERS_B64", payload(&[("a.yml", "http: {}\n")])),
        ];
        let (code, out) = run_with(&["appliquer"], &vars);
        assert_eq!(code, 0, "{out}");
        let r: WriterResult = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        assert!(r.ok && r.written == ["a.yml"] && r.first);
        let (code, out) = run_with(&["lister"], &vars);
        assert_eq!(code, 0);
        assert!(out.contains("\"historique\""), "{out}");
        let (code, out) = run_with(&["restaurer", &r.backup], &vars);
        assert_eq!(code, 0, "{out}");
    }

    #[test]
    fn errors_give_a_json_line_and_exit_code_1() {
        let (code, out) = run_with(&["appliquer"], &[]);
        assert_eq!(code, 1);
        assert!(out.contains("FICHIERS_B64 absent"), "{out}");
        let (code, out) = run_with(&["appliquer"], &[("FICHIERS_B64", "%%%".into())]);
        assert!(code == 1 && out.contains("FICHIERS_B64"), "{out}");
        let (code, _) = run_with(&["appliquer"], &[("HISTORIQUE_MAX", "x".into())]);
        assert_eq!(code, 1);
        assert_eq!(run_with(&[], &[]).0, 2);
        assert_eq!(run_with(&["inconnue"], &[]).0, 2);
        assert_eq!(run_with(&["version"], &[]).0, 0);
        assert_eq!(run_with(&["restaurer"], &[]).0, 1);
    }
}
