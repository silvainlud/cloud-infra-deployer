# Migrer les workflows des dépôts enfants (`@v1` → `actions/<nom>@v3`)

Public : les dépôts qui appellent encore `silvainlud/cloud-infra-deployer@v1` ou `silvainlud/cloud-infra-deployer/crons@v1` (riftbound-api, riftbound-front, riftbound-batch, riftbound-mcp…). Ce document ne modifie aucun dépôt enfant ; le script optionnel (`scripts/migrer-workflows.sh`) est en simulation par défaut.

## 1. La nouvelle référence

L'action racine (`action.yml`) n'existe plus depuis la v2 : toutes les actions sont sous `actions/<nom>/`. Les tags `v1.*` existent toujours et `@v1` résout encore l'ancien code, mais il ne reçoit plus aucune correction et vise l'ancien contrat du proxy Go.

| Avant (v1) | Après |
|---|---|
| `silvainlud/cloud-infra-deployer@v1` | `silvainlud/cloud-infra-deployer/actions/deployer@v3` |
| `silvainlud/cloud-infra-deployer/crons@v1` | `silvainlud/cloud-infra-deployer/actions/crons@v3` |
| `silvainlud/cloud-infra-deployer/sauvegardes@v1` | `silvainlud/cloud-infra-deployer/actions/sauvegardes@v3` |
| `silvainlud/cloud-infra-deployer/traefik@v1` | `silvainlud/cloud-infra-deployer/actions/traefik@v3` |
| `silvainlud/cloud-infra-deployer/traefik-proxy@v1` | `silvainlud/cloud-infra-deployer/actions/traefik-proxy@v3` |

