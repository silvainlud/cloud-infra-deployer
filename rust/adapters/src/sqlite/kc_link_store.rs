use super::{parse_ts, se, ts, SqliteDb};
use deployer_application::keycloak::{Lien, LinkStore};
use deployer_application::AppError;

/// Liens manuels client Keycloak → ressource (table `kc_liens`). Aucun secret.
#[derive(Clone)]
pub struct SqliteKcLinkStore {
    db: SqliteDb,
}

impl SqliteKcLinkStore {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }
}

impl LinkStore for SqliteKcLinkStore {
    fn list(&self) -> Result<Vec<Lien>, AppError> {
        let conn = self.db.lock();
        let mut st = conn
            .prepare("SELECT realm, client_id, ressource, cree_par, cree_a FROM kc_liens ORDER BY realm, client_id")
            .map_err(se)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(se)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(se)?;
        rows.into_iter()
            .map(|(realm, client_id, ressource, cree_par, cree_a)| {
                Ok(Lien {
                    realm,
                    client_id,
                    ressource,
                    cree_par,
                    cree_a: parse_ts(&cree_a)?,
                })
            })
            .collect()
    }

    fn put(&self, l: &Lien) -> Result<(), AppError> {
        self.db
            .lock()
            .execute(
                "INSERT INTO kc_liens (realm, client_id, ressource, cree_par, cree_a) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (realm, client_id) DO UPDATE SET ressource = ?3, cree_par = ?4, cree_a = ?5",
                rusqlite::params![l.realm, l.client_id, l.ressource, l.cree_par, ts(l.cree_a)],
            )
            .map_err(se)?;
        Ok(())
    }

    fn remove(&self, realm: &str, client_id: &str) -> Result<(), AppError> {
        self.db
            .lock()
            .execute(
                "DELETE FROM kc_liens WHERE realm = ?1 AND client_id = ?2",
                rusqlite::params![realm, client_id],
            )
            .map_err(se)?;
        Ok(())
    }
}
