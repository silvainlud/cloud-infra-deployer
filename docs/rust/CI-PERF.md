# Performances de la CI et de la release

Étude du 26/12/2026, faite sur les durées réelles des derniers runs (API publique de GitHub, dépôt public) et sur des compilations
locales. Ce qui n'est pas vérifiable sans exécuter les workflows sur GitHub est marqué **[à vérifier]**.

## 1. Où part le temps (mesuré)

Runs récents sur `main` (durées des jobs, runner `ubuntu-latest`, 4 vCPU) :

| Job | Durée | Remarque |
|---|---|---|
| `Publier une version` / `tests` (go vet, go test, bats, shellcheck) | 56 s | doublon de `go` et `scripts` de ci.yml |
| `publier` (image Go + writer Go, tag, release) | 52–60 s | Go : ~20 s de build |
| `publier-rs` deployer | 105 s (cache chaud), **220–245 s** (cache froid) | dont ~25 s de `setup-buildx` parfois |
| `publier-rs` writer | 105–139 s chaud, **275–300 s** froid | compile deux fois les mêmes dépendances (rusqlite, rustls, reqwest...) que deployer, en musl |
| `redeployer` | 5–94 s | attend tout |
| CI : `image-rs` (deployer / writer) | 97–244 s / 132–144 s | **même build que la release, refait à chaque push sur main** |
| CI : `rust` (clippy + test) | 46–93 s | pas le goulot |
| CI : `web`, `go`, `scripts`, `action` | 8–40 s | pas le goulot |

Chemin critique d'une release avant : `preparer` (4 s) → `tests` (56 s) → `publier-rs` (105 à 300 s) → `redeployer`, soit **~3 min 10 s si le
cache est chaud, ~6 min s'il est froid**. Le cache de couches GitHub (`type=gha`, `mode=max`) est froid assez souvent : toute modification
de `Cargo.toml`/`Cargo.lock` change `recipe.json` et recompile toutes les dépendances, et l'import/export des couches (nœud, cargo-chef,
`target/`) coûte lui-même plusieurs dizaines de secondes. Deux workflows (CI et release) écrivent en plus le même scope en parallèle.

Compilation locale (4 cœurs, `-j4`, machine plus rapide qu'un runner, donc à lire en proportion) :

| Cas | Durée |
|---|---|
| deployer-web, tout à froid (dépendances comprises) | 105 s (6 min de CPU) |
| code modifié dans la crate `web` seule | 16 s |
| code modifié dans `domain` (recompile les 4 crates) | 51 s |
| idem avec `opt-level = 1` sur nos 4 crates | 27 s |

Donc : les dépendances sont le gros du froid (~2 min ici, ~4 min sur runner), nos propres crates ~20 à 50 s par commit.
Les autres parties (front Vite : 10–13 s, tests Go, bats) ne comptent pas.

## 2. Ce qui est implémenté

1. **Compilation sur le runner, plus dans Docker** (`.github/actions/build-rs`, `deploy/Dockerfile.prebuilt`, `deploy/Dockerfile.writer.prebuilt`).
   Le binaire est construit avec `Swatinem/rust-cache` (restauration du `target/` en quelques secondes, aucune couche à importer ni à
   exporter), puis copié dans une image qui n'est plus qu'un `COPY` (quelques secondes). Le front est construit sur le runner aussi
   (`setup-node` avec cache npm). Le writer reste un binaire musl statique dans `scratch` (cible musl installée sur le runner), le deployer
   reste glibc.
   - Conséquence : la base d'exécution du deployer passe de `debian:bookworm-slim` à **`debian:trixie-slim`** (glibc 2.41 ≥ 2.39 du runner
     `ubuntu-24.04`, épinglé pour cette raison). Un contrôle `ldd` dans la CI et la release échoue si une bibliothèque ou une version de
     glibc manque.
   - `deploy/Dockerfile` et `deploy/Dockerfile.writer` (cargo-chef, tout dans Docker) sont conservés : ils servent aux builds locaux
     (`make docker`) et de repli.
2. **`publier-rs` ne dépend plus de `tests`** : il ne dépend que de `preparer`. Il ne publie que sous les noms `*-rs` et `redeployer`
   attend toujours `tests` (via `publier`), donc un test qui échoue empêche toujours le redéploiement de la passerelle. Les 56 s de tests
   se recouvrent avec la construction des images au lieu de s'ajouter.
3. **CI : `image-go` et `image-rs` seulement sur pull request.** Sur `main`, la release reconstruit les mêmes images : les faire deux fois
   doublait le temps de CPU et la pression sur le cache. Les PR lisent le cache cargo écrit par la release (`save-if` : seul `main` écrit).
4. **CI sur `main` : `paths-ignore` pour la documentation** (`**.md`, ...), comme release.yml. Un commit de docs ne lançait pas la release
   mais lançait toute la CI (3 min). Non appliqué aux PR pour ne pas bloquer d'éventuels contrôles obligatoires.
