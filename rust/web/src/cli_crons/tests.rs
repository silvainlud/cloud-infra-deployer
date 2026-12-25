use super::*;
use std::fs;

const CRONS: &str = "version: 1
ressource: riftbound-batch
destinations:
  spring:
    fichier: src/main/resources/application.properties
    format: properties
    valeur: uuid
  env:
    fichier: .env.prod
    format: dotenv
crons:
  prices:
    nom: Prix
    cron: \"0 6 * * *\"
    chemins: { spring: app.job.prices.healthcheck-uuid, env: HC_PRICES }
  news:
    nom: Actualités
    periode: 1h
";
const UUID: &str = "05712bf6-23b8-4713-ac4d-ff3aec11f734";

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join("src/main/resources")).unwrap();
    fs::write(
        d.path().join("src/main/resources/application.properties"),
        "a=b\n",
    )
    .unwrap();
    fs::write(d.path().join(".env.prod"), "A=b\n").unwrap();
    fs::create_dir_all(d.path().join(".cloud-infra")).unwrap();
    fs::write(d.path().join(".cloud-infra/crons.yaml"), CRONS).unwrap();
    d
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn validation_writes_a_plan_without_secret_and_reports_diagnostics() {
    let d = repo();
    let root = d.path().to_str().unwrap();
    let plan = d.path().join("plan.json");
    let mut out = vec![];
    validate_crons(
        &s(&[
            ".cloud-infra/crons.yaml",
            "--racine",
            root,
            "--ressource",
            "riftbound-batch",
            "--plan",
            plan.to_str().unwrap(),
        ]),
        &mut out,
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("OK: 2 cron(s), 2 destination(s), ressource riftbound-batch, plan sha256="),
        "{text}"
    );
    let p: deployer_domain::crons::Plan =
        serde_json::from_str(&fs::read_to_string(&plan).unwrap()).unwrap();
    assert_eq!(p.check(20), Ok(()));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(&plan).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // destination absente : erreur bloquante, sans plan écrit
    fs::remove_file(d.path().join(".env.prod")).unwrap();
    let mut out = vec![];
    let e =
        validate_crons(&s(&[".cloud-infra/crons.yaml", "--racine", root]), &mut out).unwrap_err();
    assert_eq!(e, "1 erreur(s) de validation");
    assert!(
        String::from_utf8(out).unwrap().contains("❌"),
        "diagnostic attendu"
    );
    assert!(validate_crons(&s(&[]), &mut vec![])
        .unwrap_err()
        .starts_with("usage"));
    assert!(
        validate_crons(&s(&["../x", "--racine", root]), &mut vec![]).is_err(),
        "chemin hors racine"
    );
}

#[test]
fn writing_needs_a_successful_real_run_and_never_prints_values() {
    let d = repo();
    let root = d.path().to_str().unwrap();
    let reply = d.path().join("reponse.json");
    let output = d.path().join("sortie.json");
    let base = [
        ".cloud-infra/crons.yaml",
        "--racine",
        root,
        "--reponse",
        reply.to_str().unwrap(),
        "--sortie",
        output.to_str().unwrap(),
    ];
    let url = format!("https://ping.example/ping/{UUID}");
    let write_reply = |state: &str, dry: bool, urls: bool| {
        let el = |k: &str| serde_json::json!({"type": "cron", "cle": k, "etat": "cree", "url_ping": if urls { url.clone() } else { String::new() }});
        fs::write(&reply, serde_json::json!({"etat": state, "dry_run": dry, "rapport": {"elements": [el("prices"), el("news")]}}).to_string()).unwrap();
    };
    for (state, dry) in [("echec", false), ("reussi", true), ("en_cours", false)] {
        write_reply(state, dry, true);
        assert!(
            write_crons(&s(&base), &mut vec![])
                .unwrap_err()
                .contains("aucune écriture"),
            "{state} {dry}"
        );
    }
    write_reply("reussi", false, false);
    assert!(write_crons(&s(&base), &mut vec![])
        .unwrap_err()
        .contains("pas renvoyé d'URL de ping"));
    write_reply("reussi", false, true);
    let mut out = vec![];
    write_crons(&s(&base), &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(
        !text.contains(UUID) && !text.contains("ping.example"),
        "valeur affichée : {text}"
    );
    assert!(
        text.contains("✅ écrit : .env.prod (dotenv, 1 valeur(s))"),
        "{text}"
    );
    assert_eq!(
        fs::read_to_string(d.path().join(".env.prod")).unwrap(),
        format!("A=b\nHC_PRICES={url}\n")
    );
    assert_eq!(
        fs::read_to_string(d.path().join("src/main/resources/application.properties")).unwrap(),
        format!("a=b\napp.job.prices.healthcheck-uuid={UUID}\n")
    );
    let res: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(res["modifie"], true);
    assert_eq!(res["modifies"].as_array().unwrap().len(), 2);
    assert!(!res.to_string().contains(UUID));
    // seconde exécution : idempotente
    let mut out = vec![];
    write_crons(&s(&base), &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("⏭️ inchangé"));
    let res: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(res["modifie"], false);
}
