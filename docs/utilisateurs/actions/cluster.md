# Action `cluster`

La [GitHub Action `cluster`](../../../actions/cluster/action.yml) prévisualise ou redémarre les membres d'un cluster déclaré dans la configuration du deployer.

## Aperçu

Le mode aperçu ne modifie aucune ressource :

```yaml
permissions:
  id-token: write
  contents: read

steps:
  - uses: actions/checkout@v4
  - uses: silvainlud/cloud-infra-deployer/actions/cluster@v2
    with:
      cluster: keycloak
      apercu: true
```

## Redémarrage confirmé

```yaml
- uses: silvainlud/cloud-infra-deployer/actions/cluster@v2
  with:
    cluster: keycloak
    confirmer: true
    groupes_optionnels: database
```

L'option `confirmer: true` est obligatoire pour lancer l'écriture, sauf en mode aperçu.

## Paramètres

| Paramètre | Défaut | Description |
|---|---|---|
| `cluster` | obligatoire | Nom de la définition du cluster. |
| `groupes_optionnels` | aucun | Groupes supplémentaires séparés par virgule ou retour à la ligne. |
| `confirmer` | `false` | Autorise explicitement le redémarrage. |
| `apercu` | `false` | Affiche le plan sans écrire. |
| `delai` | `7200` | Durée maximale en secondes. |
| `nom-artefact` | `cluster-resume` | Nom de l'artefact du résumé. |

## Sécurité

Le workflow doit être déclaré dans la configuration du cluster. L'authentification vérifie notamment le dépôt, la référence, l'environnement et le workflow exact appelant.

Une écriture nécessite aussi que le mode d'écriture du cluster soit activé sur le deployer.
