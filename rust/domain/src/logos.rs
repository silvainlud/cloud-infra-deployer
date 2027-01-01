//! Logos des clients Keycloak publiés dans un bucket S3 en accès web (règles pures : clé d'objet, état, détection de changement).
//!
//! Contrat avec les thèmes Keycloak : l'objet s'appelle `<realm>/<clientId>.png` (realm technique et `clientId` bruts, casse comprise ;
//! un `/` du `clientId` reste un `/`), en PNG carré de 256 px au plus. Pas d'image : pas d'objet.

use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

/// Côté maximal du PNG publié.
pub const COTE_MAX: u32 = 256;
/// Durée par défaut entre deux passages.
pub const INTERVALLE_DEFAUT: Duration = Duration::hours(1);

/// Clé de l'objet d'un client. `Err` : une clé qui ne peut pas être demandée telle quelle (segment vide, `.` ou `..`).
pub fn cle_objet(realm: &str, client_id: &str) -> Result<String, String> {
    let cle = format!("{realm}/{client_id}.png");
    if realm.is_empty()
        || client_id.is_empty()
        || cle
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(format!(
            "clé d'objet non publiable pour {realm}/{client_id} (segment vide, « . » ou « .. »)"
        ));
    }
    Ok(cle)
}

/// État d'un client dans la liste des logos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EtatLogo {
    /// Objet publié, identique à la source courante.
    AJour,
    /// Aucune image pour ce client : pas d'objet.
    SansImage,
    /// Dernier essai en échec : l'objet déjà publié (s'il y en a un) est conservé.
    Erreur,
}

impl EtatLogo {
    pub fn code(self) -> &'static str {
        match self {
            EtatLogo::AJour => "a_jour",
            EtatLogo::SansImage => "sans_image",
            EtatLogo::Erreur => "erreur",
        }
    }
    pub fn depuis_code(c: &str) -> Option<Self> {
        match c {
            "a_jour" => Some(EtatLogo::AJour),
            "sans_image" => Some(EtatLogo::SansImage),
            "erreur" => Some(EtatLogo::Erreur),
            _ => None,
        }
    }
}

/// Ce que le deployer a mémorisé d'un client (table `logos_publies`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntreeLogo {
    pub realm: String,
    pub client_id: String,
    pub cle: String,
    /// SHA-256 (hex) des octets de l'image source de la dernière publication réussie.
    pub empreinte: Option<String>,
    pub largeur: Option<u32>,
    pub hauteur: Option<u32>,
    /// Source retenue (URL déclarée, `stack:…`, `selfhst:…`, `keycloak:manuel`…).
    pub source: Option<String>,
    /// Date du dernier envoi réussi ; présente tant qu'un objet envoyé par le deployer existe : seule preuve qui autorise sa suppression.
    pub envoye_le: Option<DateTime<Utc>>,
    pub erreur: Option<String>,
    pub etat: EtatLogo,
    /// Client classé système (lecture seule absolue) : le deployer ne supprime JAMAIS son objet, même si le client ou son logo disparaît.
    pub systeme: bool,
}

/// `true` : l'image doit être (re)convertie et envoyée. Rien n'est envoyé si l'image source, la source retenue et l'état sont inchangés ;
/// un envoi en échec est retenté à chaque passage.
pub fn a_envoyer(
    precedent: Option<&EntreeLogo>,
    empreinte: &str,
    source: &str,
    force: bool,
) -> bool {
    force
        || precedent.is_none_or(|p| {
            p.etat != EtatLogo::AJour
                || p.empreinte.as_deref() != Some(empreinte)
                || p.source.as_deref() != Some(source)
        })
}

/// Intervalle entre deux passages : `None` (variable absente) vaut 1 h ; `0` coupe la tâche (`Ok(None)`) ; sinon `30m`, `1h`, `2d`
/// ou un nombre de secondes.
pub fn intervalle(brut: Option<&str>) -> Result<Option<Duration>, String> {
    let Some(b) = brut.map(str::trim).filter(|b| !b.is_empty()) else {
        return Ok(Some(INTERVALLE_DEFAUT));
    };
    let (nombre, unite) = match b.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((i, _)) => b.split_at(i),
        None => (b, "s"),
    };
    let n: i64 = nombre
        .parse()
        .map_err(|_| format!("DEPLOYER_LOGOS_INTERVAL invalide : {b:?} (exemples : 30m, 1h, 0)"))?;
    let secondes = match unite {
        "s" => n,
        "m" => n.saturating_mul(60),
        "h" => n.saturating_mul(3600),
        "d" => n.saturating_mul(86_400),
        _ => {
            return Err(format!(
                "DEPLOYER_LOGOS_INTERVAL invalide : unité {unite:?} inconnue (s, m, h, d)"
            ))
        }
    };
    if secondes == 0 {
        return Ok(None);
    }
    if secondes < 60 {
        return Err(
            "DEPLOYER_LOGOS_INTERVAL invalide : au moins une minute (ou 0 pour couper)".into(),
        );
    }
    Ok(Some(Duration::seconds(secondes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entree(etat: EtatLogo) -> EntreeLogo {
        EntreeLogo {
            realm: "r".into(),
            client_id: "c".into(),
            cle: "r/c.png".into(),
            empreinte: Some("aa".into()),
            largeur: Some(1),
            hauteur: Some(1),
            source: Some("s".into()),
            envoye_le: Some(Utc::now()),
            erreur: None,
            etat,
            systeme: false,
        }
    }

    #[test]
    fn cle_brute_casse_et_slash_conserves() {
        assert_eq!(
            cle_objet("Silvain.Eu", "deployer").unwrap(),
            "Silvain.Eu/deployer.png"
        );
        assert_eq!(cle_objet("r", "Mon App/x y").unwrap(), "r/Mon App/x y.png");
    }

    #[test]
    fn cle_refusee_si_segment_dangereux() {
        for (r, c) in [
            ("r", "a//b"),
            ("", "c"),
            ("r", ""),
            ("r", "a/../b"),
            ("..", "c"),
        ] {
            assert!(cle_objet(r, c).is_err(), "{r}/{c}");
        }
    }

    #[test]
    fn detection_de_changement() {
        let a = entree(EtatLogo::AJour);
        assert!(!a_envoyer(Some(&a), "aa", "s", false));
        assert!(a_envoyer(Some(&a), "bb", "s", false), "image changée");
        assert!(a_envoyer(Some(&a), "aa", "autre", false), "source changée");
        assert!(a_envoyer(Some(&a), "aa", "s", true), "forcé");
        assert!(a_envoyer(None, "aa", "s", false), "jamais envoyé");
        assert!(
            a_envoyer(Some(&entree(EtatLogo::Erreur)), "aa", "s", false),
            "échec retenté"
        );
        assert!(a_envoyer(
            Some(&entree(EtatLogo::SansImage)),
            "aa",
            "s",
            false
        ));
    }

    #[test]
    fn intervalle_lu() {
        assert_eq!(intervalle(None).unwrap(), Some(Duration::hours(1)));
        assert_eq!(intervalle(Some("")).unwrap(), Some(Duration::hours(1)));
        assert_eq!(intervalle(Some("0")).unwrap(), None);
        assert_eq!(
            intervalle(Some("30m")).unwrap(),
            Some(Duration::minutes(30))
        );
        assert_eq!(intervalle(Some("2d")).unwrap(), Some(Duration::days(2)));
        assert!(intervalle(Some("abc")).is_err());
        assert!(intervalle(Some("5x")).is_err());
        assert!(intervalle(Some("10")).is_err(), "moins d'une minute");
    }
}
