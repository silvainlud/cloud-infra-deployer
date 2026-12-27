# Action `traefik-proxy`

La [GitHub Action `traefik-proxy`](../../../actions/traefik-proxy/action.yml) met à jour les compose du proxy Traefik sur les serveurs ciblés.

## Attention

Cette opération peut interrompre brièvement Traefik. Lancez-la manuellement, dans une fenêtre maintenue, et demandez une relecture obligatoire lorsque plusieurs personnes sont concernées.

## Exemple

```yaml
permissions:
  id-token: write
  contents: read

steps:
  - uses: actions/checkout@v4

  - uses: silvainlud/cloud-infra-deployer/actions/traefik-proxy@v2
    with:
      dossier: traefik/proxy
      cibles: project
```

## Fichiers attendus

Chaque serveur doit avoir un fichier nommé `<cible>.compose.yaml` dans le dossier fourni.

## Paramètres

| Paramètre | Défaut | Description |
|---|---|---|
| `dossier` | obligatoire | Dossier contenant les compose. |
| `cibles` | tous les fichiers du dossier | Serveurs séparés par des virgules. |
| `delai` | `1800` | Durée maximale en secondes. |
| `nom-artefact` | `traefik-proxy-resume` | Nom de l'artefact du résumé. |

## Comportement

L'action demande à la gateway de :

- sauvegarder la configuration actuelle ;
- l'écrire via l'API autorisée ;
- redémarrer le service concerné ;
- vérifier son état ;
- restaurer automatiquement la configuration précédente en cas d'échec.

Consultez `summary-dir` pour obtenir les fichiers Markdown et JSON détaillant le résultat.
