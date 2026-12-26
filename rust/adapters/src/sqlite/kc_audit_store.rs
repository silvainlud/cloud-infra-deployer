use super::{parse_ts, se, ts, SqliteDb};
use deployer_application::keycloak::AuditStore;
use deployer_application::AppError;
use deployer_domain::keycloak::{hacher, verifier_chaine, EntreeAudit, NouvelleEntree};

/// Journal d'audit Keycloak (table `kc_audit`) : ajout seulement (triggers SQL), chaîné par hachage.
#[derive(Clone)]
pub struct SqliteKcAudit {
    db: SqliteDb,
}

impl SqliteKcAudit {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    fn lire(&self, sql: &str, param: i64) -> Result<Vec<EntreeAudit>, AppError> {
        let conn = self.db.lock();
        let mut st = conn.prepare(sql).map_err(se)?;
        let rows = st
            .query_map([param], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
                        .map(|i| r.get::<_, String>(i).unwrap_or_default()),
                    r.get::<_, Option<String>>(13)?,
                    r.get::<_, Option<String>>(14)?,
                ))
            })
            .map_err(se)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(se)?;
        rows.into_iter()
            .map(|(id, c, ip, run_id)| {
                Ok(EntreeAudit {
                    id,
                    entree: NouvelleEntree {
                        at: parse_ts(&c[0])?,
                        acteur: c[1].clone(),
                        role: c[2].clone(),
                        action: c[3].clone(),
                        realm: c[4].clone(),
                        client_id: c[5].clone(),
                        diff_redige: c[6].clone(),
                        resultat: c[7].clone(),
                        plan: c[8].clone(),
                        domaine: c[11].clone(),
                        ip,
                        run_id,
                    },
                    hash_prec: c[9].clone(),
                    hash: c[10].clone(),
                })
            })
            .collect()
    }
}

const COLONNES: &str =
    "id, at, acteur, role, action, realm, client_id, diff_redige, resultat, plan, hash_prec, hash, domaine, ip, run_id";

impl AuditStore for SqliteKcAudit {
    fn ajouter(&self, e: &NouvelleEntree) -> Result<EntreeAudit, AppError> {
        let mut conn = self.db.lock();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(se)?;
        let prec: String = tx
            .query_row(
                "SELECT hash FROM kc_audit ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or_default();
        let hash = hacher(&prec, e);
        tx.execute(
            "INSERT INTO kc_audit (at, acteur, role, action, realm, client_id, diff_redige, resultat, plan, hash_prec, hash, domaine, ip, run_id) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            rusqlite::params![ts(e.at), e.acteur, e.role, e.action, e.realm, e.client_id, e.diff_redige, e.resultat, e.plan, prec, hash, e.domaine_effectif(), e.ip, e.run_id],
        )
        .map_err(se)?;
        let id = tx.last_insert_rowid();
        tx.commit().map_err(se)?;
        Ok(EntreeAudit {
            id,
            entree: e.clone(),
            hash_prec: prec,
            hash,
        })
    }

    fn dernieres(&self, limite: usize) -> Result<Vec<EntreeAudit>, AppError> {
        self.lire(
            &format!("SELECT {COLONNES} FROM kc_audit ORDER BY id DESC LIMIT ?1"),
            limite as i64,
        )
    }

    fn ecritures_depuis(&self, depuis: chrono::DateTime<chrono::Utc>) -> Result<usize, AppError> {
        let n: i64 = self
            .db
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM kc_audit WHERE at >= ?1 AND resultat = 'ok' AND action IN ('creer','mettre_a_jour','adopter','supprimer')",
                [ts(depuis)],
                |r| r.get(0),
            )
            .map_err(se)?;
        Ok(n as usize)
    }

    fn verifier(&self) -> Result<Result<(), i64>, AppError> {
        let v = self.lire(
            &format!("SELECT {COLONNES} FROM kc_audit WHERE id > ?1 ORDER BY id"),
            0,
        )?;
        Ok(verifier_chaine(&v))
    }
}
