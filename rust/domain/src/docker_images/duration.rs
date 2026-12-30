//! Durées explicites des réglages d'images : entier décimal suivi de `m`, `h` ou `d`.

use chrono::Duration;

/// Analyse `30m`, `24h` ou `2d`. `allow_zero` autorise `0m`/`0h`/`0d` (désactivation de l'attente).
///
/// Toute valeur vide, négative, sans unité, mal formée ou non représentable est refusée avec un message explicite :
/// aucune valeur de repli n'est jamais déduite ici.
pub fn parse_duration(raw: &str, allow_zero: bool) -> Result<Duration, String> {
    if raw.is_empty() {
        return Err("durée vide (attendu : entier suivi de m, h ou d, ex. 30m, 24h, 2d)".into());
    }
    let (digits, unit) = raw.split_at(raw.len() - 1);
    let seconds_per_unit: i64 = match unit {
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        _ => {
            return Err(format!(
                "durée {raw:?} sans unité valide (attendu : entier suivi de m, h ou d, ex. 30m, 24h, 2d)"
            ))
        }
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "durée {raw:?} mal formée (attendu : entier décimal positif suivi de m, h ou d)"
        ));
    }
    let count: i64 = digits
        .parse()
        .map_err(|_| format!("durée {raw:?} non représentable"))?;
    if count == 0 && !allow_zero {
        return Err(format!(
            "durée {raw:?} nulle : une durée strictement positive est requise"
        ));
    }
    let seconds = count
        .checked_mul(seconds_per_unit)
        .ok_or_else(|| format!("durée {raw:?} non représentable"))?;
    Duration::try_seconds(seconds).ok_or_else(|| format!("durée {raw:?} non représentable"))
}

/// Fréquence commune des recherches et scans périodiques (`DEPLOYER_DOCKER_IMAGES_INTERVAL`), 24 h si absente.
pub const DEFAULT_REFRESH_INTERVAL_SECONDS: i64 = 24 * 3_600;
/// Âge minimal par défaut d'un tag publié : 2 jours.
pub const DEFAULT_MIN_AGE_SECONDS: i64 = 2 * 86_400;

/// Interprète la variable d'environnement : `None` (absente) vaut 24 h ; toute valeur présente doit être valide.
pub fn refresh_interval(raw: Option<&str>) -> Result<Duration, String> {
    match raw {
        None => Ok(Duration::seconds(DEFAULT_REFRESH_INTERVAL_SECONDS)),
        Some(value) => parse_duration(value, false)
            .map_err(|e| format!("DEPLOYER_DOCKER_IMAGES_INTERVAL invalide : {e}")),
    }
}

/// Affichage compact d'une durée (`2d`, `36h`, `30m`).
pub fn format_duration(duration: Duration) -> String {
    let seconds = duration.num_seconds();
    if seconds == 0 {
        "0d".into()
    } else if seconds % 86_400 == 0 {
        format!("{}d", seconds / 86_400)
    } else if seconds % 3_600 == 0 {
        format!("{}h", seconds / 3_600)
    } else {
        format!("{}m", seconds / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepte_les_trois_unites() {
        assert_eq!(parse_duration("30m", false).unwrap().num_minutes(), 30);
        assert_eq!(parse_duration("48h", false).unwrap().num_hours(), 48);
        assert_eq!(parse_duration("2d", false).unwrap().num_days(), 2);
        assert_eq!(parse_duration("0d", true).unwrap().num_seconds(), 0);
    }

    #[test]
    fn refuse_les_valeurs_invalides() {
        for bad in [
            "",
            "-1d",
            "0d",
            "10",
            "d",
            "1.5h",
            "1 d",
            "+1d",
            "2w",
            "1D",
            " 1d",
            "9999999999999999999d",
            "9223372036854775807d",
        ] {
            assert!(
                parse_duration(bad, false).is_err(),
                "{bad:?} aurait dû être refusée"
            );
        }
        assert!(parse_duration("0d", true).is_ok());
        assert!(parse_duration("-0d", true).is_err());
    }

    #[test]
    fn la_frequence_absente_vaut_24h_et_une_valeur_invalide_est_une_erreur() {
        assert_eq!(refresh_interval(None).unwrap().num_hours(), 24);
        assert_eq!(refresh_interval(Some("2d")).unwrap().num_days(), 2);
        for bad in ["", "0h", "-1h", "24", "abc"] {
            assert!(refresh_interval(Some(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn formate_de_facon_compacte() {
        assert_eq!(format_duration(Duration::days(2)), "2d");
        assert_eq!(format_duration(Duration::hours(36)), "36h");
        assert_eq!(format_duration(Duration::minutes(30)), "30m");
        assert_eq!(format_duration(Duration::zero()), "0d");
    }
}
