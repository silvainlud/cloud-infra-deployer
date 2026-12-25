-- Brouillon de la page « .coolify.yaml » du menu Conformité : une correction acceptée par fichier, en attente de pull request.
-- `base` est le texte du fichier au moment de la décision (NULL : fichier à créer) ; si le dépôt a changé depuis, le brouillon est obsolète.
-- `stacks` et `explications` sont des listes séparées par des sauts de ligne.
CREATE TABLE coolify_link_drafts (
    fichier      TEXT PRIMARY KEY,
    stacks       TEXT NOT NULL,
    base         TEXT,
    content      TEXT NOT NULL,
    explications TEXT NOT NULL,
    decided_by   TEXT NOT NULL,
    decided_at   TEXT NOT NULL,
    pr_url       TEXT
) STRICT;
