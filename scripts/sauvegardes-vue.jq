# Vue groupée du résultat d'une synchronisation de sauvegardes (JSON), consommée par sauvegardes-resume.jq.
# Entrée : le résumé (état, rapport de la gateway, commit…) ; $plan : le plan envoyé (--slurpfile). Aucune information sensible.

def action: (.action // "");
def cat:
  action as $a
  | if $a == "echec" then "echec"
    elif $a == "inchange" then "inchange"
    elif ($a | contains("simulation")) then "simule"
    elif $a == "cree" then "cree"
    elif $a == "mis_a_jour" then "mis_a_jour"
    elif $a == "orphelin" then "orphelin"
    elif $a == "supprime" then "supprime"
    else "autre" end;
def lab:
  action as $a
  | if $a == "echec" then "❌ échec"
    elif $a == "inchange" then "⏭️ inchangé"
    elif ($a | contains("simulation")) then (if ($a | startswith("cree")) then "📝 à créer" else "📝 à modifier" end)
    elif $a == "cree" then "✅ créé"
    elif $a == "mis_a_jour" then "✅ mis à jour"
    elif $a == "orphelin" then "👻 orphelin"
    elif $a == "supprime" then "🗑️ supprimé"
    else $a end;
def conseil:
  (. // "") as $t
  | if ($t | test("(?i)authentification|AuthenticationFailed|authenticate")) then
      {titre: "Authentification refusée", conseil: "vérifier l'utilisateur et le mot de passe lus dans Coolify, et la base d'authentification (auth_database pour MongoDB)"}
    elif ($t | test("25006|read-only transaction|lecture seule")) then
      {titre: "Base en lecture seule (réplique ?)", conseil: "mettre compte_lecture_seule: utiliser_existant sur ce job"}
    elif ($t | test("(?i)équipe|Application not found|client Coolify|read:sensitive|variable")) then
      {titre: "Lecture des identifiants dans Coolify impossible", conseil: "vérifier l'équipe de la ressource (equipe: INFRA ou PROJECT), son uuid, et que le jeton de cette équipe a read:sensitive"}
    elif ($t | test("(?i)no such host|tailnet|ip_cle|connection refused|i/o timeout|reseau_indisponible")) then
      {titre: "Base injoignable depuis Databasus", conseil: "vérifier l'IP tailnet de la passerelle (ips-tailnet.yaml), la redirection (serve.json) et l'ACL Headscale"}
    elif ($t | test("(?i)delai_depasse|délai")) then
      {titre: "Délai dépassé", conseil: "relancer la synchronisation ; la cause précise est dans les logs de la gateway"}
    else
      {titre: "Échec", conseil: "voir les logs de la gateway"} end;
def duree: if . == null then null elif . < 60 then "\(.) s" else "\(. / 60 | floor) min \(. % 60) s" end;
def ret:
  (.retention // {}) as $r
  | [ (($r.Horaires // $r.horaires // 0) | if . > 0 then "\(.)h" else empty end),
      (($r.Quotidiennes // $r.quotidiennes // 0) | if . > 0 then "\(.)j" else empty end),
      (($r.Hebdomadaires // $r.hebdomadaires // 0) | if . > 0 then "\(.)s" else empty end),
      (($r.Mensuelles // $r.mensuelles // 0) | if . > 0 then "\(.)m" else empty end),
      (($r.Annuelles // $r.annuelles // 0) | if . > 0 then "\(.)a" else empty end) ] | join("/");

. as $S
| ($plan[0] // {}) as $P
| (($S.rapport // {}) ) as $R
| ($R.elements // []) as $E
| ($P.jobs // []) as $jobs
| ([$E[] | select(.type == "base" or .type == "planning" or .type == "check" or .type == "notifier")]) as $E4
| def eltsde($j):
    [ $E[] | select((.type == "base" and .cle == $j.cle) or (.type == "planning" and .cle == $j.cle)
                    or (.type == "check" and .cle == $j.slug) or (.type == "notifier" and .cle == ("ping-" + $j.slug))) ];
  def vuejob:
    . as $j
    | eltsde($j) as $es
    | ($es | map(select(.type == "base")) | first) as $b
    | ($es | map(select(.type == "planning")) | first) as $pl
    | ($es | map(select(.type == "check")) | first) as $ck
    | ($es | map(select(.type == "notifier")) | first) as $no
    | { cle: $j.cle, namespace: $j.namespace, source: $j.source,
        via: (if $j.chemin == "passerelle" then "passerelle \($j.passerelle):\($j.port)" else ($j.chemin // "") end),
        moteur: "\($j.type) · \($j.base)",
        planning: "\($j.cron_local) \($j.fuseau)" + (if $j.cron != $j.cron_local then " (UTC \($j.cron))" else "" end),
        retention: ($j | ret), stockage: $j.stockage,
        databasus: (if $b == null then "—" else ($b | lab) + (if ($pl != null and ($pl | cat) != "inchange" and ($pl | lab) != ($b | lab)) then " · planning " + ($pl | lab) else "" end) end),
        healthchecks: (if $ck == null then "—" else ($ck | lab) + (if ($no != null and ($no | cat) != "inchange" and ($no | lab) != ($ck | lab)) then " · webhook " + ($no | lab) else "" end) end)
                        + (if (($j.canaux // []) | length) > 0 then " · " + ([ ($j.canaux // [])[] | "🔔 \(.type // "email") (" + (if (.id // "") != "" then "\(.id[0:8])…" else "« \(.nom) »" end) + ")" ] | join(", ")) else "" end),
        resultat: (if ($es | length) == 0 then "⚪" elif ($es | map(cat) | index("echec")) != null then "❌" else "✅" end) };
  # jobs `files` (Zerobyte) : une tâche, deux destinations de ping, un volume et un check Healthchecks par job
  def eltsfich($f):
    [ $E[] | select((.type == "tache" and .cle == $f.planning) or (.type == "check" and .cle == $f.slug)
                    or (.type == "destination" and (.cle | startswith("cloud-infra/ping-" + $f.slug + "/"))) or (.type == "volume" and .cle == $f.volume)) ];
  def vuefich:
    . as $f
    | eltsfich($f) as $es
    | ($es | map(select(.type == "tache")) | first) as $ta
    | ($es | map(select(.type == "check")) | first) as $ck
    | ($es | map(select(.type == "destination" and cat != "inchange"))) as $ds
    | ($es | map(select(.type == "volume")) | first) as $vo
    | { cle: $f.cle, nom: $f.nom, namespace: $f.namespace, machine: ($f.machine // "data2"),
        sources: ($f.sources | map(.source)),
        planning: "\($f.cron) \($f.fuseau)", retention: ($f | ret), stockage: $f.stockage, volume: $f.volume,
        zerobyte: (if $ta == null then "—" else ($ta | lab) + (if ($vo != null and ($vo | cat) != "inchange") then " · volume " + ($vo | lab) else "" end) end),
        healthchecks: (if $ck == null then "—" else ($ck | lab) + (if ($ds | length) > 0 then " · pings " + ($ds | map(lab) | unique | join(", ")) else "" end) end)
                        + (if (($f.canaux // []) | length) > 0 then " · " + ([ ($f.canaux // [])[] | "🔔 \(.type // "email") (" + (if (.id // "") != "" then "\(.id[0:8])…" else "« \(.nom) »" end) + ")" ] | join(", ")) else "" end),
        resultat: (if ($es | length) == 0 then "⚪" elif ($es | map(cat) | index("echec")) != null then "❌" else "✅" end) };
  ($jobs | map(vuejob)) as $vjd
| (($P.fichiers // []) | map(vuefich)) as $vf
| ($vjd + $vf) as $vj
| ($vj | map(select(.resultat == "❌")) | length) as $nko
| ($vj | map(select(.resultat == "✅")) | length) as $nok
# --- avertissements groupés par type
| ($R.avertissements // []) as $av
| ([ $av[] | capture("namespace (?<ns>\\S+) : (?<n>[0-9]+) job\\(s\\) sans canal") ]) as $sc
| ( [ (if ($sc | length) > 0 then
        {titre: "Aucun canal d'alerte", resume: "\($sc | map(.n | tonumber) | add) job(s) : les échecs ne seront pas notifiés",
         detail: ($sc | map("\(.ns) : \(.n)") | join(" · "))} else empty end),
      (if ([$av[] | select(contains("orphelin"))] | length) > 0 then
        {titre: "Checks orphelins (marqués par le deployer, absents de jobs.yaml)", resume: "\([$av[] | select(contains("orphelin"))] | length) check(s)",
         detail: ([$av[] | select(contains("orphelin")) | capture("check \"(?<s>[^\"]+)\"").s] | join(", "))} else empty end),
      (if ([$av[] | select(contains("mal rangé") or contains("autre projet"))] | length) > 0 then
        {titre: "Checks dans le mauvais projet Healthchecks", resume: "\([$av[] | select(contains("mal rangé") or contains("autre projet"))] | length) check(s)",
         detail: ([$av[] | select(contains("mal rangé") or contains("autre projet"))] | join(" · "))} else empty end),
      (if ([$av[] | select(contains("RACINE du bucket") or contains("préfixe S3"))] | length) > 0 then
        {titre: "Zerobyte : pas de préfixe S3 (dépôt restic à la racine du bucket)", resume: "\([$av[] | select(contains("RACINE du bucket") or contains("préfixe S3"))] | length) dépôt(s)",
         detail: ([$av[] | select(contains("RACINE du bucket") or contains("préfixe S3"))] | join(" · "))} else empty end),
      ( [ $av[] | select((test("sans canal") or contains("orphelin") or contains("mal rangé") or contains("autre projet") or contains("RACINE du bucket") or contains("préfixe S3")) | not) ] as $autres
        | if ($autres | length) > 0 then {titre: "Autres avertissements", resume: "\($autres | length)", detail: ($autres | join(" · "))} else empty end) ]) as $avg
# --- notes tirées du plan (informations, pas des problèmes)
| ([ $jobs[] | select(.cron != .cron_local) | .cle ]) as $conv
| ([ $jobs[] | select(.compte_lecture_seule == "utiliser_existant") | .cle ]) as $exist
| ( [ (if ($conv | length) > 0 then {titre: "Cron converti en UTC (Databasus lit l'UTC)", resume: "\($conv | length) job(s)", jobs: $conv,
         detail: "Au changement d'heure (mars, octobre) la sauvegarde glisse d'une heure tant que la synchronisation n'est pas relancée"} else empty end),
      (if ($exist | length) > 0 then {titre: "Compte existant utilisé (pas de compte en lecture seule)", resume: "\($exist | length) job(s)", jobs: $exist,
         detail: "Les identifiants lus dans Coolify sont enregistrés tels quels dans Databasus (privilèges plus larges que nécessaire)"} else empty end) ]) as $notes
# --- erreurs groupées par cause
| ( [ $E[] | select(cat == "echec") ] ) as $ech
| ( [ $ech[] | . as $e | ((.detail // "") | conseil) as $c
      | { titre: $c.titre, conseil: $c.conseil, type: $e.type, cle: $e.cle, detail: ($e.detail // "") } ]
    | group_by(.titre)
    | map({ titre: .[0].titre, conseil: .[0].conseil, elements: map("\(.type) \(.cle)"), exemple: (.[0].detail | .[0:400]) }) ) as $err0
| ( $err0
    + (if ($S.erreur // "") != "" and ($err0 | length) == 0 then [ ($S.erreur | conseil) as $c | {titre: $c.titre, conseil: $c.conseil, elements: [], exemple: $S.erreur} ] else [] end)
    + (if ($S.rapport == null and ($S.message // "") != "") then [ ($S.message | conseil) as $c | {titre: "Interrompue (étape \($S.etape // "?"))", conseil: $c.conseil, elements: [], exemple: $S.message} ] else [] end) ) as $err
# --- changements par type d'action
| ( [ $E[] | select(cat != "inchange" and cat != "echec") ]
    | group_by(lab)
    | map({ action: (.[0] | lab), n: length, elements: map({type, cle, namespace, detail: (.detail // "")}) }) ) as $chg
| ($E | map(select(cat == "inchange")) | length) as $ninch
# --- identifiants lus dans Coolify
| ( [ ($R.identifiants_bases // [])[] | .origine | [scan("\\(ressource ([^)]+)\\)") | .[0]] ] | add // [] | unique ) as $ress
# --- verdict
| ($S.etat == "reussi") as $ok
| ($R.dry_run // false) as $sim
| (if ($ok | not) then "❌ Échec"
   elif $sim then (if ($avg | length) > 0 then "🧪 Simulation réussie, avec avertissements" else "🧪 Simulation réussie" end)
   elif ($avg | length) > 0 then "⚠️ Synchronisé avec avertissements"
   else "✅ Tout est synchronisé" end) as $verdict
| $S + {
    vue: {
      entete: { verdict: $verdict, mode: (if $R == {} then "—" elif $sim then "🧪 simulation (appliquer: false) : rien n'a été modifié" else "✍️ appliqué" end),
                jobs_total: ($vj | length), jobs_ok: $nok, jobs_echec: $nko,
                duree: ($S.duree_s | duree), commit: ($S.commit // "")[0:7], operation: $S.operation,
                version_databasus: $R.version_databasus, run_url: $S.run_url, workflow: $S.workflow },
      par_namespace: [ ($P.namespaces // [])[] | . as $ns
          | ($vjd | map(select(.namespace == $ns.cle))) as $jn
          | ($vf | map(select(.namespace == $ns.cle))) as $fn
          | ($jn + $fn) as $tous
          | (($R.projets_healthchecks // []) | map(select(.namespace == $ns.cle)) | first) as $ph
          | { cle: $ns.cle, nom: ($ns.nom // $ns.cle), workspace: ($ns.workspace // $ns.nom // $ns.cle),
              projet_healthchecks: ($ph.nom // $ns.projet_healthchecks // $ns.cle), projet_id: $ns.projet_healthchecks_id, lien: ($ph.lien // ""),
              statut: (if ($tous | map(.resultat) | index("❌")) != null then "❌"
                       elif ($tous | all(.resultat == "⚪")) then "⚪"
                       elif (($av | map(select(contains("namespace \($ns.cle) ") or contains("projet du namespace \($ns.cle) "))) | length) > 0) then "⚠️" else "✅" end),
              jobs: $jn, fichiers: $fn } | select(((.jobs | length) + (.fichiers | length)) > 0) ],
      a_traiter: $err,
      avertissements: $avg,
      notes: $notes,
      changements: { groupes: $chg, inchanges: $ninch },
      identifiants_coolify: { jobs: (($R.identifiants_bases // []) | length), ressources: $ress, detail: ($R.identifiants_bases // []) },
      infrastructure: { namespaces: ($P.namespaces // []), stockages: ($P.stockages // []), passerelles: ($P.passerelles // []), projets_healthchecks: ($R.projets_healthchecks // []) } } }
