//! Fichiers générés par `valider-sauvegardes --generer` (verrou des ports, `serve.json` des passerelles) et contrôle inverse de
//! `BACKUPS.md`. Le domaine calcule les contenus ; l'écriture sur disque est faite par l'appelant.

use super::depot::Depot;
use super::jobs::{parse_file_source, parse_source, JobsFile};
use super::plan::GatewayPlan;
use super::resolve::{Analysis, Level, Lock};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const LOCK_FILE: &str = "jobs.lock.yaml";

pub fn parse_lock(text: &str) -> Result<Lock, String> {
    let mut l: Lock = serde_yaml::from_str(text).map_err(|e| format!("{LOCK_FILE} : {e}"))?;
    if l.version == 0 {
        l.version = 1;
    }
    Ok(l)
}

/// Verrou sérialisé (clés triées).
pub fn render_lock(l: &Lock) -> String {
    let mut s = String::from("# Généré par cloud-infra-deployer (valider-sauvegardes --generer) : ports de passerelle attribués. Ne pas éditer.\nversion: 1\npasserelles:\n");
    if l.gateways.is_empty() {
        return s.replace("passerelles:\n", "passerelles: {}\n");
    }
    for (g, jobs) in &l.gateways {
        s.push_str(&format!("    {g}:\n"));
        for (j, p) in jobs {
            s.push_str(&format!("        {j}: {p}\n"));
        }
    }
    s
}

fn forward_line(v: &Value) -> String {
    if let Some(m) = v.as_object() {
        if m.len() == 1 {
            if let Some(f) = m.get("TCPForward").and_then(|f| f.as_str()) {
                return format!(
                    "{{ \"TCPForward\": {} }}",
                    serde_json::to_string(f).unwrap()
                );
            }
        }
    }
    serde_json::to_string(v).unwrap()
}

