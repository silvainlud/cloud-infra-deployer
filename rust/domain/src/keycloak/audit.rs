//! Journal d'audit Keycloak : **append-only**, chaîné par hachage (détection d'altération). Aucun secret : le diff est rédigé (noms de
//! champs et valeurs de configuration non sensibles seulement).

use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};

/// Entrée à ajouter (le chaînage est calculé à l'ajout).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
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
    /// Domaine de l'entrée : `keycloak-client` (vide = ce domaine, pour les entrées d'origine) ou `cluster` (redémarrage de clusters :
    /// `realm` = cluster, `client_id` = membre ou ressource, `plan` = identifiant de la tâche).
    pub domaine: String,
    /// Adresse de l'appelant (en-tête de proxy de confiance) et tâche concernée ; absentes des anciennes lignes.
    pub ip: Option<String>,
    pub run_id: Option<String>,
}

/// Domaine des entrées d'origine.
pub const DOMAINE_CLIENT: &str = "keycloak-client";
/// Domaine du redémarrage de clusters.
pub const DOMAINE_CLUSTER: &str = "cluster";

impl NouvelleEntree {
    /// Domaine effectif (une entrée sans domaine appartient aux clients Keycloak).
    pub fn domaine_effectif(&self) -> &str {
        if self.domaine.is_empty() {
            DOMAINE_CLIENT
        } else {
            &self.domaine
        }
    }
    /// Les champs ajoutés par la migration 14 sont utilisés : ils entrent alors dans le hachage (les anciennes lignes gardent le leur).
    fn etendue(&self) -> bool {
        self.domaine_effectif() != DOMAINE_CLIENT || self.ip.is_some() || self.run_id.is_some()
    }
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
    if e.etendue() {
        for m in [
            e.domaine_effectif(),
            e.ip.as_deref().unwrap_or(""),
            e.run_id.as_deref().unwrap_or(""),
        ] {
            h.update(m.as_bytes());
            h.update([0u8]);
        }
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
            ..Default::default()
        }
    }

    #[test]
    fn les_champs_ajoutes_entrent_dans_le_hachage_sans_changer_les_anciennes_lignes() {
        let ancienne = e("a");
        let h0 = hacher("", &ancienne);
        let mut explicite = ancienne.clone();
        explicite.domaine = DOMAINE_CLIENT.into();
        assert_eq!(
            hacher("", &explicite),
            h0,
            "domaine par défaut = ligne d'origine"
        );
        let mut cluster = ancienne.clone();
        cluster.domaine = DOMAINE_CLUSTER.into();
        assert_ne!(hacher("", &cluster), h0);
        let mut avec_ip = ancienne.clone();
        avec_ip.ip = Some("100.64.0.9".into());
        assert_ne!(hacher("", &avec_ip), h0);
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
