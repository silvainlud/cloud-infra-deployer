//! Noms d'icônes selfh.st à essayer pour la stack d'un client Keycloak (logo par défaut, après `icon.*`).
//!
//! **Implémentation unique de la règle**, utilisée par la synchro Keycloak et par l'interface (qui l'interroge via
//! `GET /api/icones/noms` : plus aucune copie en TypeScript).
//! Ordre de l'interface : nom de la stack, puis ses dossiers parents du plus proche au plus lointain ; chaque nom donne d'abord
//! l'alias ou le motif connu, puis lui-même ; nom normalisé, noms génériques écartés, sans doublon.

/// Icônes selfh.st servies par jsDelivr : `<base>/<nom>.svg`.
pub const ICONS_CDN: &str = "https://cdn.jsdelivr.net/gh/selfhst/icons@main/svg";

const ALIAS: &[(&str, &str)] = &[
    ("postgres", "postgresql"),
    ("valkey", "redis"),
    ("paperless", "paperless-ngx"),
    ("webserver", "paperless-ngx"),
    ("pelican", "pelican-panel"),
    ("healthcheck-io", "healthchecks"),
    ("informaniak-discord-bot", "discord"),
    ("deploy-gateway", "github"),
];

/// (`prefixe`, motif, icône) : `true` = préfixe, `false` = fragment, dans l'ordre de `PATTERNS`.
const MOTIFS: &[(bool, &str, &str)] = &[
    (true, "tailscale", "tailscale"),
    (true, "immich", "immich"),
    (true, "garage", "garage"),
    (true, "zerobyte", "zerobyte"),
    (true, "headscale", "headscale"),
    (false, "dozzle", "dozzle"),
    (false, "healthcheck", "healthchecks"),
    (false, "discord", "discord"),
];

const GENERIQUES: &[&str] = &[
    "library",
    "web",
    "app",
    "api",
    "db",
    "database",
    "server",
    "worker",
    "backend",
    "frontend",
    "cache",
    "proxy",
    "init",
    "cron",
    "data",
    "config",
    "src",
    "docker",
    "compose",
    "main",
    "default",
    "test",
    "tests",
    "client",
    "agent",
    "job",
    "jobs",
    "scheduler",
    "queue",
    "broker",
    "storage",
    "backup",
    "backups",
    "volume",
    "volumes",
    "data2",
    "project",
    "app-server",
];

/// `iconName` de l'interface : minuscules, séparateurs `-`.
fn nom_icone(nom: &str) -> String {
    let mut out = String::new();
    for c in nom.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// `iconNamesFor` de l'interface.
fn noms_pour(nom: &str) -> Vec<String> {
    let n = nom.to_lowercase();
    let n = n.rsplit('/').next().unwrap_or("").to_string();
    let connu = ALIAS
        .iter()
        .find(|(a, _)| *a == n)
        .map(|(_, v)| *v)
        .or_else(|| {
            MOTIFS
                .iter()
                .find(|(prefixe, m, _)| {
                    if *prefixe {
                        n.starts_with(m)
                    } else {
                        n.contains(m)
                    }
                })
                .map(|(_, _, v)| *v)
        });
    match connu {
        Some(k) => vec![k.to_string(), n],
        None => vec![n],
    }
}

/// Noms d'icône candidats pour une liste de noms (stack, service, dossiers parents… : l'ordre de l'appelant est l'ordre d'essai).
pub fn noms_candidats_liste<S: AsRef<str>>(noms: &[S]) -> Vec<String> {
    let mut vus = std::collections::BTreeSet::new();
    noms.iter()
        .flat_map(|n| noms_pour(n.as_ref()))
        .map(|n| nom_icone(&n))
        .filter(|n| !n.is_empty() && !GENERIQUES.contains(&n.as_str()) && vus.insert(n.clone()))
        .collect()
}

/// Noms d'icône candidats (`dozzle`, `paperless-ngx`…) pour une stack `serveur/stack[/sous-stack]` : son nom, puis ses dossiers parents
/// du plus proche au plus lointain.
pub fn noms_candidats(stack: &str) -> Vec<String> {
    let parties: Vec<&str> = stack.split('/').filter(|p| !p.is_empty()).collect();
    let ordre: Vec<&str> = parties.iter().rev().copied().collect();
    noms_candidats_liste(&ordre)
}

/// Adresses CDN des icônes candidates d'une liste de noms, dans l'ordre d'essai (servies à l'interface par `GET /api/icones/noms`).
pub fn urls_candidates<S: AsRef<str>>(noms: &[S]) -> Vec<String> {
    noms_candidats_liste(noms)
        .into_iter()
        .map(|n| format!("{ICONS_CDN}/{n}.svg"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regle_des_noms_d_icone() {
        // cas repris de l'ancienne règle de l'interface (logos.ts / AppLogo.tsx)
        assert_eq!(noms_candidats("data2/dozzle"), ["dozzle"]);
        assert_eq!(
            noms_candidats("data2/paperless"),
            ["paperless-ngx", "paperless"]
        );
        assert_eq!(
            noms_candidats("project/tailscale-keycloak"),
            ["tailscale", "tailscale-keycloak"]
        );
        assert_eq!(
            noms_candidats("data2/Immich_Server"),
            ["immich", "immich-server"]
        );
        assert_eq!(
            noms_candidats("project/losc/api"),
            ["losc"],
            "api est générique, project aussi"
        );
        assert!(noms_candidats("data2/app").is_empty());
        assert_eq!(noms_candidats("data2/valkey"), ["redis", "valkey"]);
        assert_eq!(
            noms_candidats_liste(&["Immich_Server", "web", "dozzle-agent"]),
            ["immich", "immich-server", "dozzle", "dozzle-agent"]
        );
        assert_eq!(
            urls_candidates(&["dozzle"]),
            [format!("{ICONS_CDN}/dozzle.svg")]
        );
    }
}