5. **`opt-level = 1` pour nos 4 crates + le writer en release** (`rust/Cargo.toml`) : compilation de notre code divisée par ~2 (51 s → 27 s
   mesurés). Les dépendances (axum, tokio, rustls, rusqlite) gardent `opt-level = 3`. Service de plan de contrôle : le débit du code
   applicatif n'est pas un enjeu. Facile à retirer si besoin.

### Gains attendus **[à vérifier sur GitHub]**

| Cas | Avant | Après (estimation) |
|---|---|---|
| Release, cache chaud (commit qui touche seulement le code) | ~3 min 10 s | ~2 min (chemin = `tests` 56 s + `publier` 58 s en parallèle d'images Rust ~1 min à 1 min 30) |
| Release, cache froid (dépendances changées) | ~6 min | ~4–5 min : les dépendances se compilent toujours, mais une fois par cible au lieu d'une fois par couche avec cache à exporter ; le plancher est le CPU d'un runner 4 vCPU |
| CI d'un push sur `main` | ~2 min 30 à 4 min 30 | ~1 min 30 (plus d'images) ; 0 pour un commit de docs |
| CI d'une PR | idem | `image-rs` ~1 min si le cache est chaud |

Ce sont des estimations tirées des mesures ci-dessus, pas des mesures de la nouvelle chaîne : le premier run sur `main` sera froid (cache
`image-*` absent), les suivants donneront les vrais chiffres.

## 3. Leviers non retenus (et pourquoi)

| Levier | Gain | Décision |
|---|---|---|
| **Runners plus gros** (4 → 8/16 vCPU) | froid ÷ ~2 | Payant (minutes facturées, runners « larger » réservés aux plans Team/Enterprise). À activer si le froid reste gênant : changer `runs-on` des jobs de build. |
| **Runner ARM natif** (`ubuntu-24.04-arm`) | pas de gain en soi | Utile seulement si on publie une image arm64 ; construire en natif sur ARM évite QEMU (sinon 5 à 10× plus lent). Aujourd'hui seule amd64 est publiée : sans objet. |
| **sccache** (cache de compilation partagé) | froid : gain sur les dépendances inchangées | `rust-cache` couvre déjà le cas chaud ; sccache aide surtout quand le cache `target/` est invalidé en entier (changement de version de rustc). Gain faible pour un ajout de complexité. |
| **Linker mold/lld** | 2–5 s | Les binaires sont petits (liaison ~2 s) : négligeable. |
| **LTO / `codegen-units`** | — | Resteraient en perte : déjà désactivés, voir le commentaire du `Cargo.toml`. |
| **cargo-nextest** | ~10 s sur `cargo test` (21–50 s) | `cargo test` n'est pas sur le chemin critique de la release ; à ajouter si les tests grossissent. |
| **Un seul jeu de dépendances pour deployer et writer** (writer en glibc, ou deployer en musl) | froid ~−40 % | Le writer est en musl pour tenir dans `scratch` ; passer le deployer en musl ferait partager une seule compilation (et un seul job), mais change l'allocateur et le résolveur DNS du service en production. **Choix à faire (voir §4).** |
| **Retirer `tests` du chemin de `publier`** | ~−56 s | Le Go est le chemin du redéploiement de la passerelle : on garde la porte. |
| **Le front en artefact partagé** | ~10 s | Le front se construit en 10–13 s ; hors sujet. |
| **Annulation / concurrence** | — | Déjà en place dans ci.yml ; release.yml sérialise volontairement (`cancel-in-progress: false`), la logique de version l'exige. |

## 4. Choix qui restent à faire

1. **Runners plus gros** : payant, à décider si le froid (~4 min) pèse encore après ce changement.
2. **Deployer en musl** (une seule compilation pour les deux images, ~1–2 min de moins à froid) contre rester en glibc : demande de valider le
   comportement DNS et la performance de l'allocateur sur la vraie gateway avant bascule.
3. **Rétablir le gabarit de dépendances** : si une mise à jour de `rust-cache` ou du cache GitHub (10 Go par dépôt) pose problème, l'ancien
   chemin cargo-chef est toujours disponible (`deploy/Dockerfile*`).
4. **Release parallèle à CI** : aujourd'hui `tests` de release.yml refait ce que ci.yml vient de faire sur le même commit. Le supprimer
   (laisser `redeployer` attendre le statut de CI) gagnerait ~1 min mais couple les deux workflows ; non fait.

## 5. Ce qui n'a pas été cassé

Logique de version (`preparer`, tags v2/v3 glissants, `[skip release]`, `workflow_dispatch`), dépendances du job `redeployer` (il attend
toujours `publier` et `publier-rs`), noms et tags des images, `provenance: false`. `actionlint` passe sur l'ensemble.
