-- Importations uniques des anciens fichiers JSON (une ligne par source, pour ne les importer qu'une fois).
CREATE TABLE imports (
    source      TEXT PRIMARY KEY,
    imported_at TEXT NOT NULL,
    count       INTEGER NOT NULL
) STRICT;
