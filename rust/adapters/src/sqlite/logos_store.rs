use super::{parse_ts, se, ts, SqliteDb};
use deployer_application::logos::LogosStore;
use deployer_application::AppError;
use deployer_domain::logos::{EntreeLogo, EtatLogo};

/// État des logos publiés (table `logos_publies`).
#[derive(Clone)]
pub struct SqliteLogos {
    db: SqliteDb,
}

impl SqliteLogos {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }
}

impl LogosStore for SqliteLogos {
    fn toutes(&self) -> Result<Vec<EntreeLogo>, AppError> {
        let conn = self.db.lock();
        let mut st = conn
            .prepare(
                "SELECT realm, client_id, cle, empreinte, largeur, hauteur, source, envoye_le, erreur, etat, systeme
                 FROM logos_publies ORDER BY realm, client_id",
            )
            .map_err(se)?;
        let lignes = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<u32>>(4)?,
                    r.get::<_, Option<u32>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, bool>(10)?,
                ))
            })
            .map_err(se)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(se)?;
        lignes
            .into_iter()
            .map(
                |(
                    realm,
                    client_id,
                    cle,
                    empreinte,
                    largeur,
                    hauteur,
                    source,
                    envoye,
                    erreur,
                    etat,
                    systeme,
                )| {
                    Ok(EntreeLogo {
                        realm,
                        client_id,
                        cle,
                        empreinte,
                        largeur,
                        hauteur,
                        source,
                        envoye_le: envoye.as_deref().map(parse_ts).transpose()?,
                        erreur,
                        etat: EtatLogo::depuis_code(&etat).ok_or_else(|| {
                            AppError::Store(format!("état de logo inconnu : {etat}"))
                        })?,
                        systeme,
                    })
                },
            )
            .collect()
    }

    fn enregistrer(&self, e: &EntreeLogo, png: Option<&[u8]>) -> Result<(), AppError> {
        let conn = self.db.lock();
        // `png` absent : l'image mémorisée est conservée ; vide : effacée
        let garder = png.is_none();
        let image = png.filter(|p| !p.is_empty());
        conn.execute(
            "INSERT INTO logos_publies (realm, client_id, cle, empreinte, largeur, hauteur, source, envoye_le, erreur, etat, png, systeme)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?13)
             ON CONFLICT(realm, client_id) DO UPDATE SET
               cle = ?3, empreinte = ?4, largeur = ?5, hauteur = ?6, source = ?7, envoye_le = ?8, erreur = ?9, etat = ?10, systeme = ?13,
               png = CASE WHEN ?12 THEN png ELSE ?11 END",
            rusqlite::params![
                e.realm,
                e.client_id,
                e.cle,
                e.empreinte,
                e.largeur,
                e.hauteur,
                e.source,
                e.envoye_le.map(ts),
                e.erreur,
                e.etat.code(),
                image,
                garder,
                e.systeme,
            ],
        )
        .map_err(se)?;
        Ok(())
    }

    fn retirer(&self, realm: &str, client_id: &str) -> Result<(), AppError> {
        self.db
            .lock()
            .execute(
                "DELETE FROM logos_publies WHERE realm = ?1 AND client_id = ?2",
                [realm, client_id],
            )
            .map_err(se)?;
        Ok(())
    }

    fn apercu(&self, realm: &str, client_id: &str) -> Result<Option<Vec<u8>>, AppError> {
        let r = self.db.lock().query_row(
            "SELECT png FROM logos_publies WHERE realm = ?1 AND client_id = ?2",
            [realm, client_id],
            |r| r.get::<_, Option<Vec<u8>>>(0),
        );
        match r {
            Ok(p) => Ok(p),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(se(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entree(etat: EtatLogo) -> EntreeLogo {
        EntreeLogo {
            realm: "Silvain.Eu".into(),
            client_id: "a/b".into(),
            cle: "Silvain.Eu/a/b.png".into(),
            empreinte: Some("ab".into()),
            largeur: Some(256),
            hauteur: Some(256),
            source: Some("stack:x".into()),
            envoye_le: Some(chrono::Utc::now()),
            erreur: None,
            etat,
            systeme: false,
        }
    }

    #[test]
    fn aller_retour_et_image_conservee_apres_une_erreur() {
        let s = SqliteLogos::new(SqliteDb::open_in_memory().unwrap());
        let mut e = entree(EtatLogo::AJour);
        s.enregistrer(&e, Some(b"PNG")).unwrap();
        assert_eq!(s.apercu("Silvain.Eu", "a/b").unwrap().unwrap(), b"PNG");
        e.etat = EtatLogo::Erreur;
        e.erreur = Some("S3 indisponible".into());
        s.enregistrer(&e, None).unwrap();
        assert_eq!(s.apercu("Silvain.Eu", "a/b").unwrap().unwrap(), b"PNG");
        let l = s.toutes().unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].etat, EtatLogo::Erreur);
        assert_eq!(l[0].erreur.as_deref(), Some("S3 indisponible"));
        assert_eq!(l[0].client_id, "a/b");
        s.enregistrer(&entree(EtatLogo::SansImage), Some(&[]))
            .unwrap();
        assert!(s.apercu("Silvain.Eu", "a/b").unwrap().is_none());
        let mut sys = entree(EtatLogo::AJour);
        sys.systeme = true;
        s.enregistrer(&sys, None).unwrap();
        assert!(s.toutes().unwrap()[0].systeme);
        s.retirer("Silvain.Eu", "a/b").unwrap();
        assert!(s.toutes().unwrap().is_empty());
    }
}
