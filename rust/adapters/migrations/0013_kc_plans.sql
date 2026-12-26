-- Dernier plan Keycloak (une seule ligne) et empreinte du dernier plan appliqué : survivent à un redémarrage.
-- Le plan ne contient ni secret ni valeur de variable (champs, écarts de configuration, empreinte, instants).
CREATE TABLE kc_plans (
    id        INTEGER PRIMARY KEY CHECK (id = 1),
    plan      TEXT NOT NULL,
    empreinte TEXT NOT NULL,
    applique  TEXT
) STRICT;
