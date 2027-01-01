-- Client système (lecture seule absolue) : le deployer ne supprime jamais l'objet S3 de son logo.
ALTER TABLE logos_publies ADD COLUMN systeme INTEGER NOT NULL DEFAULT 0;
