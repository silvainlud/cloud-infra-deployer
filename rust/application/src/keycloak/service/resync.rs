//! Resynchronisation d'un `keycloak.yaml` d'après l'instance Keycloak (Keycloak → fichier, sens inverse du plan). Lecture seule côté
//! Keycloak ; côté dépôt, le résultat n'existe qu'en brouillon puis pull request (jamais d'écriture directe).

use super::*;
use deployer_domain::keycloak::{
    appliquer_ecarts, comparer_fichier, entree_existante, remplacer_entree, violations_yamllint,
    EcartFichier,
};

/// Écarts entre l'entrée d'un client lié (fichier) et le client réel (Keycloak).
#[derive(Debug, Clone, serde::Serialize)]
pub struct ResyncApercu {
    pub realm: String,
    pub client_id: String,
    pub fichier: String,
    /// `true` : simple lien (`mode: observe`). `false` : client géré, le fichier est la source de vérité du plan.
    pub observe: bool,
    pub ecarts: Vec<EcartFichier>,
    pub avertissements: Vec<String>,
    /// Ce qui a été lu dans Keycloak (déduit / repris / non repris), comme pour « Lier ».
    pub rapport: Vec<LigneRapport>,
}

/// Changement du dépôt produit par une sélection d'écarts : un seul fichier, un seul bloc remplacé.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ResyncPrepare {
    pub realm: String,
    pub client_id: String,
    pub fichier: String,
    pub ecarts: Vec<EcartFichier>,
    /// Nouveau bloc du client.
    pub entree: String,
    /// Contenu complet du fichier après le changement (brouillon cumulé compris).
    pub contenu: String,
    /// Différence avec le fichier du dépôt.
    pub diff: String,
    pub avertissements: Vec<String>,
    #[serde(skip)]
    pub base: Option<String>,
}

struct Calcul {
    fichier: String,
    base: Option<String>,
    texte: String,
    observe: bool,
    index: usize,
    existant: serde_yaml::Mapping,
    reprise: serde_yaml::Mapping,
    ecarts: Vec<EcartFichier>,
    rapport: Vec<LigneRapport>,
    avertissements: Vec<String>,
    cfg: KeycloakConfig,
}

impl KeycloakService {
    /// Fichier qui déclare ce client (pour retrouver le brouillon éventuel avant de calculer).
    pub async fn fichier_du_lien(&self, realm: &str, client_id: &str) -> Result<String, LienError> {
        if self.mode == Mode::Off {
            return Err(LienError::ModeOff);
        }
        let (cfg, _, _, _) = self.contexte().await;
        liens_de(&cfg.stacks)
            .into_iter()
            .find(|l| l.realm == realm && l.client_id == client_id)
            .map(|l| l.fichier)
            .ok_or_else(|| LienError::NonLie(format!("{realm}/{client_id}")))
    }

    async fn calcul_resync(
        &self,
        realm: &str,
        client_id: &str,
        texte_courant: Option<&str>,
    ) -> Result<Calcul, LienError> {
        let fichier = self.fichier_du_lien(realm, client_id).await?;
        let (cfg, decls, prot, _) = self.contexte().await;
        if !realm_valide(realm)
            || !cfg
                .central
                .as_ref()
                .is_some_and(|c| c.realm(realm).is_some())
        {
            return Err(LienError::RealmNonCouvert(realm.into()));
        }
        let clients = self
            .reader
            .clients(realm)
            .await
            .map_err(|e| LienError::Keycloak(e.to_string()))?;
        let decls = decls.avec_observes(&clients);
        let Some(client) = clients.iter().find(|c| c.client_id == client_id) else {
            return Err(LienError::ClientIntrouvable(client_id.into()));
        };
        match classify(client, &decls, &prot) {
            Classe::Systeme { raison } => return Err(LienError::Systeme(raison.libelle().into())),
            Classe::AExaminer { raison } => return Err(LienError::AExaminer(raison)),
            _ => {}
        }
        let base = self
            .config
            .lire_fichier(&fichier)
            .await
            .map_err(|e| LienError::Interne(format!("{fichier} : {e}")))?;
        let texte = texte_courant
            .map(String::from)
            .or_else(|| base.clone())
            .ok_or_else(|| LienError::Interne(format!("{fichier} : fichier absent")))?;
        let (index, existant) =
            entree_existante(&texte, realm, client_id).map_err(LienError::FichierNonModifiable)?;
        let id = existant
            .get(serde_yaml::Value::String("id".into()))
            .and_then(|v| v.as_str())
            .unwrap_or(client_id)
            .to_string();
        let observe = existant
            .get(serde_yaml::Value::String("mode".into()))
            .and_then(|v| v.as_str())
            == Some("observe");
        let d = match self.reader.detail(realm, &client.uuid).await {
            Ok(Some(d)) => d,
            Ok(None) => {
                return Err(LienError::Keycloak(
                    "lecture détaillée du client indisponible : resynchronisation impossible"
                        .into(),
                ))
            }
            Err(e) => {
                return Err(LienError::Keycloak(format!(
                    "lecture détaillée impossible ({e}) : resynchronisation impossible"
                )))
            }
        };
        let r = reprendre(&id, realm, client_id, &d);
        if r.rapport
            .iter()
            .any(|l| l.section == "protocole" && l.origine == Origine::NonRepris)
        {
            return Err(LienError::FichierNonModifiable(
                "client non OpenID Connect : resynchronisation non prise en charge".into(),
            ));
        }
        let reprise = serde_yaml::from_str::<Vec<serde_yaml::Mapping>>(&r.entree)
            .ok()
            .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
            .ok_or_else(|| LienError::Interne("entrée reprise illisible".into()))?;
        // ce que la lecture n'a pas pu établir n'est ni comparé ni proposé
        let mut ignorer: BTreeSet<String> = BTreeSet::new();
        if d.non_lus.iter().any(|n| n.contains("rôle")) {
            ignorer.insert("roles.client|".into());
        }
        if d.non_lus.iter().any(|n| n.contains("mapper")) {
            ignorer.insert("mappers|".into());
        }
        for l in &r.rapport {
            if l.origine != Origine::NonRepris {
                continue;
            }
            if let Some(n) = l.section.strip_prefix("mapper ") {
                ignorer.insert(format!("mappers|{n}"));
            }
            if let Some(n) = l.section.strip_prefix("roles.") {
                if n != "client" {
                    ignorer.insert(format!("roles.client|{n}"));
                }
            }
        }
        let ecarts = comparer_fichier(&existant, &reprise, client_id, &ignorer);
        let mut avertissements = vec![];
        if !observe {
            avertissements.push("Client géré : le fichier est la source de vérité du plan. Appliquer ces écarts remplace la déclaration par l'état actuel de Keycloak ; le prochain plan ne les réécrira plus dans Keycloak.".into());
        }
        if !ignorer.is_empty() {
            avertissements.push("Une partie du client n'a pas pu être lue (rôles ou mappers) : elle n'est ni comparée ni proposée.".into());
        }
        Ok(Calcul {
            fichier,
            base,
            texte,
            observe,
            index,
            existant,
            reprise,
            ecarts,
            rapport: r.rapport,
            avertissements,
            cfg,
        })
    }

