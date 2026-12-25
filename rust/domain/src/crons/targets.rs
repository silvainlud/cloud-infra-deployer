//! Valeurs à écrire dans chaque fichier de destination, d'après les URL de ping rendues par la gateway.

use super::file::CronsFile;

/// Une valeur à écrire à un chemin d'un fichier de destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub path: String,
    pub value: String,
}

/// Un fichier de destination et ce qu'il doit recevoir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub file: String,
    pub format: String,
    pub writes: Vec<Write>,
}

/// Une destination sans écriture n'est pas renvoyée ; un cron sans URL (absent de la réponse) est ignoré.
pub fn targets(f: &CronsFile, urls: &std::collections::BTreeMap<String, String>) -> Vec<Target> {
    let mut out = vec![];
    for (id, d) in &f.destinations {
        let mut t = Target {
            id: id.clone(),
            file: d.file.clone(),
            format: d.format.clone(),
            writes: vec![],
        };
        for (key, cron) in &f.crons {
            let (Some(path), Some(url)) = (cron.paths.get(id), urls.get(key)) else {
                continue;
            };
            if url.is_empty() {
                continue;
            }
            t.writes.push(Write {
                path: path.clone(),
                value: value_for(&d.value, url),
            });
        }
        if !t.writes.is_empty() {
            out.push(t);
        }
    }
    out
}

/// « uuid » = dernier segment de l'URL de ping (l'application ajoute elle-même le domaine), sinon l'URL entière.
pub fn value_for(value: &str, url: &str) -> String {
    if value != "uuid" {
        return url.to_string();
    }
    let u = url.trim_end_matches('/');
    u.rsplit('/').next().unwrap_or(u).to_string()
}
