use super::{se, ts, SqliteDb, KEPT_OPERATIONS};
use chrono::{DateTime, Utc};
use deployer_application::operations::OperationStore;

/// Opérations Traefik, crons et sauvegardes dans SQLite (rétention par `purge`, plafond par type).
#[derive(Clone)]
pub struct SqliteOperationStore {
    db: SqliteDb,
}

impl SqliteOperationStore {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }
}

impl OperationStore for SqliteOperationStore {
    fn save(&self, kind: &str, id: &str, started: DateTime<Utc>, json: &str) {
        let conn = self.db.lock();
        let res = conn
            .execute(
                "INSERT INTO operations (kind, id, started_at, updated_at, json, instance) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (kind, id) DO UPDATE SET json = ?5, updated_at = ?4, instance = ?6",
                rusqlite::params![kind, id, ts(started), ts(Utc::now()), json, self.db.instance()],
            )
            .and_then(|_| {
                conn.execute(
                    "DELETE FROM operations WHERE kind = ?1 AND id NOT IN
                     (SELECT id FROM operations WHERE kind = ?1 ORDER BY started_at DESC LIMIT ?2)",
                    rusqlite::params![kind, KEPT_OPERATIONS],
                )
            });
        if let Err(e) = res {
            tracing::warn!(erreur = %se(e), type_operation = kind, "opération : écriture impossible");
        }
    }

    fn load(&self, kind: &str, limit: usize) -> Vec<String> {
        let conn = self.db.lock();
        let r = conn
            .prepare(
                "SELECT json FROM operations WHERE kind = ?1 ORDER BY started_at DESC LIMIT ?2",
            )
            .and_then(|mut st| {
                st.query_map(rusqlite::params![kind, limit as i64], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()
            });
        r.unwrap_or_else(|e| {
            tracing::warn!(erreur = %se(e), type_operation = kind, "opérations : lecture impossible");
            vec![]
        })
    }

    fn load_view(&self, kind: &str, limit: usize) -> Vec<String> {
        let conn = self.db.lock();
        let rows = conn
            .prepare(
                "SELECT json, updated_at FROM operations WHERE kind = ?1 ORDER BY started_at DESC LIMIT ?2",
            )
            .and_then(|mut st| {
                st.query_map(rusqlite::params![kind, limit as i64], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()
            });
        let now = Utc::now();
        match rows {
            Ok(rows) => rows
                .into_iter()
                .map(|(json, updated)| mark_stale(&json, &updated, now))
                .collect(),
            Err(e) => {
                tracing::warn!(erreur = %se(e), type_operation = kind, "opérations : lecture impossible");
                vec![]
            }
        }
    }

    fn is_foreign(&self, kind: &str, id: &str) -> bool {
        let conn = self.db.lock();
        let owner: Option<Option<String>> = conn
            .query_row(
                "SELECT instance FROM operations WHERE kind = ?1 AND id = ?2",
                [kind, id],
                |r| r.get(0),
            )
            .ok();
        // Ligne d'avant la migration (propriétaire inconnu) : considérée comme la nôtre.
        matches!(owner, Some(Some(o)) if o != self.db.instance())
    }

    fn acquire(&self, name: &str, holder: &str, ttl_secs: i64) -> Result<(), String> {
        match self.db.try_lock_named(
            name,
            holder,
            chrono::Duration::seconds(ttl_secs),
            Utc::now(),
        ) {
            Ok(None) => Ok(()),
            Ok(Some(instance)) => Err(format!(
                "une synchronisation est déjà en cours (verrou « {name} » tenu par « {instance} »)"
            )),
            // Base inaccessible : ne pas bloquer le service, l'opération échouera d'elle-même si la base est réellement HS.
            Err(e) => {
                tracing::warn!(erreur = %e, verrou = name, "verrou inter-processus indisponible");
                Ok(())
            }
        }
    }

    fn release(&self, name: &str, holder: &str) {
        if let Err(e) = self.db.unlock_named(name, holder) {
            tracing::warn!(erreur = %e, verrou = name, "libération du verrou impossible");
        }
    }
}

/// Présente comme interrompue une opération « en_cours » sans signe de vie (`updated_at`) depuis plus de `STALE_AFTER_SECS` :
/// `etat` (et ceux des sous-objets, p. ex. les cibles Traefik) passe à `echec`, `fin` et `erreur` sont renseignés. Rien n'est écrit.
fn mark_stale(json: &str, updated_at: &str, now: DateTime<Utc>) -> String {
    let alive = super::parse_ts(updated_at).unwrap_or(now);
    if now - alive <= chrono::Duration::seconds(super::STALE_AFTER_SECS) {
        return json.to_string();
    }
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(json) else {
        return json.to_string();
    };
    if v.get("etat").and_then(|e| e.as_str()) != Some("en_cours") {
        return json.to_string();
    }
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(o) => {
                if o.get("etat").and_then(|e| e.as_str()) == Some("en_cours") {
                    o.insert("etat".into(), "echec".into());
                    if o.contains_key("erreur") || o.contains_key("service_supprime") {
                        o.insert("erreur".into(), super::INTERRUPTED_VIEW.into());
                    }
                }
                o.values_mut().for_each(walk);
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    if let Some(o) = v.as_object_mut() {
        o.insert("fin".into(), updated_at.into());
        o.insert("erreur".into(), super::INTERRUPTED_VIEW.into());
    }
    v.to_string()
}
