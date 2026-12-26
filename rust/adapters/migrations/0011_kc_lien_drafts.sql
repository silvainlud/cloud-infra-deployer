-- Brouillon des liens client Keycloak -> ressource (keycloak.yaml de la stack), proposé en une pull request `liens-keycloak/…`.
-- Même forme que `coolify_link_drafts` : un brouillon par fichier du dépôt ; `stacks` porte les « realm/client_id » ajoutés.
-- Aucun secret.
CREATE TABLE kc_lien_drafts (
    fichier      TEXT PRIMARY KEY,
    stacks       TEXT NOT NULL,
    base         TEXT,
    content      TEXT NOT NULL,
    explications TEXT NOT NULL,
    decided_by   TEXT NOT NULL,
    decided_at   TEXT NOT NULL,
    pr_url       TEXT
) STRICT;
