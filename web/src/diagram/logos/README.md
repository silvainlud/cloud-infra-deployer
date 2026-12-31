# Logos embarqués

Sous-ensemble de [dashboard-icons](https://github.com/homarr-labs/dashboard-icons) (licence Apache 2.0, voir `LICENSE`),
copié ici : ils restent prioritaires et fonctionnent hors ligne. Les marques et logos restent la propriété de leurs détenteurs.

Le nom du fichier (sans extension) est la clé ; les correspondances nom de stack ou de conteneur → logo
sont dans `../logos.ts`. Pour en ajouter un : déposer le fichier ici puis l'associer dans `logos.ts`.

Exceptions : `zerobyte.svg` vient de [selfh.st/icons](https://selfh.st/icons/) (même principe : propriété de son détenteur).

## Repli : CDN selfh.st/icons

Quand aucun logo embarqué ne correspond (diagramme, sauvegardes, stacks), l'interface essaie
`https://cdn.jsdelivr.net/gh/selfhst/icons@main/svg/<nom>.svg` (dépôt [selfhst/icons](https://github.com/selfhst/icons) via jsDelivr),
nom par nom (`web/src/components/AppLogo.tsx`), puis retombe sur l'icône générique. L'échec est silencieux (hors ligne, 404, CSP).
Le déployeur ne pose aucune CSP ; si Caddy en ajoute une, `img-src` doit autoriser `cdn.jsdelivr.net`.
