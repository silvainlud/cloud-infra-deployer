//! Évaluation des contrôles typés `http` et `metrique` d'un cluster (spec §7) : **GET seulement**, délai court, redirections non suivies,
//! hôte borné (tailnet `100.64.0.0/10` ou liste déclarée côté Coolify), aucune interpolation de secret. Un échec de connexion donne
//! `Inconnu` (le deployer ne peut pas joindre la sonde), une réponse inattendue donne `Ko`.

use async_trait::async_trait;
use deployer_application::cluster::Controles;
use deployer_domain::cluster::{hote_sonde_admis, url_sonde_valide, Controle, EtatControle};
use std::time::Duration;

const MAX_CORPS: usize = 1024 * 1024;

pub struct HttpControles {
    http: reqwest::Client,
    hotes: Vec<String>,
}

impl HttpControles {
    pub fn new(hotes: Vec<String>) -> Self {
        Self::avec_delai(hotes, Duration::from_secs(5))
    }
    pub fn avec_delai(hotes: Vec<String>, delai: Duration) -> Self {
        let http = reqwest::Client::builder()
            .timeout(delai)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client HTTP");
        Self { http, hotes }
    }

    /// `Err(Inconnu)` : la sonde ne répond pas ; `Ok((statut, corps))` sinon (corps tronqué à 1 Mo).
    async fn obtenir(&self, url: &str) -> Result<(u16, String), EtatControle> {
        url_sonde_valide(url, &self.hotes).map_err(EtatControle::Ko)?;
        let r = self.http.get(url).send().await.map_err(|e| {
            EtatControle::Inconnu(if e.is_timeout() {
                "délai dépassé : la sonde ne répond pas depuis le deployer".to_string()
            } else {
                "connexion impossible depuis le deployer".to_string()
            })
        })?;
        let code = r.status().as_u16();
        let octets = r
            .bytes()
            .await
            .map_err(|_| EtatControle::Inconnu("réponse interrompue".into()))?;
        let n = octets.len().min(MAX_CORPS);
        Ok((code, String::from_utf8_lossy(&octets[..n]).into_owned()))
    }
}

/// Valeur d'un chemin pointé (`a.b.0.c`) d'un document JSON, rendue en texte.
fn chemin_json(v: &serde_json::Value, chemin: &str) -> Option<String> {
    let mut cur = v;
    for seg in chemin.split('.') {
        cur = match cur {
            serde_json::Value::Array(a) => a.get(seg.parse::<usize>().ok()?)?,
            serde_json::Value::Object(o) => o.get(seg)?,
            _ => return None,
        };
    }
    Some(match cur {
        serde_json::Value::String(s) => s.clone(),
        autre => autre.to_string(),
    })
}

/// Première valeur de la série `nom` d'une exposition Prometheus (`nom{…} 2` ou `nom 2`).
fn valeur_metrique(corps: &str, nom: &str) -> Option<f64> {
    corps.lines().find_map(|l| {
        let l = l.trim();
        if l.starts_with('#') {
            return None;
        }
        let reste = l.strip_prefix(nom)?;
        if !(reste.starts_with('{') || reste.starts_with(' ')) {
            return None;
        }
        reste.rsplit(' ').next()?.parse::<f64>().ok()
    })
}

#[async_trait]
impl Controles for HttpControles {
    async fn evaluer(&self, c: &Controle, taille_groupe: usize) -> EtatControle {
        match c {
            Controle::Http { url, statut, json } => match self.obtenir(url).await {
                Err(e) => e,
                Ok((code, _)) if code != *statut => {
                    EtatControle::Ko(format!("HTTP {code} au lieu de {statut}"))
                }
                Ok((_, corps)) => match json {
                    None => EtatControle::Ok,
                    Some(j) => {
                        match serde_json::from_str::<serde_json::Value>(&corps)
                            .ok()
                            .and_then(|v| chemin_json(&v, &j.chemin))
                        {
                            Some(x) if x == j.valeur => EtatControle::Ok,
                            Some(x) => EtatControle::Ko(format!(
                                "{} = {x} (attendu {})",
                                j.chemin, j.valeur
                            )),
                            None => EtatControle::Ko(format!("{} absent de la réponse", j.chemin)),
                        }
                    }
                },
            },
            Controle::Metrique { url, nom, valeur } => match self.obtenir(url).await {
                Err(e) => e,
                Ok((code, _)) if code != 200 => {
                    EtatControle::Ko(format!("HTTP {code} au lieu de 200"))
                }
                Ok((_, corps)) => {
                    // `taille_groupe` : « au moins N » (un nœud temporaire en plus ne bloque pas) ;
                    // un nombre littéral reste une égalité stricte.
                    let au_moins = valeur == "taille_groupe";
                    let attendu: f64 = if au_moins {
                        taille_groupe as f64
                    } else {
                        valeur.parse().unwrap_or(f64::NAN)
                    };
                    match valeur_metrique(&corps, nom) {
                        Some(v) if au_moins && v >= attendu => EtatControle::Ok,
                        Some(v) if !au_moins && (v - attendu).abs() < f64::EPSILON => {
                            EtatControle::Ok
                        }
                        Some(v) if au_moins => {
                            EtatControle::Ko(format!("{nom} = {v} (au moins {attendu} attendu)"))
                        }
                        Some(v) => EtatControle::Ko(format!("{nom} = {v} (attendu {attendu})")),
                        None => EtatControle::Ko(format!("métrique {nom} absente")),
                    }
                }
            },
            // Évalué par le service à partir de l'état Coolify, jamais ici.
            Controle::CoolifySante { .. } => {
                EtatControle::Inconnu("contrôle Coolify non évaluable par une sonde".into())
            }
        }
    }

    async fn version_en_marche(&self, hote: &str, source: &str) -> Option<String> {
        if !hote_sonde_admis(hote, &self.hotes) {
            return None;
        }
        let (code, corps) = self
            .obtenir(&format!("http://{hote}:8080{source}"))
            .await
            .ok()?;
        if code != 200 {
            return None;
        }
        let v: serde_json::Value = serde_json::from_str(&corps).ok()?;
        chemin_json(&v, "systemInfo.version").or_else(|| chemin_json(&v, "version"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metriques_et_chemins() {
        let t = "# HELP x\nvendor_cluster_size{cluster=\"a\"} 2\nautre 7\n";
        assert_eq!(valeur_metrique(t, "vendor_cluster_size"), Some(2.0));
        assert_eq!(valeur_metrique(t, "vendor"), None);
        let v: serde_json::Value = serde_json::json!({"a": {"b": [1, {"c": "x"}]}});
        assert_eq!(chemin_json(&v, "a.b.1.c").as_deref(), Some("x"));
        assert_eq!(chemin_json(&v, "a.z"), None);
    }
}
