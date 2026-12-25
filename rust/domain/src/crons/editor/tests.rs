use super::*;
use crate::crons::paths::{FORMAT_DOTENV, FORMAT_PROPERTIES, FORMAT_YAML};
use crate::crons::targets::Write;

const U1: &str = "05712bf6-23b8-4713-ac4d-ff3aec11f734";
const U2: &str = "6a720d1f-8921-4207-a2d3-dc9416b71552";

fn w(path: &str, value: &str) -> Write {
    Write {
        path: path.into(),
        value: value.into(),
    }
}

fn golden(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/../../legacy-go/internal/editeur/testdata/{name}.golden",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

const PROPS: &str = "# -- batch
app.job.sync-cards.cron=${SYNC_CARDS_CRON:-}
app.job.sync-cards.healthcheck-uuid=${SYNC_CARDS_HEALTHCHECK_UUID:}

app.job.prices.cron=${SYNC_PRICES_CRON:0 0 6 * * *}
app.job.prices.healthcheck-uuid=aaaaaaaa-0000-4000-8000-000000000000
app.job.news.healthcheck-uuid = ${NEWS_UUID:}   
# app.job.mort.healthcheck-uuid=commenté
spring.http.serviceclient.healthchecks.base-url=${HEALTHCHECKS_BASE_URL:https://ping.example/ping}
";

const ENV: &str = "# configuration
APP_NAME=batch
export HC_PRICES=ancien   # à remplacer
HC_NEWS=\"entre guillemets\"
HC_VIDE=
# HC_COMMENTE=non
";

const YAML: &str = "# configuration de l'application
app:
  nom: batch   # nom court
  jobs:
    prices:
      cron: \"0 6 * * *\"
      healthcheck-uuid: aaaaaaaa-0000-4000-8000-000000000000   # à reprendre
    news:
      healthcheck-uuid: \"bbbbbbbb-0000-4000-8000-000000000000\"
    liste:
      - un
      - deux

# base de données
db:
  url: jdbc:postgresql://db/app
";

/// (nom du golden Go, format, entrée, écritures, modifié attendu)
fn golden_cases() -> Vec<(&'static str, &'static str, String, Vec<Write>, bool)> {
    let p = FORMAT_PROPERTIES;
    let d = FORMAT_DOTENV;
    let y = FORMAT_YAML;
    vec![
        (
            "properties-remplace-et-ajoute",
            p,
            PROPS.into(),
            vec![
                w("app.job.prices.healthcheck-uuid", U1),
                w("app.job.sync-cards.healthcheck-uuid", U2),
                w("app.job.news.healthcheck-uuid", U1),
                w("app.job.nouveau.healthcheck-uuid", U2),
            ],
            true,
        ),
        (
            "properties-commentaire-pas-une-cle",
            p,
            PROPS.into(),
            vec![w("app.job.mort.healthcheck-uuid", U1)],
            true,
        ),
        (
            "properties-crlf-sans-fin-de-ligne",
            p,
            "a=1\r\nb=2".into(),
            vec![w("b", U1), w("c", U2)],
            true,
        ),
        (
            "properties-continuation",
            p,
            "a=1\nb=un \\\n  deux \\\n  trois\nc=3\n".into(),
            vec![w("b", U1)],
            true,
        ),
        (
            "properties-derniere-occurrence",
            p,
            "k=1\nautre=2\nk=3\n".into(),
            vec![w("k", U1)],
            true,
        ),
        (
            "properties-fichier-vide",
            p,
            "".into(),
            vec![w("a.b", U1)],
            true,
        ),
        (
            "properties-identique",
            p,
            format!("k={U1}\nj=${{J:{U2}}}\n"),
            vec![w("k", U1), w("j", U2)],
            false,
        ),
        (
            "properties-antislash",
            p,
            "k=\n".into(),
            vec![w("k", r"a\b")],
            true,
        ),
        (
            "dotenv-remplace-et-ajoute",
            d,
            ENV.into(),
            vec![
                w("HC_PRICES", U1),
                w("HC_NEWS", U2),
                w("HC_VIDE", U1),
                w("HC_COMMENTE", U1),
                w("NOUVEAU", U2),
            ],
            true,
        ),
        (
            "dotenv-sans-fin-de-ligne",
            d,
            "A=1".into(),
            vec![w("B", &format!("https://ping.example/ping/{U1}"))],
            true,
        ),
        (
            "dotenv-valeur-a-proteger",
            d,
            "A=1\n".into(),
            vec![w("A", "a b#c")],
            true,
        ),
        (
            "dotenv-identique",
            d,
            format!("A={U1} # c\nB='{U2}'\n"),
            vec![w("A", U1), w("B", U2)],
            false,
        ),
        (
            "yaml-remplace-en-ligne",
            y,
            YAML.into(),
            vec![
                w("app.jobs.prices.healthcheck-uuid", U1),
                w("app.jobs.news.healthcheck-uuid", U2),
            ],
            true,
        ),
        (
            "yaml-valeur-nulle",
            y,
            "a:\n  b:\n  c: 1\n".into(),
            vec![w("a.b", U1)],
            true,
        ),
        (
            "yaml-intermediaire-nul",
            y,
            "a:\nz: 1\n".into(),
            vec![w("a.b.c", U1)],
            true,
        ),
        (
            "yaml-fichier-vide",
            y,
            "".into(),
            vec![w("a.b[0].c", U1)],
            true,
        ),
        (
            "yaml-seulement-des-commentaires",
            y,
            "# rien\n".into(),
            vec![w("a.b", U1)],
            true,
        ),
        (
            "yaml-valeur-numerique-devient-chaine",
            y,
            "a:\n  b: 123\n".into(),
            vec![w("a.b", U1)],
            true,
        ),
        (
            "yaml-indentation-4",
            y,
            "a:\n    b:\n        c: 1\n".into(),
            vec![w("a.d", U1)],
            true,
        ),
        (
            "yaml-flux",
            y,
            "a: {b: x, c: y}\n".into(),
            vec![w("a.b", U1)],
            true,
        ),
        (
            "yaml-guillemets-simples",
            y,
            "a: 'x' # c\n".into(),
            vec![w("a", U1)],
            true,
        ),
        (
            "yaml-identique",
            y,
            format!("a:\n  b: {U1}  # déjà\n  c: \"{U2}\"\n"),
            vec![w("a.b", U1), w("a.c", U2)],
            false,
        ),
        (
            "yaml-crlf",
            y,
            "a:\r\n  b: x\r\n".into(),
            vec![w("a.b", U1)],
            true,
        ),
    ]
}

#[test]
fn outputs_match_the_go_golden_files_and_are_idempotent() {
    for (name, format, input, writes, modified) in golden_cases() {
        let (out, m) =
            apply_writes(format, &input, &writes).unwrap_or_else(|e| panic!("{name} : {e}"));
        assert_eq!(m, modified, "{name} : modifié");
        if !m {
            assert_eq!(
                out, input,
                "{name} : sans changement le contenu reste identique"
            );
        }
        assert_eq!(out, golden(name), "{name} : sortie différente du golden");
        let (again, m2) = apply_writes(format, &out, &writes)
            .unwrap_or_else(|e| panic!("{name} (2e passe) : {e}"));
        assert!(!m2 && again == out, "{name} : non idempotent\n{again}");
    }
}

#[test]
fn creating_a_yaml_path_keeps_comments_order_and_existing_spacing() {
    let writes = [
        w("app.jobs.prices.hc.url", U1),
        w("app.jobs.liste[2]", U2),
        w("app.jobs.liste[0]", U1),
        w("monitoring.cron.ping", U2),
    ];
    let (out, m) = apply_writes(FORMAT_YAML, YAML, &writes).unwrap();
    assert!(m);
    // ce que la version Go produit à un détail près : elle normalise l'espacement avant les commentaires de fin de ligne et supprime les lignes vides (ici elles sont conservées)
    let go = golden("yaml-cree-le-chemin");
    let norm = |s: &str| {
        s.replace("   #", " #")
            .replace("  #", " #")
            .replace("\n\n", "\n")
    };
    assert_eq!(norm(&out), norm(&go), "\n{out}");
    for c in [
        "# configuration de l'application",
        "# nom court",
        "# à reprendre",
        "# base de données",
    ] {
        assert!(out.contains(c), "commentaire perdu : {c}\n{out}");
    }
    let (i, j, k) = (
        out.find("app:").unwrap(),
        out.find("db:").unwrap(),
        out.find("monitoring:").unwrap(),
    );
    assert!(i < j && j < k, "ordre des clés modifié :\n{out}");
    // le reste du fichier est conservé tel quel
    assert!(out.contains(
        "      healthcheck-uuid: aaaaaaaa-0000-4000-8000-000000000000   # à reprendre\n"
    ));
    let v: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
    assert_eq!(v["app"]["jobs"]["prices"]["hc"]["url"].as_str(), Some(U1));
    assert_eq!(v["app"]["jobs"]["liste"][2].as_str(), Some(U2));
    assert_eq!(v["monitoring"]["cron"]["ping"].as_str(), Some(U2));
}

#[test]
fn a_sequence_can_be_extended_inside_an_indentless_parent() {
    let (out, _) = apply_writes(
        FORMAT_YAML,
        "liste:\n- a\n- b\nnext: 1\n",
        &[w("liste[2]", U1)],
    )
    .unwrap();
    assert_eq!(out, format!("liste:\n- a\n- b\n- {U1}\nnext: 1\n"));
}

#[test]
fn refusals() {
    let cases: [(&str, &str, &str, &str); 14] = [
        ("yaml parent scalaire", FORMAT_YAML, "a: x\n", "a.b"),
        ("yaml valeur mapping", FORMAT_YAML, "a:\n  b: 1\n", "a"),
        ("yaml valeur séquence", FORMAT_YAML, "a: [1]\n", "a"),
        ("yaml indice trop grand", FORMAT_YAML, "a: [1]\n", "a[3]"),
        (
            "yaml indice sur mapping",
            FORMAT_YAML,
            "a: {b: 1}\n",
            "a[0]",
        ),
        ("yaml deux documents", FORMAT_YAML, "a: 1\n---\nb: 2\n", "a"),
        ("yaml illisible", FORMAT_YAML, "a: [\n", "a"),
        ("yaml alias", FORMAT_YAML, "x: &r {b: 1}\na: *r\n", "a.b"),
        ("yaml création en ligne", FORMAT_YAML, "a: {b: 1}\n", "a.c"),
        ("yaml racine séquence", FORMAT_YAML, "- a\n", "a"),
        ("chemin dotenv invalide", FORMAT_DOTENV, "A=1\n", "a.b"),
        ("format inconnu", "toml", "a=1\n", "a"),
        ("yaml bloc littéral", FORMAT_YAML, "a: |\n  texte\n", "a"),
        ("yaml chemin invalide", FORMAT_YAML, "a: 1\n", "a..b"),
    ];
    for (name, format, input, path) in cases {
        assert!(
            apply_writes(format, input, &[w(path, U1)]).is_err(),
            "{name} : refus attendu"
        );
    }
    for (name, format, value) in [
        ("valeur avec saut", FORMAT_DOTENV, "x\ny"),
        ("valeur vide", FORMAT_PROPERTIES, ""),
    ] {
        assert!(
            apply_writes(format, "A=1\n", &[w("A", value)]).is_err(),
            "{name} : refus attendu"
        );
    }
}

#[test]
fn yaml_values_that_look_like_other_types_are_quoted() {
    for v in ["123", "true", "null", "2026-12-25", "1e3", "0x1F", "a: b"] {
        let (out, _) = apply_writes(FORMAT_YAML, "a:\n  b: x\n", &[w("a.b", v)]).unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["a"]["b"].as_str(), Some(v), "{v} : {out}");
    }
}
