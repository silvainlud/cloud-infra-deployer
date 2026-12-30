-- Tâche parente d'une tâche enfant (lancée par une autre tâche, par exemple une analyse d'images qui lance un scan par image).
ALTER TABLE runs ADD COLUMN parent_id TEXT;
CREATE INDEX IF NOT EXISTS runs_parent_id ON runs (parent_id);