    /// Écarts du fichier avec Keycloak pour un client lié. Ne modifie rien. `brouillon` : contenu du brouillon en cours du même fichier ;
    /// les écarts sont alors calculés sur le fichier **incluant** ce brouillon (le contenu qui sera proposé en pull request), et ceux que le
    /// brouillon couvre déjà restent listés, marqués `au_brouillon` (non sélectionnables).
    pub async fn resync_ecarts(
        &self,
        realm: &str,
        client_id: &str,
        brouillon: Option<&str>,
    ) -> Result<ResyncApercu, LienError> {
        let mut c = self.calcul_resync(realm, client_id, brouillon).await?;
        if brouillon.is_some() {
            let repo = self.calcul_resync(realm, client_id, None).await?;
            let presents: BTreeSet<String> = c.ecarts.iter().map(|e| e.cle.clone()).collect();
            for mut e in repo.ecarts {
                if !presents.contains(&e.cle) {
                    e.au_brouillon = true;
                    c.ecarts.push(e);
                }
            }
            c.ecarts
                .sort_by(|a, b| (&a.section, &a.element).cmp(&(&b.section, &b.element)));
            c.avertissements.push("Un brouillon est en cours pour ce fichier : les écarts sont calculés sur le fichier incluant ce brouillon (le contenu qui sera proposé en pull request).".into());
        }
        Ok(ResyncApercu {
            realm: realm.into(),
            client_id: client_id.into(),
            fichier: c.fichier,
            observe: c.observe,
            ecarts: c.ecarts,
            avertissements: c.avertissements,
            rapport: c.rapport,
        })
    }

