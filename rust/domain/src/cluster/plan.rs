//! États, règles pures et plan de redémarrage (spec §7, §8, §9). Aucun accès réseau ni disque.

use super::definition::{Cluster, Impact, Mode, Role};
use serde::Serialize;
use std::collections::BTreeMap;

/// Résultat d'un contrôle : jamais une chaîne libre. `Inconnu` : la sonde n'a pas pu répondre (le deployer ne peut pas joindre le
/// membre) ; il est traité comme `Ko` pour avancer mais le rapport le distingue d'un membre malade.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "etat", content = "cause", rename_all = "lowercase")]
pub enum EtatControle {
    Ok,
    Ko(String),
    Inconnu(String),
}

impl EtatControle {
    pub fn est_ok(&self) -> bool {
        matches!(self, Self::Ok)
    }
    pub fn cause(&self) -> &str {
        match self {
            Self::Ok => "",
            Self::Ko(c) | Self::Inconnu(c) => c,
        }
    }
}

/// Un contrôle évalué (libellé sans secret + résultat).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ControleEvalue {
    pub libelle: String,
    #[serde(flatten)]
    pub etat: EtatControle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct EtatMembre {
    pub controles: Vec<ControleEvalue>,
    /// Contrôle de convergence évalué sur ce membre (`None` : la définition n'a pas de `groupe`).
    pub groupe: Option<ControleEvalue>,
    /// Version lue (facultative), pour le rapport.
    pub version: Option<String>,
    /// Commit déployé (facultatif), pour le rapport.
    pub commit: Option<String>,
}

