-- Journal d'audit généralisé (spec docs/rust/CLUSTERS-REDEMARRAGE.md §14) : domaine, adresse de l'appelant et tâche.
-- Les lignes existantes gardent leur hachage : domaine = 'keycloak-client', ip et run_id absents (NULL).
ALTER TABLE kc_audit ADD COLUMN domaine TEXT NOT NULL DEFAULT 'keycloak-client';
ALTER TABLE kc_audit ADD COLUMN ip TEXT;
ALTER TABLE kc_audit ADD COLUMN run_id TEXT;