    /// Applique la sélection d'écarts à l'entrée du client et remplace **son bloc seul** dans le fichier. `texte_courant` : contenu du
    /// brouillon cumulé du fichier, quand il y en a un. Rien n'est écrit : le changement est rendu à l'appelant.
    pub async fn preparer_resync(
        &self,
        realm: &str,
        client_id: &str,
        cles: &[String],
        texte_courant: Option<&str>,
    ) -> Result<ResyncPrepare, LienError> {
        if cles.is_empty() {
            return Err(LienError::SelectionInvalide(
                "aucun écart sélectionné".into(),
            ));
        }
        let c = self.calcul_resync(realm, client_id, texte_courant).await?;
        // Base : le fichier incluant le brouillon en cours (sinon le dépôt). Un écart déjà couvert par le brouillon est ignoré avec un
        // avertissement ; seul un identifiant réellement inconnu fait échouer la sélection.
        let deja: BTreeSet<String> = match texte_courant {
            Some(_) => self
                .calcul_resync(realm, client_id, None)
                .await?
                .ecarts
                .into_iter()
                .map(|e| e.cle)
                .collect(),
            None => BTreeSet::new(),
        };
        let mut c = c;
        let mut choisis: Vec<EcartFichier> = vec![];
        let mut cles_ok: Vec<String> = vec![];
        let mut resolus: Vec<String> = vec![];
        for k in cles {
            match c.ecarts.iter().find(|e| &e.cle == k) {
                Some(e) => {
                    choisis.push(e.clone());
                    cles_ok.push(k.clone());
                }
                None if deja.contains(k) => resolus.push(k.clone()),
                None => {
                    return Err(LienError::SelectionInvalide(format!(
                        "écart inconnu : {k} (comparé au fichier {})",
                        if texte_courant.is_some() {
                            "incluant le brouillon en cours"
                        } else {
                            "du dépôt"
                        }
                    )))
                }
            }
        }
        if !resolus.is_empty() {
            c.avertissements.push(format!(
                "Déjà résolu par le brouillon, ignoré : {}.",
                resolus.join(", ")
            ));
        }
        if cles_ok.is_empty() {
            // rien à appliquer : le contenu reste celui du brouillon
            let diff = unified_diff(&c.fichier, c.base.as_deref().unwrap_or(""), &c.texte);
            return Ok(ResyncPrepare {
                realm: realm.into(),
                client_id: client_id.into(),
                fichier: c.fichier,
                ecarts: vec![],
                entree: String::new(),
                contenu: c.texte,
                diff,
                avertissements: c.avertissements,
                base: c.base,
            });
        }
        let cles = &cles_ok[..];
        let nouvelle = appliquer_ecarts(&c.existant, &c.reprise, cles, &c.ecarts)
            .map_err(LienError::SelectionInvalide)?;
        let (contenu, commentaires) = remplacer_entree(&c.texte, c.index, &c.existant, &nouvelle)
            .map_err(LienError::FichierNonModifiable)?;
        StackFile::from_yaml(&contenu)
            .map_err(|e| LienError::FichierNonModifiable(format!("{} : {e}", c.fichier)))?;
        let catalogue = self
            .repo
            .catalog()
            .await
            .map_err(|e| LienError::Interne(e.to_string()))?;
        // seules les erreurs que la resynchronisation INTRODUIT bloquent : un fichier déjà incomplet peut justement être complété
        let avant_erreurs: BTreeSet<String> = self
            .erreurs_contenu(&c.fichier, &c.texte, &c.cfg, &catalogue)
            .unwrap_or_default()
            .into_iter()
            .collect();
        let nouvelles_erreurs: Vec<String> = self
            .erreurs_contenu(&c.fichier, &contenu, &c.cfg, &catalogue)
            .map_err(|m| LienError::FichierNonModifiable(format!("{} : {m}", c.fichier)))?
            .into_iter()
            .filter(|m| !avant_erreurs.contains(m))
            .collect();
        if !nouvelles_erreurs.is_empty() {
            return Err(LienError::FichierNonModifiable(format!(
                "{} : {}",
                c.fichier,
                nouvelles_erreurs.join(" ; ")
            )));
        }
        let avant: BTreeSet<String> = violations_yamllint(&c.texte).into_iter().collect();
        let nouvelles: Vec<String> = violations_yamllint(&contenu)
            .into_iter()
            .filter(|v| !avant.contains(v))
            .collect();
        if !nouvelles.is_empty() {
            return Err(LienError::FichierNonModifiable(format!(
                "{} : le résultat ne respecte pas .yamllint ({})",
                c.fichier,
                nouvelles.join(" ; ")
            )));
        }
        let mut avertissements = c.avertissements;
        avertissements.push(
            "Seul le bloc de ce client est modifié, et seules ses sections changées sont régénérées (injection, rotation, prérequis, mode, ressource et id restent identiques) ; le reste du fichier est conservé tel quel."
                .into(),
        );
        if commentaires {
            avertissements.push("Des commentaires du bloc de ce client, dans une section modifiée, sont perdus (serde_yaml ne les conserve pas).".into());
        }
        let diff = unified_diff(&c.fichier, c.base.as_deref().unwrap_or(""), &contenu);
        let entree = deployer_domain::keycloak::entree_existante(&contenu, realm, client_id)
            .ok()
            .and_then(|(_, m)| serde_yaml::to_string(&m).ok())
            .unwrap_or_default();
        Ok(ResyncPrepare {
            realm: realm.into(),
            client_id: client_id.into(),
            fichier: c.fichier,
            ecarts: choisis,
            entree,
            contenu,
            diff,
            avertissements,
            base: c.base,
        })
    }

    /// Trace chaînée de la demande de resynchronisation (quand le journal d'audit est monté, c'est-à-dire en mode `ecriture`).
    pub fn journaliser_resync(
        &self,
        acteur: &str,
        role: &str,
        realm: &str,
        client_id: &str,
        cles: &[String],
    ) -> Result<(), LienError> {
        if let Some((_, audit)) = self.ecriture.as_ref() {
            audit
                .ajouter(&self.entree(
                    acteur,
                    role,
                    "resync_brouillon",
                    realm,
                    client_id,
                    &format!("{} écart(s) : {}", cles.len(), cles.join(", ")),
                    "brouillon",
                ))
                .map_err(|e| LienError::Interne(e.to_string()))?;
        }
        Ok(())
    }
}