/// Fusionne les redirections gérées dans le `serve.json` existant (les autres clés et redirections sont conservées).
pub fn render_serve(existing: &str, p: &GatewayPlan) -> Result<String, String> {
    let mut doc: Map<String, Value> = if existing.trim().is_empty() {
        Map::new()
    } else {
        serde_json::from_str(existing)
            .map_err(|e| format!("serve.json existant illisible : {e}"))?
    };
    let mut tcp: BTreeMap<u32, Value> = doc
        .get("TCP")
        .and_then(|t| t.as_object())
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.parse().unwrap_or(0), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    for r in &p.redirections {
        let mut e = Map::new();
        e.insert("TCPForward".into(), Value::String(r.target.clone()));
        tcp.insert(r.port as u32, Value::Object(e));
    }
    doc.remove("TCP");
    let mut out = String::from("{\n  \"TCP\": {\n");
    let n = tcp.len();
    for (i, (port, v)) in tcp.iter().enumerate() {
        out.push_str(&format!(
            "    \"{port}\": {}{}\n",
            forward_line(v),
            if i + 1 == n { "" } else { "," }
        ));
    }
    out.push_str("  }");
    let others: BTreeMap<&String, &Value> = doc.iter().collect();
    for (k, v) in others {
        let body = serde_json::to_string_pretty(v)
            .unwrap()
            .replace('\n', "\n  ");
        out.push_str(&format!(
            ",\n  {}: {body}",
            serde_json::to_string(k).unwrap()
        ));
    }
    out.push_str("\n}\n");
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generated {
    /// Relatif au dépôt, ou `lock_path` pour le verrou.
    pub path: String,
    pub content: String,
    pub changed: bool,
}

/// Contenus à écrire : le verrou (s'il y a des ports) et chaque `serve.json` ayant des redirections. `current` lit un fichier existant.
pub fn generate(
    a: &Analysis,
    d: &dyn Depot,
    lock_path: &str,
    current_lock: &str,
) -> Result<Vec<Generated>, String> {
    let mut out = vec![];
    if !a.lock.gateways.is_empty() {
        let c = render_lock(&a.lock);
        out.push(Generated {
            path: lock_path.into(),
            changed: c != current_lock,
            content: c,
        });
    }
    for p in &a.plan.gateways {
        if p.redirections.is_empty() {
            continue;
        }
        if p.serve_file.is_empty() {
            return Err(format!("passerelle {} : emplacement de serve.json introuvable (TS_SERVE_CONFIG et volume ./…)", p.key));
        }
        let old = d.read(&p.serve_file).unwrap_or_default();
        let c = render_serve(&old, p)?;
        out.push(Generated {
            path: p.serve_file.clone(),
            changed: c != old,
            content: c,
        });
    }
    Ok(out)
}

// ---- BACKUPS.md ----

struct DbLine {
    stack: String,
    kind: String,
    tool: String,
    slug: String,
}

struct ZbLine {
    server: String,
    stack: String,
    path: String,
    tool: String,
    slug: String,
}

fn cells(l: &str) -> Option<Vec<String>> {
    if !l.starts_with('|') {
        return None;
    }
    let c: Vec<String> = l
        .trim_matches(|c| c == '|' || c == ' ' || c == '\t')
        .split('|')
        .map(|x| x.trim().to_string())
        .collect();
    (c.len() >= 8).then_some(c)
}

fn db_lines(text: &str) -> Vec<DbLine> {
    text.lines()
        .filter_map(cells)
        .filter(|c| c[3].to_lowercase().starts_with("base de données"))
        .map(|c| DbLine {
            stack: c[0].clone(),
            kind: c[3].clone(),
            tool: c[4].clone(),
            slug: c[7].trim_matches(|c| c == '`' || c == ' ').into(),
        })
        .collect()
}

fn zb_lines(text: &str) -> Vec<ZbLine> {
    let mut server = String::new();
    let mut out = vec![];
    for l in text.lines() {
        if let Some(t) = l.strip_prefix("## ") {
            server = t.trim().split('.').next().unwrap_or("").to_string();
            continue;
        }
        let Some(c) = cells(l) else { continue };
        if !c[4].starts_with("ZB") {
            continue;
        }
        out.push(ZbLine {
            server: server.clone(),
            stack: c[0].clone(),
            path: c[1].trim_matches(|c| c == '`' || c == ' ').into(),
            tool: c[4].clone(),
            slug: c[7].trim_matches(|c| c == '`' || c == ' ').into(),
        });
    }
    out
}

fn add(a: &mut Analysis, level: Level, job: &str, message: String) {
    a.diagnostics.push(super::resolve::Diagnostic {
        level,
        job: job.into(),
        message,
    });
}

/// Contrôle inverse (avertissements seulement) de `BACKUPS.md` à la racine du dépôt.
pub fn check_backups_md(a: &mut Analysis, f: &JobsFile, d: &dyn Depot) {
    let Some(text) = d.read("BACKUPS.md") else {
        add(
            a,
            Level::Info,
            "",
            "BACKUPS.md introuvable : contrôle inverse ignoré".into(),
        );
        return;
    };
    check_files(a, f, &text);
    let lines = db_lines(&text);
    let mut slugs: BTreeMap<String, String> = BTreeMap::new();
    for (k, j) in &f.jobs.database {
        slugs.insert(j.check.slug.clone(), k.clone());
    }
    // Une réplique n'est un problème que si elle est la SEULE sauvegarde de la base.
    let primary: BTreeSet<&str> = lines
        .iter()
        .filter(|l| !l.kind.to_lowercase().contains("réplique") && l.tool.starts_with("DB"))
        .map(|l| l.stack.as_str())
        .collect();
    let mut seen = BTreeSet::new();
    for l in &lines {
        seen.insert(l.slug.clone());
        let replica = l.kind.to_lowercase().contains("réplique");
        if replica && l.tool.starts_with("DB") && !primary.contains(l.stack.as_str()) {
            add(a, Level::Warning, "", format!("BACKUPS.md : {} est une réplique déclarée comme seule sauvegarde (« {} », aucun dump d'un primaire dans BACKUPS.md pour cette stack) : une réplique copie les suppressions", l.stack, l.tool));
        }
        if !slugs.contains_key(&l.slug) && !replica {
            add(
                a,
                Level::Warning,
                "",
                format!(
                    "BACKUPS.md : la base {} (check {:?}) n'a pas de job dans jobs.yaml",
                    l.stack, l.slug
                ),
            );
        }
    }
    for (slug, job) in &slugs {
        if !seen.contains(slug) {
            add(
                a,
                Level::Warning,
                job,
                format!("le check {slug:?} n'apparaît pas dans BACKUPS.md (à mettre à jour)"),
            );
        }
    }
}

fn check_files(a: &mut Analysis, f: &JobsFile, text: &str) {
    if f.jobs.files.is_empty() {
        return;
    }
    let lines = zb_lines(text);
    let mut stacks = BTreeSet::new();
    let mut slugs = BTreeMap::new();
    for (k, j) in &f.jobs.files {
        slugs.insert(j.check.slug.clone(), k.clone());
        for s in &j.sources {
            if let Ok(s) = parse_file_source(s) {
                stacks.insert(format!("{}/{}", s.source.server, s.source.stack));
            }
        }
    }
    let mut seen = BTreeSet::new();
    for l in &lines {
        seen.insert(l.slug.clone());
        let key = format!("{}/{}", l.server, l.stack);
        let covered = stacks.iter().any(|s| {
            *s == key || s.starts_with(&format!("{key}/")) || key.starts_with(&format!("{s}/"))
        });
        if covered {
            continue;
        }
        if l.tool.to_lowercase().contains("à créer") {
            add(a, Level::Info, "", format!("BACKUPS.md : {key} ({}) est marqué « {} » : aucun job `files` ne le sauvegarde encore", l.path, l.tool));
        } else {
            add(a, Level::Warning, "", format!("BACKUPS.md : {key} ({}) est marqué ZB mais aucun job `files` de jobs.yaml n'a de source dans cette stack", l.path));
        }
    }
    for (slug, job) in &slugs {
        if !seen.contains(slug) {
            add(a, Level::Warning, job, format!("le check {slug:?} du job `files` n'apparaît pas dans BACKUPS.md (colonne Check d'une ligne ZB, à mettre à jour)"));
        }
    }
    let _ = parse_source;
}
