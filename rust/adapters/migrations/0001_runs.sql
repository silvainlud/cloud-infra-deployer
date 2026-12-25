-- Runs (exécutions), traces et rapports ; état d'idempotence du proxy de déploiement (une ligne).
CREATE TABLE runs (
    id            TEXT PRIMARY KEY,
    pipeline      TEXT NOT NULL,
    trigger_kind  TEXT NOT NULL,
    trigger_actor TEXT NOT NULL,
    status        TEXT NOT NULL CHECK (status IN ('running', 'succeeded', 'failed')),
    -- RFC 3339 UTC, 9 décimales : l'ordre lexicographique est l'ordre chronologique.
    started_at    TEXT NOT NULL,
    finished_at   TEXT,
    report_json   TEXT
) STRICT;

CREATE INDEX runs_started_at ON runs (started_at DESC);
CREATE INDEX runs_pipeline_started_at ON runs (pipeline, started_at DESC);

CREATE TABLE run_events (
    run_id  TEXT NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
    seq     INTEGER NOT NULL,
    at      TEXT NOT NULL,
    level   TEXT NOT NULL CHECK (level IN ('debug', 'info', 'warn', 'error')),
    step    TEXT NOT NULL,
    message TEXT NOT NULL,
    PRIMARY KEY (run_id, seq)
) STRICT;

CREATE TABLE deploy_state (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    json       TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;
