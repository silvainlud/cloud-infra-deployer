//! Persistance des opérations longues (synchronisations Traefik, crons, sauvegardes) : un document JSON par opération. Une erreur
//! d'écriture n'interrompt jamais l'opération.

use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const KIND_TRAEFIK: &str = "traefik";
pub const KIND_CRONS: &str = "crons";
pub const KIND_BACKUPS: &str = "sauvegardes";
/// Synchronisations lancées depuis l'interface (ne se mélangent pas à celles du proxy GitHub).
pub const KIND_BACKUPS_UI: &str = "sauvegardes-ui";

/// Texte laissé sur une opération qui tournait quand le service s'est arrêté.
pub const INTERRUPTED: &str = "interrompue par un redémarrage du service";

pub trait OperationStore: Send + Sync {
    /// Crée ou remplace l'opération.
    fn save(&self, kind: &str, id: &str, started: DateTime<Utc>, json: &str);
    /// Les `limit` dernières opérations du type, de la plus récente à la plus ancienne.
    fn load(&self, kind: &str, limit: usize) -> Vec<String>;
}

type Rows = BTreeMap<(String, String), (DateTime<Utc>, String)>;

/// Version en mémoire (tests).
#[derive(Default)]
pub struct MemOperationStore {
    rows: Mutex<Rows>,
}

impl OperationStore for MemOperationStore {
    fn save(&self, kind: &str, id: &str, started: DateTime<Utc>, json: &str) {
        self.rows
            .lock()
            .unwrap()
            .insert((kind.into(), id.into()), (started, json.into()));
    }
    fn load(&self, kind: &str, limit: usize) -> Vec<String> {
        let g = self.rows.lock().unwrap();
        let mut v: Vec<_> = g
            .iter()
            .filter(|((k, _), _)| k == kind)
            .map(|(_, r)| r.clone())
            .collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.0));
        v.into_iter().take(limit).map(|r| r.1).collect()
    }
}
