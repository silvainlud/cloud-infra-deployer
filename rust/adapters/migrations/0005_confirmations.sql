-- Brouillon de l'onglet « Confirmations » : une décision par élément « à confirmer » de cloud-infra.
-- `item_id` dérive du texte concerné (pas du numéro de ligne) ; `pr_url` est renseigné quand la pull request qui la porte est créée.
CREATE TABLE confirmation_decisions (
    item_id    TEXT PRIMARY KEY,
    file       TEXT NOT NULL,
    decision   TEXT NOT NULL CHECK (decision IN ('confirme', 'infirme')),
    decided_by TEXT NOT NULL,
    decided_at TEXT NOT NULL,
    pr_url     TEXT
) STRICT;
