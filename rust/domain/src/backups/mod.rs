//! Sauvegardes : plan résolu (jobs `database` Databasus, jobs `files` Zerobyte), contrôles d'un plan reçu d'un appelant non
//! fiable, validation des crons. Aucun accès disque ni réseau.

pub mod compose;
pub mod depot;
pub mod env;
pub mod generate;
pub mod jobs;
pub mod lien;
pub mod plan;
pub mod resolve;

pub use plan::*;

macro_rules! lazy_re {
    ($name:ident, $pat:expr) => {
        pub(crate) fn $name() -> &'static regex::Regex {
            static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            R.get_or_init(|| regex::Regex::new($pat).unwrap())
        }
    };
}
pub(crate) use lazy_re;

/// Valide une expression cron à cinq champs (minute heure jour-du-mois mois jour-de-semaine) ; formes `*`, `N`, `A-B`, `*/S`,
/// `A-B/S` et listes.
pub fn validate_cron(expr: &str) -> Result<(), String> {
    let expr = expr.trim();
    let fields: Vec<&str> = expr.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(format!("cron {expr:?} : cinq champs attendus"));
    }
    const BOUNDS: [(i64, i64); 5] = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];
    for (i, field) in fields.iter().enumerate() {
        for part in field.split(',') {
            let (range, step) = match part.split_once('/') {
                Some((r, s)) => (r, Some(s)),
                None => (part, None),
            };
            if let Some(s) = step {
                if s.parse::<i64>().map_or(true, |n| n < 1) {
                    return Err(format!("cron {expr:?} : pas invalide dans {field:?}"));
                }
            }
            if range == "*" {
                continue;
            }
            let (lo, hi) = match range.split_once('-') {
                Some((l, h)) => (l, Some(h)),
                None => (range, None),
            };
            let bad = || format!("cron {expr:?} : valeur invalide dans {field:?}");
            let a: i64 = lo.parse().map_err(|_| bad())?;
            let b: i64 = match hi {
                Some(h) => h.parse().map_err(|_| bad())?,
                None => a,
            };
            if a < BOUNDS[i].0 || b > BOUNDS[i].1 || a > b {
                return Err(format!(
                    "cron {expr:?} : {field:?} hors des bornes ({}-{})",
                    BOUNDS[i].0, BOUNDS[i].1
                ));
            }
        }
    }
    Ok(())
}

/// Un hôte de passerelle envoyé à la gateway doit être une IP tailnet (100.64.0.0/10), jamais un nom.
pub fn is_tailnet_host(h: &str) -> bool {
    h.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| ip.octets()[0] == 100 && (ip.octets()[1] & 0xC0) == 64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_expressions() {
        for ok in ["0 2 * * *", "*/15 0-6 1,15 * 1-5", "30 2 * * 0"] {
            assert!(validate_cron(ok).is_ok(), "{ok}");
        }
        for ko in [
            "",
            "0 2 * *",
            "60 2 * * *",
            "0 24 * * *",
            "a b c d e",
            "*/0 * * * *",
            "5-1 * * * *",
        ] {
            assert!(validate_cron(ko).is_err(), "{ko:?} devrait être refusé");
        }
    }

    #[test]
    fn tailnet_hosts() {
        assert!(!is_tailnet_host("git-db") && !is_tailnet_host("10.0.0.1"));
        assert!(is_tailnet_host("100.64.0.42") && is_tailnet_host("100.127.255.254"));
        assert!(!is_tailnet_host("100.128.0.1"));
    }
}
