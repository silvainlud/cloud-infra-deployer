-- Journal d'audit Keycloak : append-only (triggers qui refusent UPDATE et DELETE) et chaîné par hachage (hash_prec -> hash).
-- Aucun secret : diff_redige ne contient que des noms de champs et des valeurs de configuration non sensibles.
CREATE TABLE kc_audit (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    at          TEXT NOT NULL,
    acteur      TEXT NOT NULL,
    role        TEXT NOT NULL,
    action      TEXT NOT NULL,
    realm       TEXT NOT NULL,
    client_id   TEXT NOT NULL,
    diff_redige TEXT NOT NULL,
    resultat    TEXT NOT NULL,
    plan        TEXT NOT NULL,
    hash_prec   TEXT NOT NULL,
    hash        TEXT NOT NULL
) STRICT;
CREATE TRIGGER kc_audit_pas_de_modification BEFORE UPDATE ON kc_audit
BEGIN SELECT RAISE(ABORT, 'kc_audit est append-only'); END;
CREATE TRIGGER kc_audit_pas_de_suppression BEFORE DELETE ON kc_audit
BEGIN SELECT RAISE(ABORT, 'kc_audit est append-only'); END;
