-- INUTILISÉE : les liens client Keycloak -> ressource ne sont plus en base. Ils vivent dans le dépôt cloud-infra (entrée
-- `mode: observe` du keycloak.yaml de la stack) et sont déduits à la lecture. La table est conservée vide et sans lecteur :
-- supprimer la migration ferait refuser par le binaire une base locale qui l'aurait déjà appliquée (« base plus récente que
-- le binaire »). Ne pas y écrire.
CREATE TABLE kc_liens (
    realm     TEXT NOT NULL,
    client_id TEXT NOT NULL,
    ressource TEXT NOT NULL,
    cree_par  TEXT NOT NULL,
    cree_a    TEXT NOT NULL,
    PRIMARY KEY (realm, client_id)
) STRICT;
