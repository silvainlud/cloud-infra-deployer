-- Une seule pipeline de déploiement : `deploiement-application` (page Applications) est fusionnée dans `deploiement` (workflows GitHub).
-- L'historique et les points de reprise existants passent sous le nouveau nom ; le déclencheur (`manual` ou `github`) les distingue toujours.
UPDATE runs SET pipeline = 'deploiement' WHERE pipeline = 'deploiement-application';
