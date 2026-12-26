//! Journal d'audit Keycloak : **append-only**, chaîné par hachage (détection d'altération). Aucun secret : le diff est rédigé (noms de
//! champs et valeurs de configuration non sensibles seulement).

use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Entrée à ajouter (le chaînage est calculé à l'ajout).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NouvelleEntree {
    pub at: DateTime<Utc>,
    pub acteur: String,
    pub role: String,
    /// `creer`, `mettre_a_jour`, `application` (début/fin d'un plan)…
    pub action: String,
    pub realm: String,
    pub client_id: String,
    pub diff_redige: String,
    /// `tentative`, `ok`, `echec : …`.
    pub resultat: String,
    pub plan: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntreeAudit {
    pub id: i64,
    #[serde(flatten)]
    pub entree: NouvelleEntree,
    pub hash_prec: String,
    pub hash: String,
}

/// Hachage d'une entrée : sha-256 de `hash_prec` et de tous les champs, séparés par un caractère interdit dans les valeurs.
pub fn hacher(hash_prec: &str, e: &NouvelleEntree) -> String {
    let morceaux = [
        hash_prec,
        &e.at.to_rfc3339(),
        &e.acteur,
        &e.role,
        &e.action,
        &e.realm,
        &e.client_id,
        &e.diff_redige,
        &e.resultat,
        &e.plan,
    ];
    let mut h = Sha256::new();
    for m in morceaux {
        h.update(m.as_bytes());
        h.update([0u8]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Vérifie le chaînage d'une liste d'entrées dans l'ordre d'ajout. `Err` : numéro de la première entrée altérée.
pub fn verifier_chaine(entrees: &[EntreeAudit]) -> Result<(), i64> {
    let mut prec = String::new();
    for e in entrees {
        if e.hash_prec != prec || e.hash != hacher(&prec, &e.entree) {
            return Err(e.id);
        }
        prec = e.hash.clone();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(n: &str) -> NouvelleEntree {
        NouvelleEntree {
            at: Utc::now(),
            acteur: "ludwig".into(),
            role: "operateur".into(),
            action: "creer".into(),
            realm: "R".into(),
            client_id: n.into(),
            diff_redige: "publicClient: false → true".into(),
            resultat: "ok".into(),
            plan: "abc".into(),
        }
    }

    #[test]
    fn la_chaine_detecte_toute_alteration() {
        let mut v: Vec<EntreeAudit> = vec![];
        let mut prec = String::new();
        for (i, n) in ["a", "b", "c"].iter().enumerate() {
            let entree = e(n);
            let hash = hacher(&prec, &entree);
            v.push(EntreeAudit {
                id: i as i64 + 1,
                entree,
                hash_prec: prec.clone(),
                hash: hash.clone(),
            });
            prec = hash;
        }
        assert_eq!(verifier_chaine(&v), Ok(()));
        let mut alteree = v.clone();
        alteree[1].entree.resultat = "echec".into();
        assert_eq!(verifier_chaine(&alteree), Err(2));
        let mut retiree = v.clone();
        retiree.remove(1);
        assert_eq!(verifier_chaine(&retiree), Err(3));
    }
}
