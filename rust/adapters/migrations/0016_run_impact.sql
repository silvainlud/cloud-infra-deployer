-- Stacks principales affectées par une tâche (JSON, liste triée), fixées à l'admission : filtrage par périmètre.
-- NULL : tâche globale ou d'impact inconnu.
ALTER TABLE runs ADD COLUMN impact_json TEXT;
