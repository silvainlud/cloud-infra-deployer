-- Liens manuels client Keycloak -> ressource du catalogue (étape 2 de l'étude des clients Keycloak). Sans effet sur Keycloak.
-- Aucun secret. Un client n'a qu'un lien : le refaire remplace le précédent.
CREATE TABLE kc_liens (
    realm     TEXT NOT NULL,
    client_id TEXT NOT NULL,
    ressource TEXT NOT NULL,
    cree_par  TEXT NOT NULL,
    cree_a    TEXT NOT NULL,
    PRIMARY KEY (realm, client_id)
) STRICT;
