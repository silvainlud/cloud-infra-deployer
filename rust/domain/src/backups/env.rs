//! Noms des variables d'environnement secrètes et des interrupteurs de la gateway (jamais de valeur ici).

pub const DATABASUS_EMAIL: &str = "DATABASUS_EMAIL";
pub const DATABASUS_PASSWORD: &str = "DATABASUS_PASSWORD";
pub const ZEROBYTE_API_KEY: &str = "ZEROBYTE_API_KEY";
/// Interrupteur « première étape » : absent ou false, la synchronisation des jobs `files` ne crée que le dépôt restic et les checks.
pub const ZEROBYTE_CREATE_SCHEDULES: &str = "ZEROBYTE_CREER_PLANNINGS";
/// Interrupteur de migration : désactive, dénotifie et renomme les plannings Zerobyte non gérés (à l'application seulement).
pub const ZEROBYTE_REMOVE_OLD: &str = "ZEROBYTE_RETIRER_ANCIENS";
/// Adopte un dépôt restic déjà présent dans le bucket au lieu de l'initialiser.
pub const ZEROBYTE_ADOPT_REPOSITORY: &str = "ZEROBYTE_ADOPTER_DEPOT_EXISTANT";

/// Majuscules, `-` et `.` remplacés par `_`.
pub fn env_upper(s: &str) -> String {
    s.to_uppercase().replace(['-', '.'], "_")
}
pub fn healthchecks_api_key_var(namespace: &str) -> String {
    format!("HC_API_KEY_{}", env_upper(namespace))
}
pub fn s3_access_var(storage: &str) -> String {
    format!("S3_{}_ACCESS_KEY", env_upper(storage))
}
pub fn s3_secret_var(storage: &str) -> String {
    format!("S3_{}_SECRET_KEY", env_upper(storage))
}
pub fn admin_user_var(job: &str) -> String {
    format!("DBADMIN_{}_USER", env_upper(job))
}
pub fn admin_password_var(job: &str) -> String {
    format!("DBADMIN_{}_PASSWORD", env_upper(job))
}
/// Mot de passe du dépôt restic de Zerobyte pour un stockage (à conserver hors machine : sans lui, les snapshots sont illisibles).
pub fn restic_password_var(storage: &str) -> String {
    format!("RESTIC_{}_PASSWORD", env_upper(storage))
}

/// Lit un interrupteur : absent ou vide = false ; true/false (1/0 aussi, casse libre) ; toute autre valeur est une erreur.
pub fn switch(value: Option<&str>, name: &str) -> Result<bool, String> {
    let v = value.unwrap_or("");
    match v.trim().to_lowercase().as_str() {
        "" | "false" | "0" => Ok(false),
        "true" | "1" => Ok(true),
        _ => Err(format!(
            "{name} : valeur {v:?} invalide (attendu true ou false ; absente = false)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_go_conventions() {
        assert_eq!(
            healthchecks_api_key_var("silvain-eu.cloud"),
            "HC_API_KEY_SILVAIN_EU_CLOUD"
        );
        assert_eq!(s3_access_var("s3-x"), "S3_S3_X_ACCESS_KEY");
        assert_eq!(
            admin_password_var("kc-primary"),
            "DBADMIN_KC_PRIMARY_PASSWORD"
        );
        assert_eq!(restic_password_var("s3"), "RESTIC_S3_PASSWORD");
    }

    #[test]
    fn switches() {
        assert_eq!(switch(None, "X"), Ok(false));
        assert_eq!(switch(Some(" TRUE "), "X"), Ok(true));
        assert_eq!(switch(Some("0"), "X"), Ok(false));
        assert!(switch(Some("oui"), "X").unwrap_err().contains("invalide"));
    }
}