Tags (vérifiés sur `origin`) : `v1` = v1.1.23 (ancien), `v2` = nouveaux chemins **et ancien contrat `/v1/*`** (proxy Go), `v3` glissant = dernière 3.x (3.4.0 aujourd'hui), contrat `/api/tasks` (service Rust). `@v3` suit les 3.x ; épingler un tag exact (`@v3.4.0`) ou un SHA si on veut figer. cloud-infra utilise déjà `@v3` (`sync-traefik`, `sync-proxy`, `sync-sauvegardes`).

**`@v1` reste-t-il valable ?** Le tag oui, l'usage non : voir §4 (la valeur par défaut de `url_proxy` de v1 vise `https://deploy.project.silvain.eu`, domaine qui sert désormais l'interface derrière Keycloak, pas l'API GitHub).

## 2. Entrées : v1 → v3

Aucune entrée n'est renommée ni supprimée, aucune n'est ajoutée : `ressource`, `valeur`, `environnement`, `url_environnement`, `rollback`, `commenter`, `delai`, `healthcheck*` (`healthcheck`, `_url`, `_jsonpath`, `_code`, `_attendu`, `_operateur`, `_delai`, `_essais`, `_intervalle`), `tolerer_coupure`, `github_token`, `audience` ; pour `crons` : `fichier`, `ressource`, `appliquer`, `supprimer_orphelins`, `pr`, `nom-artefact`, `delai` ; `sauvegardes` : `jobs`, `depot`, `appliquer`, `supprimer_orphelins`, `nom-artefact` ; `traefik*` : `dossier`, `cibles`, `nom-artefact`. Les sorties sont identiques. Seul changement de valeur :

| Entrée | v1 (défaut) | v3 (défaut) |
|---|---|---|
| `url_proxy` | `https://deploy.project.silvain.eu` | `https://api.deploy.project.silvain.eu` |

Côté autorisation, **rien à changer** dans `config/ressources.yaml` pour la migration elle-même : l'alias `ressource`, l'`environnement` (claim OIDC `environment`, ex. `production`), l'audience `deploy-gateway` et les permissions du job restent les mêmes :

| Action | `permissions` du job |
|---|---|
| `deployer`, `sauvegardes`, `traefik`, `traefik-proxy` | `id-token: write` ; `deployer` ajoute `deployments: write, contents: read` (et `pull-requests: write` avec `commenter: true`) |
| `crons` | `id-token: write, deployments: write, contents: write, pull-requests: write` si `appliquer: true` et `pr: true` ; l'étape suppose un `actions/checkout` avant |

À vérifier dans `ressources.yaml` : `depots` doit être le nom **réel** du dépôt tel que GitHub le met dans le claim `repository` (aujourd'hui `silvainlud/riftbound-tracker-api`, `…-react`, `…-batch` et `Silvain-EU-Riftbound-Tracker/riftbound-tracker-mcp`). Si un dépôt a été transféré dans l'organisation `Silvain-EU-Riftbound-Tracker`, la liste doit suivre, sinon 403 quel que soit le tag. Le workflow `riftbound-batch` est aussi limité par `crons.workflows: [.github/workflows/ci.yml@refs/heads/main]`.

**Déploiement : une seule pipeline.** `deploiement` sert à la fois l'action `deployer` et la page Applications ; l'ancienne `deploiement-application` (page Applications) a disparu. Aucun changement pour les workflows enfants : l'action, ses entrées, ses sorties et le chemin `POST /api/tasks` (`"pipeline": "deploiement"`) sont inchangés. Seuls les scripts qui interrogeaient `GET /api/tasks?pipeline=deploiement-application` doivent filtrer sur `pipeline=deploiement` (l'historique existant est rattaché à `deploiement` par la migration SQLite 9 ; `origine=github` ou `origine=manual` sépare les deux sources). Le champ `statut` du résultat d'un déploiement lancé depuis l'interface prend les valeurs françaises de la pipeline GitHub (`termine`, `echec`…).

Pipelines appelées par chaque action (visibles dans l'interface, onglet Pipelines) : `deployer` → `deploiement` (et `deploiement-retour-arriere` pour le rollback), `crons` → `crons-synchronisation`, `sauvegardes` → `sauvegardes-synchronisation`, `traefik` → `traefik-synchronisation`, `traefik-proxy` → `traefik-proxy`.

## 3. Avant / après (dépôt enfant type)

Avant :

```yaml
jobs:
  deployer:
    runs-on: ubuntu-latest
    environment: production
    permissions: { id-token: write, deployments: write, contents: read }
    steps:
      - uses: silvainlud/cloud-infra-deployer@v1
        with:
          ressource: riftbound-api
          valeur: ${{ needs.build.outputs.tag }}
          environnement: production
          healthcheck: true
          healthcheck_url: https://api.example.org/version
          healthcheck_jsonpath: $.version
```

Après (seule la ligne `uses:` change) :

```yaml
      - uses: silvainlud/cloud-infra-deployer/actions/deployer@v3
        with:
          ressource: riftbound-api
          # …identique
```

Crons (riftbound-batch), avant `silvainlud/cloud-infra-deployer/crons@v1`, après :

```yaml
permissions: { id-token: write, deployments: write, contents: write, pull-requests: write }
steps:
  - uses: actions/checkout@v4
  - uses: silvainlud/cloud-infra-deployer/actions/crons@v3
    with: { appliquer: true }        # pipeline crons-synchronisation ; sans appliquer : simulation
  - run: ./build-image.sh
  - uses: silvainlud/cloud-infra-deployer/actions/deployer@v3
```

Si un `with:` fixe `url_proxy:` à l'ancien domaine, le **supprimer** (le défaut convient) ou le mettre à `https://api.deploy.project.silvain.eu`.

## 4. Ordre sûr de bascule

Contraintes, lues dans le code :

- **v2** appelle `/v1/*` (proxy Go) ; **v3** appelle `POST /api/tasks` (service Rust). Le proxy Go ne sert pas `/api/tasks`, le service Rust ne sert plus `/v1/*` : une version de l'action ne marche que contre « son » proxy (`docs/rust/BASCULE.md`, « Contrat des actions »).
- La production tourne encore sur le proxy Go tant que la bascule de `BASCULE.md` §2 n'est pas faite.
- Les défauts de `url_proxy` ont changé (v1/v2 : `deploy.project…`, v3 : `api.deploy.project…`). D'après le README de `project/deployer` (cloud-infra), le conteneur Go sert aujourd'hui `api.deploy.project.silvain.eu` et `deploy.project.silvain.eu` est l'interface : un workflow qui garde le défaut de v1/v2 vise donc déjà le mauvais hôte. **À vérifier avant de commencer** (aucune authentification requise ; 401 `jeton_invalide` = l'API, `non_authentifie` = l'interface) :

```bash
curl -si -H 'Authorization: Bearer x' -X POST https://api.deploy.project.silvain.eu/v1/deployments | head -1   # Go : 401/403 ; Rust : 404
curl -si -H 'Authorization: Bearer x' -X POST https://api.deploy.project.silvain.eu/api/tasks | head -1        # Rust : 401 ; Go : 404
```

Séquence recommandée, en deux étapes indépendantes :

1. **Maintenant, sans attendre la bascule : `@v1` → `actions/<nom>@v2`**, avec `url_proxy: https://api.deploy.project.silvain.eu` posé explicitement tant que le Go sert ce domaine (les chemins changent, le contrat reste celui du Go). Si le Go ne sert que `deploy.project.silvain.eu`, ne rien poser (défaut v2). Une PR par dépôt, déployer un tag de test, relire le Deployment GitHub. `scripts/migrer-workflows.sh --vers v2` fait la réécriture des `uses:` ; l'ajout de `url_proxy` reste manuel.
2. **Pendant la bascule** (`BASCULE.md` §2, fenêtre calme, aucun déploiement en cours) : dès que `GET https://api.deploy.project.silvain.eu/healthz` répond avec la version Rust et qu'un `POST /api/tasks` sans jeton renvoie 401, passer les dépôts de `@v2` à `@v3` (supprimer le `url_proxy` explicite). Préparer les PR à l'avance sans les fusionner, les fusionner juste après la validation de la bascule. Un déploiement lancé entre la bascule du proxy et la fusion de la PR échoue (404 sur `/v1/…`) : le relancer après la fusion. En cas de **retour arrière** du proxy vers le Go, repasser les dépôts en `@v2` (`git revert` de la PR).
3. Sauter directement de `@v1` à `@v3` ne vaut que si l'étape 1 est inutile (aucun déploiement entre-temps) ; la fusion doit alors suivre la bascule immédiatement.

cloud-infra est déjà en `@v3` (ses workflows de synchronisation attendent donc le service Rust) et `sync-sauvegardes.yml` fait un `checkout` du dépôt de l'action sur `ref: v3` pour lancer `valider-sauvegardes` depuis `legacy-go/` : cela disparaîtra avec `BASCULE.md` §4.

## 5. Comment l'action trouve le proxy

`url_proxy` (HTTPS obligatoire, `localhost` toléré pour les tests) est lue **telle quelle** par chaque script (`scripts/deployer.sh`, `crons-sync.sh`, `sauvegardes-sync.sh`, `traefik-sync.sh`, `traefik-proxy.sh`) : jeton OIDC demandé à GitHub pour l'`audience` (`deploy-gateway`), puis `POST <url_proxy>/api/tasks` et `GET <url_proxy>/api/tasks/<id>/result`. Il n'y a ni découverte automatique ni lecture de `ressources.yaml` côté action : seul le défaut de l'entrée (`actions/*/action.yml`) fait foi, d'où le besoin de poser `url_proxy` si on veut un autre hôte ou rester sur un ancien proxy pendant l'étape 1.

## 6. Script optionnel

```bash
# Simulation (diff, avertissements ; n'écrit rien)
scripts/migrer-workflows.sh --vers v2 ../riftbound-api ../riftbound-front ../riftbound-batch ../riftbound-mcp
# Application, puis relecture
scripts/migrer-workflows.sh --vers v2 --appliquer ../riftbound-api && git -C ../riftbound-api diff
```

Il ne réécrit que les lignes `uses: silvainlud/cloud-infra-deployer…@v<N>` (tags de version, pas les SHA), accepte aussi `@v2` → `@v3` avec `--vers v3`, ne commit ni ne pousse rien, et signale sans les toucher : `url_proxy` explicite, références épinglées par SHA, checkout du dépôt de l'action. Variante `gh` (à adapter, non exécutée) pour une PR par dépôt :

```bash
for r in silvainlud/riftbound-tracker-api silvainlud/riftbound-tracker-react silvainlud/riftbound-tracker-batch Silvain-EU-Riftbound-Tracker/riftbound-tracker-mcp; do
  d="$(mktemp -d)"; gh repo clone "$r" "$d" -- -q
  scripts/migrer-workflows.sh --vers v2 --appliquer "$d"
  git -C "$d" diff --quiet || {
    git -C "$d" switch -c chore/cloud-infra-deployer-v2 &&
    git -C "$d" commit -qam "ci: actions cloud-infra-deployer en actions/<nom>@v2" &&
    git -C "$d" push -u origin HEAD && gh pr create --repo "$r" --fill --head chore/cloud-infra-deployer-v2
  }
done
```

## 7. Liste de contrôle par dépôt

- [ ] `uses:` migrés (script ou à la main), plus aucune occurrence de `cloud-infra-deployer@v1` ni `cloud-infra-deployer/<nom>@v1` (`grep -rn 'cloud-infra-deployer' .github`).
- [ ] `url_proxy` : absent (v3) ou `https://api.deploy.project.silvain.eu`.
- [ ] `permissions` et `environment:` inchangés ; `depots` de `ressources.yaml` = nom réel du dépôt.
- [ ] Un déploiement de test réussi (Deployment GitHub, rapport, healthcheck) avant de fusionner en production.
