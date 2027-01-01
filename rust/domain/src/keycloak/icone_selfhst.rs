//! Noms d'icônes selfh.st à essayer pour la stack d'un client Keycloak (logo par défaut, après `icon.*`).
//!
//! **Source unique de la règle** : les données (alias, motifs, noms génériques) sont ici et l'interface les lit dans `GET /api/icones`
//! (`regle`) ; `web/src/diagram/logos.ts` (`iconNamesFor`) et `web/src/components/AppLogo.tsx` (`iconName`, `cdnIcons`) n'ont gardé que
//! l'algorithme, à tenir aligné avec `noms_candidats` (test de parité ci-dessous).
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

/// La règle (données) servie à l'interface par `GET /api/icones` (`regle`) : **source unique** des alias, motifs et noms génériques ;
/// `web/src/diagram/logos.ts` ne garde que l'algorithme et lit ces données.
pub fn regle() -> serde_json::Value {
    serde_json::json!({
        "cdn": ICONS_CDN,
        "alias": ALIAS.iter().map(|(a, v)| [a, v]).collect::<Vec<_>>(),
        "motifs": MOTIFS.iter().map(|(p, m, v)| serde_json::json!({"prefixe": p, "motif": m, "icone": v})).collect::<Vec<_>>(),
        "generiques": GENERIQUES,
    })
}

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

/// Noms d'icône candidats (`dozzle`, `paperless-ngx`…) pour une stack `serveur/stack[/sous-stack]`.
pub fn noms_candidats(stack: &str) -> Vec<String> {
    let parties: Vec<&str> = stack.split('/').filter(|p| !p.is_empty()).collect();
    let Some((dernier, parents)) = parties.split_last() else {
        return vec![];
    };
    let mut vus = std::collections::BTreeSet::new();
    std::iter::once(*dernier)
        .chain(parents.iter().rev().copied())
        .flat_map(noms_pour)
        .map(|n| nom_icone(&n))
        .filter(|n| !n.is_empty() && !GENERIQUES.contains(&n.as_str()) && vus.insert(n.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parite_avec_l_interface() {
        // mêmes résultats que cdnIcons(names.flatMap(iconNamesFor)) de StackIcon.tsx pour `stack.split("/")`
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
    }
}
