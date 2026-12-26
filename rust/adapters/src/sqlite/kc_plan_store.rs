use super::{se, SqliteDb};
use deployer_application::keycloak::PlanStore;
use deployer_application::AppError;
use deployer_domain::keycloak::Plan;

/// Dernier plan Keycloak (table `kc_plans`, une ligne) et état « appliqué ».
#[derive(Clone)]
pub struct SqliteKcPlans {
    db: SqliteDb,
}

impl SqliteKcPlans {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }
}

impl PlanStore for SqliteKcPlans {
    fn charger(&self) -> Result<Option<(Plan, Option<String>)>, AppError> {
        let conn = self.db.lock();
        let ligne = conn.query_row(
            "SELECT plan, applique FROM kc_plans WHERE id = 1",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        );
        match ligne {
            Ok((json, applique)) => Ok(serde_json::from_str::<Plan>(&json)
                .ok()
                .map(|p| (p, applique))),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(se(e)),
        }
    }

    fn enregistrer(&self, plan: &Plan) -> Result<(), AppError> {
        let json = serde_json::to_string(plan).map_err(se)?;
        // l'état « appliqué » n'est conservé que pour le même plan (même empreinte)
        self.db
            .lock()
            .execute(
                "INSERT INTO kc_plans (id, plan, empreinte, applique) VALUES (1, ?1, ?2, NULL)
                 ON CONFLICT(id) DO UPDATE SET plan = ?1, applique = CASE WHEN empreinte = ?2 THEN applique ELSE NULL END, empreinte = ?2",
                rusqlite::params![json, plan.empreinte],
            )
            .map_err(se)?;
        Ok(())
    }

    fn marquer_applique(&self, empreinte: &str) -> Result<(), AppError> {
        self.db
            .lock()
            .execute(
                "UPDATE kc_plans SET applique = ?1 WHERE id = 1 AND empreinte = ?1",
                [empreinte],
            )
            .map_err(se)?;
        Ok(())
    }
}
