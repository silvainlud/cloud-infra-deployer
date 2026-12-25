-- Opérations longues (Traefik, crons, sauvegardes) : un document JSON par opération.
CREATE TABLE operations (
    kind       TEXT NOT NULL,
    id         TEXT NOT NULL,
    started_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    json       TEXT NOT NULL,
    PRIMARY KEY (kind, id)
) STRICT;
CREATE INDEX operations_by_start ON operations (kind, started_at DESC);
