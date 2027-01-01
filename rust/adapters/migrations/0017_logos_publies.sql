-- Logos des clients Keycloak publiés dans le bucket S3 : une ligne par client déclaré. `envoye_le` non nul prouve qu'un objet a été
-- envoyé par le deployer (seul cas où il peut le supprimer). `png` : image publiée, gardée pour l'aperçu de la page Diagnostic.
CREATE TABLE logos_publies (
    realm      TEXT NOT NULL,
    client_id  TEXT NOT NULL,
    cle        TEXT NOT NULL,
    empreinte  TEXT,
    largeur    INTEGER,
    hauteur    INTEGER,
    source     TEXT,
    envoye_le  TEXT,
    erreur     TEXT,
    etat       TEXT NOT NULL CHECK (etat IN ('a_jour', 'sans_image', 'erreur')),
    png        BLOB,
    PRIMARY KEY (realm, client_id)
);
