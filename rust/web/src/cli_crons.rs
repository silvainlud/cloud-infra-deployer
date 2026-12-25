//! Sous-commandes `valider-crons` et `ecrire-crons` : validation locale de `crons.yaml` (sans secret) et écriture des URL de ping
//! rendues par la gateway dans les fichiers de destination. Mêmes options et sorties que le deploy-gateway Go.

use crate::cli_backups::parse_args;
use deployer_adapters::crons_fs::{confine, write_file, FsDestinations};
use deployer_domain::crons::{targets, validate, CronsFile, Options};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

/// Lit `crons.yaml` (chemin relatif à la racine, confiné : pas de « .. », pas de lien sortant).
fn load(root: &Path, file: &str) -> Result<CronsFile, String> {
    let path = confine(root, file).map_err(|e| format!("{file} : {e}"))?;
    let text =
        std::fs::read_to_string(&path).map_err(|_| format!("{file} : lecture impossible"))?;
    CronsFile::parse(&text).map_err(|e| format!("{file} : {e}"))
}

/// `valider-crons <crons.yaml> [--racine dir] [--ressource alias] [--maximum n] [--plan plan.json]` : valide (schéma strict, fuseaux,
/// chemins, fichiers de destination existants) et écrit le plan résolu, sans secret.
pub fn validate_crons(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    const USAGE: &str = "usage: deployer-web valider-crons <crons.yaml> [--racine dir] [--ressource alias] [--maximum n] [--plan plan.json]";
    let a = parse_args(args, &[], &["racine", "ressource", "maximum", "plan"])?;
    if a.pos.len() != 1 {
        return Err(USAGE.into());
    }
    let root = if a.value("racine").is_empty() {
        ".".to_string()
    } else {
        a.value("racine")
    };
    let maximum: usize = match a.value("maximum").as_str() {
        "" => 0,
        v => v
            .parse()
            .map_err(|_| format!("option --maximum : entier attendu, pas {v:?}"))?,
    };
    let f = load(Path::new(&root), &a.pos[0])?;
    let dest = FsDestinations(root.clone().into());
    let r = validate(
        &f,
        &Options {
            destinations: Some(&dest),
            resource: a.value("ressource"),
            maximum,
        },
    );
    for d in &r.diagnostics {
        writeln!(out, "  {d}").map_err(|e| e.to_string())?;
    }
    if !r.ok() {
        return Err(format!("{} erreur(s) de validation", r.errors().len()));
    }
    let plan = r.plan.expect("plan présent sans erreur");
    if !a.value("plan").is_empty() {
        let mut j = serde_json::to_string_pretty(&plan).map_err(|e| e.to_string())?;
        j.push('\n');
        write_private(&a.value("plan"), &j)?;
    }
    writeln!(
        out,
        "OK: {} cron(s), {} destination(s), ressource {}, plan sha256={}",
        plan.crons.len(),
        f.destinations.len(),
        plan.resource,
        plan.sha256
    )
    .map_err(|e| e.to_string())
}

fn write_private(path: &str, content: &str) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{path} : {e}"))?;
    f.write_all(content.as_bytes())
        .map_err(|e| format!("{path} : {e}"))
}

/// Ce que l'action garde de la réponse de la gateway (`GET /v1/crons/syncs/{id}`) ; elle contient les URL de ping.
#[derive(Deserialize, Default)]
struct Reply {
    #[serde(rename = "etat", default)]
    state: String,
    #[serde(default)]
    dry_run: bool,
    #[serde(rename = "rapport", default)]
    report: ReplyReport,
}

#[derive(Deserialize, Default)]
struct ReplyReport {
    #[serde(default)]
    elements: Vec<ReplyElement>,
}

#[derive(Deserialize, Default)]
struct ReplyElement {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(rename = "cle", default)]
    key: String,
    #[serde(rename = "etat", default)]
    state: String,
    #[serde(rename = "url_ping", default)]
    ping_url: String,
}

/// Résultat écrit pour l'action. Aucune valeur écrite n'y figure.
#[derive(Serialize)]
struct Output {
    /// Au moins un fichier a changé dans le workspace.
    modifie: bool,
    /// Fichiers de destination alimentés (modifiés ou non).
    fichiers: Vec<String>,
    /// Fichiers réellement modifiés.
    modifies: Vec<String>,
}

/// `ecrire-crons <crons.yaml> --reponse reponse.json [--racine dir] [--sortie sortie.json]` : écrit les URL (ou UUID) de ping de la
/// réponse de la gateway dans les fichiers de destination. Les valeurs ne sont jamais affichées.
pub fn write_crons(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    const USAGE: &str = "usage: deployer-web ecrire-crons <crons.yaml> --reponse reponse.json [--racine dir] [--sortie sortie.json]";
    let a = parse_args(args, &[], &["racine", "reponse", "sortie"])?;
    if a.pos.len() != 1 || a.value("reponse").is_empty() {
        return Err(USAGE.into());
    }
    let root = if a.value("racine").is_empty() {
        ".".to_string()
    } else {
        a.value("racine")
    };
    let f = load(Path::new(&root), &a.pos[0])?;
    let dest = FsDestinations(root.clone().into());
    let v = validate(
        &f,
        &Options {
            destinations: Some(&dest),
            ..Default::default()
        },
    );
    if !v.ok() {
        return Err(format!(
            "crons.yaml invalide ({} erreur(s)) : relancez valider-crons",
            v.errors().len()
        ));
    }
    let raw =
        std::fs::read(a.value("reponse")).map_err(|e| format!("{} : {e}", a.value("reponse")))?;
    let reply: Reply =
        serde_json::from_slice(&raw).map_err(|_| "réponse de la gateway illisible".to_string())?;
    if reply.state != "reussi" || reply.dry_run {
        return Err(format!(
            "aucune écriture : la synchronisation n'est pas une application réussie (état {:?}, simulation : {})",
            reply.state, reply.dry_run
        ));
    }
    let mut urls: BTreeMap<String, String> = BTreeMap::new();
    for e in &reply.report.elements {
        if e.kind == "cron"
            && e.state != "echec"
            && !e.ping_url.is_empty()
            && f.crons.contains_key(&e.key)
        {
            urls.insert(e.key.clone(), e.ping_url.clone());
        }
    }
    for (key, c) in &f.crons {
        if !c.paths.is_empty() && !urls.contains_key(key) {
            return Err(format!(
                "la gateway n'a pas renvoyé d'URL de ping pour le cron {key:?}"
            ));
        }
    }
    let mut res = Output {
        modifie: false,
        fichiers: vec![],
        modifies: vec![],
    };
    for t in targets(&f, &urls) {
        let changed = write_file(Path::new(&root), &t.file, &t.format, &t.writes)
            .map_err(|e| format!("destination {} : {e}", t.id))?;
        res.fichiers.push(t.file.clone());
        let state = if changed {
            res.modifie = true;
            res.modifies.push(t.file.clone());
            "✅ écrit"
        } else {
            "⏭️ inchangé"
        };
        writeln!(
            out,
            "{state} : {} ({}, {} valeur(s))",
            t.file,
            t.format,
            t.writes.len()
        )
        .map_err(|e| e.to_string())?;
    }
    if res.fichiers.is_empty() {
        writeln!(out, "aucune destination à alimenter").map_err(|e| e.to_string())?;
    }
    if !a.value("sortie").is_empty() {
        let mut j = serde_json::to_string(&res).map_err(|e| e.to_string())?;
        j.push('\n');
        write_private(&a.value("sortie"), &j)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
