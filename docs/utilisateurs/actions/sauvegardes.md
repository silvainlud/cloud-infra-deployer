# Action `sauvegardes`

Pour ajouter les bases et les fichiers concernés, consultez [Ajouter une sauvegarde](../configuration/sauvegarde.md).

La [GitHub Action `sauvegardes`](../../../actions/sauvegardes/action.yml) vérifie puis synchronise la configuration des sauvegardes vers Databasus et Healthchecks.io.

## Utilisation normale

```yaml
permissions:
  id-token: write
  contents: read

steps:
  - uses: actions/checkout@v4
  - uses: silvainlud/cloud-infra-deployer/actions/sauvegardes@v2
    with:
      jobs: src/data2/backups/jobs.yaml
      depot: .
      appliquer: true
      supprimer_orphelins: false
```

## Première exécution

Avant toute écriture, faites une simulation :

```yaml
appliquer: false
```

La simulation ne modifie ni Databasus ni Healthchecks.io. Vérifiez le résumé avant de relancer avec `appliquer: true`.

## Paramètres

| Paramètre | Défaut | Description |
|---|---|---|
| `jobs` | `src/data2/backups/jobs.yaml` | Fichier de configuration relatif au dépôt appelant. |
| `depot` | `.` | Racine du dépôt cloud-infra contenant `src/`. |
| `appliquer` | `false` | Active les écritures ; `false` conserve une simulation. |
| `supprimer_orphelins` | `false` | Supprime les checks Healthchecks portant la marque cloud-infra et absents du fichier. |
| `delai` | `900` | Durée maximale en secondes. |
| `nom-artefact` | `sauvegardes-sync-resume` | Nom de l'artefact du résumé. |

## Résultat

L'action fournit :

- `id` : identifiant de l'opération ;
- `summary-dir` : dossier contenant le résumé Markdown et JSON.

La suppression des orphelins ne concerne jamais les ressources Databasus. Activez-la explicitement après revue.
