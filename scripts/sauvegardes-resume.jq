# Résumé Markdown (français) d'une synchronisation de sauvegardes, à partir du JSON produit par sauvegardes-vue.jq. Aucune donnée sensible.
def cell: tostring | gsub("\\|"; "\\|") | gsub("\n"; " ");
def codes($l): $l | map("`\(.)`") | join(", ");
.vue as $v
| $v.entete as $e
| "### \($e.verdict) : synchronisation des sauvegardes" + (if .operation then " `\(.operation)`" else "" end),
  "",
  ([ "**Mode** : \($e.mode)",
     (if $e.jobs_total > 0 then "**Jobs** : \($e.jobs_ok)/\($e.jobs_total) ✅" + (if $e.jobs_echec > 0 then " · \($e.jobs_echec) ❌" else "" end) else empty end),
     (if $e.duree then "**Durée** : \($e.duree)" else empty end) ] | join(" · ")),
  "",
  ([ (if $e.commit != "" then "commit `\($e.commit)`" else empty end),
     (if ($e.run_url // "") != "" then "[exécution](\($e.run_url))" else empty end),
     (if ($e.workflow // "") != "" then $e.workflow else empty end),
     (if $e.version_databasus then "Databasus \($e.version_databasus)" else empty end),
     (if ($e.run_deployer_url // "") != "" then "[run deployer \($e.operation)](\($e.run_deployer_url))" elif $e.operation then "run deployer `\($e.operation)` (à chercher dans les logs de la gateway)" else empty end) ] | join(" · ")),
  # --- À traiter
  (if ($v.a_traiter | length) > 0 or ($v.avertissements | length) > 0 then
     "", "## 🛠️ À traiter",
     ($v.a_traiter[] | "", "#### ❌ \(.titre)" + (if (.elements | length) > 0 then " — \(.elements | length) élément(s)" else "" end),
        (if (.elements | length) > 0 then "- Concerné : \(codes(.elements))" else empty end),
        "- **Que faire** : \(.conseil)",
        (if .exemple != "" then "- Message : `\(.exemple | gsub("`"; "'"))`" else empty end),
        (if $e.operation then "- Logs de la gateway : run deployer `\($e.operation)`" else empty end)),
     ($v.avertissements[] | "", "#### ⚠️ \(.titre) — \(.resume)", (if .detail != "" then "- \(.detail)" else empty end))
   else empty end),
  # --- Par namespace
  (if ($v.par_namespace | length) > 0 then
     "", "## 📦 Jobs par namespace",
     ($v.par_namespace[] | . as $n
        | "", "### \($n.statut) \($n.nom)",
          (if ($n.jobs | length) > 0 then "Workspace Databasus « \($n.workspace) » · " else "" end) + "projet Healthchecks " + (if $n.lien != "" then "[\($n.projet_healthchecks)](\($n.lien))" else "« \($n.projet_healthchecks) »" end) + " · stockage \(codes([$n.jobs[].stockage, $n.fichiers[].stockage] | unique))",
          (if ($n.jobs | length) > 0 then
            "",
            "| Job | Source · accès | Base | Planning (Paris) | Rétention | Databasus | Healthchecks | |",
            "|---|---|---|---|---|---|---|---|",
            ($n.jobs[] | "| `\(.cle)` | \(.source | cell) · \(.via | cell) | \(.moteur | cell) | \(.planning | cell) | \(.retention) | \(.databasus) | \(.healthchecks) | \(.resultat) |")
          else empty end),
          (if ($n.fichiers | length) > 0 then
            "",
            "**Fichiers (Zerobyte)**",
            "",
            "| Job | Sources · machine | Planning (fuseau du conteneur) | Rétention | Zerobyte | Healthchecks | |",
            "|---|---|---|---|---|---|---|",
            ($n.fichiers[] | "| `\(.cle)` | \(.sources | map("`" + . + "`") | join(", ") | cell) · \(.machine) | \(.planning | cell) | \(.retention) | \(.zerobyte) | \(.healthchecks) | \(.resultat) |")
          else empty end))
   else empty end),
  # --- Changements
  (if ($v.changements.groupes | length) > 0 or $v.changements.inchanges > 0 then
     "", (if $e.mode | startswith("🧪") then "## 🔎 Ce qui SERAIT fait" else "## 🔄 Ce qui a changé" end),
     ($v.changements.groupes[] | "", "**\(.action) : \(.n)**",
        (.elements[] | "- \(.type) `\(.cle)`" + (if (.namespace // "") != "" then " (\(.namespace))" else "" end) + (if .detail != "" then " : \(.detail)" else "" end))),
     (if $v.changements.inchanges > 0 then "", "⏭️ **Inchangés : \($v.changements.inchanges)**" else empty end)
   else empty end),
  # --- Notes
  (if ($v.notes | length) > 0 then "", "## ℹ️ À savoir", ($v.notes[] | "- **\(.titre)** — \(.resume) : \(codes(.jobs)). \(.detail).") else empty end),
  (if $v.identifiants_coolify.jobs > 0 then
     (if ($v.notes | length) > 0 then empty else "", "## ℹ️ À savoir" end), "- 🔑 Identifiants lus dans Coolify : \($v.identifiants_coolify.jobs) job(s), \($v.identifiants_coolify.ressources | length) ressource(s) (aucune valeur affichée)" else empty end),
  # --- Infrastructure repliable
  (if ($v.infrastructure.namespaces | length) > 0 then
     "", "<details><summary>🏗️ Infrastructure (namespaces, stockage, passerelles)</summary>", "",
     "| Namespace | Workspace Databasus | Projet Healthchecks |", "|---|---|---|",
     ($v.infrastructure.namespaces[] | "| `\(.cle)` | \((.workspace // .nom // .cle) | cell) | \((.projet_healthchecks // "") | cell) |"),
     (if ($v.infrastructure.stockages | length) > 0 then "", "| Stockage | Endpoint | Bucket | Style |", "|---|---|---|---|",
        ($v.infrastructure.stockages[] | "| `\(.cle)` | \(.endpoint) | \(.bucket) | \(if .path_style then "path" else "virtual-hosted" end) |") else empty end),
     (if ($v.infrastructure.passerelles | length) > 0 then "", "| Passerelle | Nœud (IP tailnet) | Redirections |", "|---|---|---|",
        ($v.infrastructure.passerelles[] | "| `\(.cle)` | \(.hote) | \([.redirections[]? | ":\(.port) → \(.cible) (\(.job))"] | join(" ; ")) |") else empty end),
     (if ($v.identifiants_coolify.detail | length) > 0 then "", "Origine des identifiants :", ($v.identifiants_coolify.detail[] | "- `\(.job)` ← \(.origine)") else empty end),
     "", "</details>"
   else empty end)
