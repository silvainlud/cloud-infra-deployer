-- Point de reprise d'une tâche (JSON) : le deployer qui se redéploie lui-même l'écrit avant de déclencher Coolify, le démarrage suivant
-- reprend la tâche « en cours » qui le porte au lieu de la déclarer interrompue. Nouveau statut `interrupted` : SQLite ne modifie pas une
-- contrainte CHECK, les deux tables sont donc recréées (enfant d'abord : aucune cascade ne vide les traces).
CREATE TABLE runs_new (
    id            TEXT PRIMARY KEY,
    pipeline      TEXT NOT NULL,
    trigger_kind  TEXT NOT NULL,
    trigger_actor TEXT NOT NULL,
    status        TEXT NOT NULL CHECK (status IN ('running', 'succeeded', 'failed', 'interrupted')),
    started_at    TEXT NOT NULL,
    finished_at   TEXT,
    report_json   TEXT,
    instance      TEXT,
    updated_at    TEXT,
    params_json   TEXT,
    resume_json   TEXT
) STRICT;
INSERT INTO runs_new (id, pipeline, trigger_kind, trigger_actor, status, started_at, finished_at, report_json, instance, updated_at, params_json)
    SELECT id, pipeline, trigger_kind, trigger_actor, status, started_at, finished_at, report_json, instance, updated_at, params_json FROM runs;

CREATE TABLE run_events_new (
    run_id  TEXT NOT NULL REFERENCES runs_new (id) ON DELETE CASCADE,
    seq     INTEGER NOT NULL,
    at      TEXT NOT NULL,
    level   TEXT NOT NULL CHECK (level IN ('debug', 'info', 'warn', 'error')),
    step    TEXT NOT NULL,
    message TEXT NOT NULL,
    PRIMARY KEY (run_id, seq)
) STRICT;
INSERT INTO run_events_new SELECT run_id, seq, at, level, step, message FROM run_events;

DROP TABLE run_events;
DROP TABLE runs;
ALTER TABLE runs_new RENAME TO runs;
ALTER TABLE run_events_new RENAME TO run_events;
CREATE INDEX runs_started_at ON runs (started_at DESC);
CREATE INDEX runs_pipeline_started_at ON runs (pipeline, started_at DESC);