impl EtatMembre {
    /// Sain : **tous** les contrôles du membre sont `Ok` ensemble (§7.1).
    pub fn sain(&self) -> bool {
        self.controles.iter().all(|c| c.etat.est_ok())
    }
    /// Au moins un contrôle n'a pas pu répondre (le membre n'est peut-être pas malade).
    pub fn injoignable(&self) -> bool {
        self.controles
            .iter()
            .any(|c| matches!(c.etat, EtatControle::Inconnu(_)))
    }
    pub fn groupe_ok(&self) -> bool {
        self.groupe.as_ref().is_none_or(|g| g.etat.est_ok())
    }
    /// Causes des contrôles non `Ok`, une phrase chacune.
    pub fn causes(&self) -> Vec<String> {
        self.controles
            .iter()
            .chain(self.groupe.iter())
            .filter(|c| !c.etat.est_ok())
            .map(|c| format!("{} : {}", c.libelle, c.etat.cause()))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct EtatCluster {
    pub membres: BTreeMap<String, EtatMembre>,
}

impl EtatCluster {
    /// Complet (§7.2) : tous les membres sains et le groupe `Ok` sur chacun.
    pub fn complet(&self) -> bool {
        !self.membres.is_empty() && self.membres.values().all(|m| m.sain() && m.groupe_ok())
    }
    pub fn non_sains(&self) -> Vec<&String> {
        self.membres
            .iter()
            .filter(|(_, m)| !m.sain())
            .map(|(k, _)| k)
            .collect()
    }
    /// Membres dont le groupe n'est pas `Ok` alors qu'eux-mêmes sont sains.
    pub fn non_convergents(&self) -> Vec<&String> {
        self.membres
            .iter()
            .filter(|(_, m)| m.sain() && !m.groupe_ok())
            .map(|(k, _)| k)
            .collect()
    }
    /// Convergence non mesurée : aucun membre n'a de contrôle de groupe.
    pub fn groupe_mesure(&self) -> bool {
        self.membres.values().any(|m| m.groupe.is_some())
    }
}

/// État global affiché (carte du cluster).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EtatGlobal {
    Complet,
    Degrade,
    EnOperation,
    Inconnu,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusPlan {
    ModeInterdit(Mode),
    MembreInconnu(String),
    SelectionVide,
    LiaisonManquante(String),
    ClusterIncomplet(Vec<String>),
    /// Réparation : un membre non sélectionné n'est pas sain, ou toucher le dernier membre sain.
    AutresMembresMalades(Vec<String>),
    DernierMembreSain(String),
    TropIndisponibles {
        max: usize,
    },
    OptionnellesSansRessource,
}

impl std::fmt::Display for RefusPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ModeInterdit(m) => write!(f, "le mode {} n'est pas autorisé pour ce cluster", m.nom()),
            Self::MembreInconnu(m) => write!(f, "membre inconnu : {m}"),
            Self::SelectionVide => write!(f, "aucun membre à traiter"),
            Self::LiaisonManquante(s) => write!(f, "la stack {s} n'a pas de liaison Coolify (.coolify.yaml)"),
            Self::ClusterIncomplet(l) => write!(
                f,
                "le cluster n'est pas complet ({}) : lancez la réparation d'un membre (entrée membres) plutôt qu'un redémarrage général",
                l.join(" ; ")
            ),
            Self::AutresMembresMalades(l) => write!(
                f,
                "réparation refusée : les autres membres doivent être sains pour porter le service ({})",
                l.join(", ")
            ),
            Self::DernierMembreSain(m) => write!(f, "le membre {m} est le dernier membre sain : il n'est jamais touché pour en réparer un autre"),
            Self::TropIndisponibles { max } => write!(f, "plus de {max} membre(s) hors service en même temps : refusé"),
            Self::OptionnellesSansRessource => write!(f, "aucune ressource optionnelle dans ce cluster"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RessourcePlanifiee {
    pub stack: String,
    /// Uuid Coolify résolu par la liaison `.coolify.yaml` (jamais saisi).
    pub uuid: String,
    pub role: Role,
    pub optionnelle: bool,
    pub impact: Option<Impact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActionMembre {
    pub membre: String,
    pub titre: String,
    pub ressources: Vec<RessourcePlanifiee>,
}

/// Plan construit **uniquement** par [`planifier`] à partir d'une définition valide et d'un état initial acceptable : c'est la seule
/// entrée de la fonction d'écriture, qui ne peut donc pas appeler Coolify avec un uuid arbitraire (champs privés).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanRedemarrage {
    cluster: String,
    mode: Mode,
    actions: Vec<ActionMembre>,
    reparation: bool,
    impact: bool,
}

impl PlanRedemarrage {
    pub fn cluster(&self) -> &str {
        &self.cluster
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn actions(&self) -> &[ActionMembre] {
        &self.actions
    }
    pub fn reparation(&self) -> bool {
        self.reparation
    }
    /// Une ressource « à impact » est incluse : validation supplémentaire obligatoire.
    pub fn impact(&self) -> bool {
        self.impact
    }
    pub fn membres(&self) -> Vec<&str> {
        self.actions.iter().map(|a| a.membre.as_str()).collect()
    }
    /// Plan restreint aux membres non encore terminés (reprise). Ne crée aucune action nouvelle.
    pub fn sans(&self, termines: &[String]) -> PlanRedemarrage {
        let mut p = self.clone();
        p.actions.retain(|a| !termines.contains(&a.membre));
        p
    }
}

/// Construit le plan (§8.1 étapes 1 et 4). `selection` vide = tous les membres ; sinon réparation. `uuids` : stack → uuid.
pub fn planifier(
    def: &Cluster,
    mode: Mode,
    selection: &[String],
    avec_optionnelles: bool,
    etat: &EtatCluster,
    uuids: &BTreeMap<String, String>,
) -> Result<PlanRedemarrage, RefusPlan> {
    if !def.modes.contains(&mode) {
        return Err(RefusPlan::ModeInterdit(mode));
    }
    for s in selection {
        if !def.membres.contains_key(s) {
            return Err(RefusPlan::MembreInconnu(s.clone()));
        }
    }
    if avec_optionnelles
        && !def
            .membres
            .values()
            .any(|m| m.ressources.iter().any(|r| r.optionnelle))
    {
        return Err(RefusPlan::OptionnellesSansRessource);
    }
    let ordre: Vec<&String> = def
        .ordre_pour(mode)
        .iter()
        .filter(|m| selection.is_empty() || selection.contains(m))
        .collect();
    if ordre.is_empty() {
        return Err(RefusPlan::SelectionVide);
    }
    let reparation = !selection.is_empty() && selection.len() < def.membres.len();
    if !reparation {
        if !etat.complet() {
            let mut causes: Vec<String> = vec![];
            for (id, m) in &etat.membres {
                for c in m.causes() {
                    causes.push(format!("{id} : {c}"));
                }
            }
            if causes.is_empty() {
                causes.push("état illisible".into());
            }
            return Err(RefusPlan::ClusterIncomplet(causes));
        }
    } else {
        let autres: Vec<String> = def
            .membres
            .keys()
            .filter(|m| !selection.contains(m))
            .filter(|m| etat.membres.get(*m).is_none_or(|e| !e.sain()))
            .cloned()
            .collect();
        if !autres.is_empty() {
            return Err(RefusPlan::AutresMembresMalades(autres));
        }
        // Toucher un membre sain suppose qu'il reste assez de membres sains : jamais le dernier.
        let sains = etat.membres.values().filter(|m| m.sain()).count();
        for m in &ordre {
            let sain = etat.membres.get(*m).is_some_and(|e| e.sain());
            if sain && sains <= 1 {
                return Err(RefusPlan::DernierMembreSain((*m).clone()));
            }
        }
    }
    // Invariant : au plus `max_indisponibles` membres hors service à tout instant (un membre déjà malade ne compte pas deux fois).
    let hors = etat.membres.values().filter(|m| !m.sain()).count();
    let touche_sain = ordre
        .iter()
        .any(|m| etat.membres.get(*m).is_some_and(|e| e.sain()));
    if hors + usize::from(touche_sain) > def.max_indisponibles {
        return Err(RefusPlan::TropIndisponibles {
            max: def.max_indisponibles,
        });
    }
    let mut actions = vec![];
    let mut impact = false;
    for id in ordre {
        let m = &def.membres[id];
        // Ressources de service d'abord, puis les optionnelles retenues, chacune dans l'ordre du fichier.
        let (opt, svc): (Vec<_>, Vec<_>) = m.ressources.iter().partition(|r| r.optionnelle);
        let mut res = vec![];
        for r in svc
            .into_iter()
            .chain(opt.into_iter().filter(|_| avec_optionnelles))
        {
            let uuid = uuids
                .get(&r.stack)
                .cloned()
                .ok_or_else(|| RefusPlan::LiaisonManquante(r.stack.clone()))?;
            if r.impact.is_some() {
                impact = true;
            }
            res.push(RessourcePlanifiee {
                stack: r.stack.clone(),
                uuid,
                role: r.role,
                optionnelle: r.optionnelle,
                impact: r.impact,
            });
        }
        actions.push(ActionMembre {
            membre: id.clone(),
            titre: m.titre.clone(),
            ressources: res,
        });
    }
    Ok(PlanRedemarrage {
        cluster: def.cluster.clone(),
        mode,
        actions,
        reparation,
        impact,
    })
}

/// Règle de compatibilité `meme_mineure` : même majeure et même mineure (les correctifs passent).
pub fn meme_mineure(en_marche: &str, cible: &str) -> bool {
    fn mm(v: &str) -> Option<(u64, u64)> {
        let v = v.trim().trim_start_matches('v');
        let mut it = v.split(['.', '-', '+']);
        Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
    }
    matches!((mm(en_marche), mm(cible)), (Some(a), Some(b)) if a == b)
}

/// Extrait la version d'une référence d'image (`quay.io/keycloak/keycloak:26.8.4` → `26.8.4`) ; `None` si l'étiquette n'est pas fixée.
pub fn version_d_image(image: &str) -> Option<String> {
    let t = image.rsplit_once(':')?.1;
    if t.contains('/') || !t.chars().next()?.is_ascii_digit() {
        return None;
    }
    Some(t.to_string())
}

// ---- verrous et exclusions (§9) ----

/// Clé d'exclusion d'écriture d'un cluster.
pub fn cle_exclusion(cluster: &str) -> String {
    format!("cluster:{cluster}")
}

/// Familles d'exclusion d'une pipeline existante : les écritures de clients Keycloak appartiennent à la famille `keycloak`.
pub fn familles_de(pipeline: &str) -> Vec<String> {
    use crate::keycloak::{PIPELINE_LECTURE, PIPELINE_PLAN};
    if pipeline.starts_with("keycloak-")
        && pipeline != PIPELINE_LECTURE
        && pipeline != PIPELINE_PLAN
    {
        return vec!["keycloak".into()];
    }
    vec![]
}

/// Conflits déclarés par un redémarrage (§9) : `traefik-*` toujours, `sauvegardes-sync` si une ressource à impact est incluse,
/// et chaque famille de la définition (`famille:<nom>`).
pub fn conflits_du_cluster(def: &Cluster, avec_impact: bool) -> Vec<String> {
    let mut v = vec!["traefik-*".to_string()];
    if avec_impact {
        v.push("sauvegardes-sync".into());
    }
    v.extend(def.exclusions.iter().map(|f| format!("famille:{f}")));
    v
}

/// `motifs` (identifiants, `prefixe-*` ou `famille:<nom>`) désigne-t-il la pipeline `id` de familles `familles` ?
pub fn en_conflit(motifs: &[String], id: &str, familles: &[String]) -> bool {
    motifs.iter().any(|m| {
        if let Some(f) = m.strip_prefix("famille:") {
            familles.iter().any(|x| x == f)
        } else if let Some(p) = m.strip_suffix('*') {
            id.starts_with(p)
        } else {
            m == id
        }
    })
}
