-- Plusieurs processus (interface et proxy) partagent la même base : propriétaire (instance) et signe de vie des lignes en cours,
-- verrous inter-processus à bail.
ALTER TABLE runs ADD COLUMN instance TEXT;
ALTER TABLE runs ADD COLUMN updated_at TEXT;
ALTER TABLE operations ADD COLUMN instance TEXT;

CREATE TABLE locks (
    name       TEXT PRIMARY KEY,
    instance   TEXT NOT NULL,
    holder     TEXT NOT NULL,
    expires_at TEXT NOT NULL
) STRICT;
