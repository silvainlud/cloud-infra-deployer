# Action `traefik`

La [GitHub Action `traefik`](../../../actions/traefik/action.yml) envoie à la gateway les fichiers de configuration dynamique Traefik d'un dossier.

## Exemple

```yaml
permissions:
  id-token: write
  contents: read

steps:
  - uses: actions/checkout@v4

  - uses: silvainlud/cloud-infra-deployer/actions/traefik@v2
    with:
      dossier: traefik/dynamic
      cibles: project,infra
```

## Contenu accepté

Le dossier ne doit contenir aucun sous-dossier. Les fichiers attendus sont généralement au format `.yml`, `.yaml` ou `.crt`.

## Paramètres

| Paramètre | Défaut | Description |
|---|---|---|
| `dossier` | obligatoire | Dossier contenant les fichiers à synchroniser. |
| `cibles` | toutes | Serveurs séparés par des virgules. |
| `delai` | `600` | Durée maximale en secondes. |
| `nom-artefact` | `traefik-sync-resume` | Nom de l'artefact du résumé. |

## Résultat

L'action fournit :

- `id` : identifiant de l'opération ;
- `summary-dir` : dossier contenant `traefik-sync-summary.md` et `traefik-sync-summary.json`.

Une opération en cours peut provoquer un conflit HTTP `409`. L'action réessaie une synchronisation déjà bloquée selon sa logique interne.
