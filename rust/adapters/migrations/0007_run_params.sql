-- Entrées validées d'une tâche (JSON, jamais de secret) : retrouvées avec les traces et le rapport de l'exécution.
ALTER TABLE runs ADD COLUMN params_json TEXT;
