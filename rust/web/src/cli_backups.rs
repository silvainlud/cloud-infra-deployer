//! Sous-commandes de sauvegarde du binaire : `valider-sauvegardes`, `sync-sauvegardes`, `diagnostic-sauvegardes`.
//! Mêmes options, sorties et variables d'environnement que le deploy-gateway Go.

use crate::gateway_config::{load_resources, EnvFn};
use deployer_adapters::coolify_deployer::DEFAULT_ENVS_PATH;
use deployer_adapters::{
    FsDepot, HttpCoolifyDeployer, HttpDatabasus, HttpHealthchecksFactory, HttpZerobyte,
};
use deployer_application::backups::variables::{
    has_special_chars, is_masked, is_shared_reference, CoolifyVariableSource,
};
use deployer_application::backups::zerobyte::ZerobytePort;
use deployer_application::backups::{synchronize, Report, SyncDeps, SyncOptions};
use deployer_domain::backups::depot::Depot;
use deployer_domain::backups::generate::{check_backups_md, generate, parse_lock, LOCK_FILE};
use deployer_domain::backups::jobs::JobsFile;
use deployer_domain::backups::resolve::{analyze, Analysis, Lock, Options};
use deployer_domain::backups::Plan;
use deployer_domain::backups::MANAGED_PREFIX;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Options avant ou après l'argument positionnel (jobs.yaml). `bools` : options sans valeur ; `values` : options avec valeur
/// (`--opt valeur` ou `--opt=valeur`). Une option booléenne accepte `--opt=false`.
#[derive(Default)]
pub(crate) struct Args {
    pub(crate) pos: Vec<String>,
    values: BTreeMap<String, String>,
    flags: BTreeMap<String, bool>,
}

pub(crate) fn parse_args(args: &[String], bools: &[&str], values: &[&str]) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args.iter();
    while let Some(x) = it.next() {
        let Some(opt) = x.strip_prefix("--") else {
            a.pos.push(x.clone());
            continue;
        };
        let (name, inline) = match opt.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (opt, None),
        };
        if bools.contains(&name) {
            let v = match inline.as_deref() {
                None | Some("true") => true,
                Some("false") => false,
                Some(o) => {
                    return Err(format!("option --{name} : valeur booléenne invalide {o:?}"))
                }
            };
            a.flags.insert(name.into(), v);
        } else if values.contains(&name) {
            let v = match inline {
                Some(v) => v,
                None => it
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("option --{name} : valeur manquante"))?,
            };
            a.values.insert(name.into(), v);
        } else {
            return Err(format!("option inconnue : --{name}"));
        }
    }
    Ok(a)
}

impl Args {
    pub(crate) fn flag(&self, n: &str, default: bool) -> bool {
        self.flags.get(n).copied().unwrap_or(default)
    }
    pub(crate) fn value(&self, n: &str) -> String {
        self.values.get(n).cloned().unwrap_or_default()
    }
}

/// jobs.yaml chargé et analysé contre le dépôt ; renvoie aussi le chemin du verrou.
pub(crate) fn analyze_jobs(
    jobs_yaml: &str,
    depot_root: &str,
    secrets: bool,
    env: EnvFn,
) -> Result<(JobsFile, Analysis, PathBuf, String), String> {
    analyze_jobs_with(jobs_yaml, depot_root, secrets, env, None)
}

/// Domaines Coolify des équipes liées par le dépôt (option `--coolify`), lus à la demande : le mode local reste sans accès Coolify.
pub(crate) fn domaines_coolify(
    depot_root: &str,
) -> Result<deployer_domain::domaines::VueDomaines, String> {
    use deployer_application::InfraRepo;
    let root = depot_root.to_string();
    // Lecture dans un fil dédié : la commande est appelée depuis un contexte déjà asynchrone.
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        rt.block_on(async {
            let repo = deployer_adapters::FsInfraRepo::new(&root);
            let catalog = repo.catalog().await.map_err(|e| e.to_string())?;
            let teams = deployer_application::domaines::equipes(&catalog);
            let coolify = deployer_adapters::HttpCoolify::from_env(&teams);
            deployer_application::domaines::lire_vue(&repo, &coolify)
                .await
                .map_err(|e| e.to_string())
        })
    })
    .join()
    .map_err(|_| "lecture Coolify interrompue".to_string())?
}

pub(crate) fn analyze_jobs_with(
    jobs_yaml: &str,
    depot_root: &str,
    secrets: bool,
    env: EnvFn,
    urls: Option<&dyn deployer_domain::domaines::SourceUrls>,
) -> Result<(JobsFile, Analysis, PathBuf, String), String> {
    let text = std::fs::read_to_string(jobs_yaml).map_err(|e| format!("{jobs_yaml} : {e}"))?;
    let f = JobsFile::decode(&text)?;
    let lock_path = Path::new(jobs_yaml)
        .parent()
        .unwrap_or(Path::new(""))
        .join(LOCK_FILE);
    let lock_text = std::fs::read_to_string(&lock_path).unwrap_or_default();
    let lock = if lock_text.is_empty() {
        Lock::new()
    } else {
        parse_lock(&lock_text)?
    };
    let depot = FsDepot::new(depot_root);
    let lookup = |k: &str| env(k);
    let mut r = analyze(
        &f,
        &Options {
            depot: &depot,
            lock: Some(lock),
            env: &lookup,
            verify_secrets: secrets,
            urls,
        },
    );
    check_backups_md(&mut r, &f, &depot);
    Ok((f, r, lock_path, lock_text))
}

fn print_diagnostics(out: &mut dyn Write, r: &Analysis) {
    for d in &r.diagnostics {
        let _ = writeln!(out, "  {d}");
    }
}

/// `valider-sauvegardes <jobs.yaml> --depot <cloud-infra> [--secrets] [--plan fichier] [--generer]`.
pub fn validate_backups(args: &[String], env: EnvFn, out: &mut dyn Write) -> Result<(), String> {
    const USAGE: &str = "usage: deployer-web valider-sauvegardes <jobs.yaml> --depot <cloud-infra> [--secrets] [--generer] [--coolify]";
    let a = parse_args(args, &["secrets", "generer", "coolify"], &["depot", "plan"])?;
    if a.pos.len() != 1 || a.value("depot").is_empty() {
        return Err(USAGE.into());
    }
    let (generate_files, depot_root) = (a.flag("generer", false), a.value("depot"));
    let vue = a
        .flag("coolify", false)
        .then(|| domaines_coolify(&depot_root))
        .transpose()?;
    let (_, r, lock_path, lock_text) = analyze_jobs_with(
        &a.pos[0],
        &depot_root,
        a.flag("secrets", false),
        env,
        vue.as_ref()
            .map(|v| v as &dyn deployer_domain::domaines::SourceUrls),
    )?;
    print_diagnostics(out, &r);
    if !r.ok() {
        return Err(format!("{} erreur(s) de validation", r.errors().len()));
    }
    let plan_out = a.value("plan");
    if !plan_out.is_empty() {
        let json = serde_json::to_string_pretty(&r.plan).map_err(|e| e.to_string())?;
        std::fs::write(&plan_out, format!("{json}\n")).map_err(|e| format!("{plan_out} : {e}"))?;
    }
    let depot = FsDepot::new(&depot_root);
    let lock_rel = lock_path.to_string_lossy().to_string();
    let files = generate(&r, &depot, &lock_rel, &lock_text)?;
    for g in &files {
        let state = if g.changed && generate_files {
            let target = if g.path == lock_rel {
                PathBuf::from(&g.path)
            } else {
                Path::new(&depot_root).join(&g.path)
            };
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&target, &g.content)
                .map_err(|e| format!("{} : {e}", target.display()))?;
            "écrit"
        } else if g.changed {
            "à régénérer (relancer avec --generer)"
        } else {
            "inchangé"
        };
        let _ = writeln!(out, "  fichier {} : {state}", g.path);
    }
    let _ = writeln!(
        out,
        "OK: {} job(s) database, {} job(s) files, {} namespace(s), jobs.yaml sha256={}",
        r.plan.jobs.len(),
        r.plan.files.len(),
        r.plan.namespaces.len(),
        r.plan.sha256
    );
    Ok(())
}

/// Complète le plan avec les URL de l'environnement (`DATABASUS_URL`, `HC_URL`, `ZEROBYTE_URL`, `HC_SITE_URL`) et construit les clients
/// HTTP des outils. Les identifiants des bases viennent de `DBADMIN_*` : `variables` reste vide (la gateway y branche Coolify).
pub(crate) fn prepare(plan: &mut Plan, env: EnvFn) -> Result<SyncDeps, String> {
    if let Some(u) = env("DATABASUS_URL") {
        plan.databasus_url = u;
    }
    if let Some(u) = env("HC_URL") {
        plan.healthchecks_url = u;
    }
    if let Some(u) = env("ZEROBYTE_URL") {
        plan.zerobyte_url = u;
    }
    plan.healthchecks_site_url = env("HC_SITE_URL")
        .unwrap_or_default()
        .trim_end_matches('/')
        .into();
    if (!plan.jobs.is_empty() && plan.databasus_url.is_empty()) || plan.healthchecks_url.is_empty()
    {
        return Err(
            "URL de Databasus ou de Healthchecks introuvable : définissez DATABASUS_URL et HC_URL"
                .into(),
        );
    }
    let mut deps = SyncDeps {
        databasus: (!plan.jobs.is_empty())
            .then(|| Arc::new(HttpDatabasus::new(&plan.databasus_url)) as _),
        zerobyte: None,
        variables: None,
        hc: Arc::new(HttpHealthchecksFactory {
            base: plan.healthchecks_url.clone(),
        }),
    };
    if !plan.files.is_empty() {
        if plan.zerobyte_url.is_empty() {
            return Err("URL de Zerobyte introuvable : définissez ZEROBYTE_URL (ou un domaine Coolify rattaché au service Zerobyte et l'accès Coolify configuré)".into());
        }
        deps.zerobyte = Some(Arc::new(HttpZerobyte::new(
            &plan.zerobyte_url,
            &env("ZEROBYTE_API_KEY").unwrap_or_default(),
        )));
    }
    Ok(deps)
}

/// `sync-sauvegardes <jobs.yaml> --depot <cloud-infra> [--dry-run=false] [--supprimer-orphelins] [--rapport fichier.json]`.
/// Exécution locale : les secrets viennent de l'environnement du processus, les URL de DATABASUS_URL, HC_URL et ZEROBYTE_URL (sinon déduites
/// du dépôt). Simulation par défaut : il faut `--dry-run=false` pour écrire.
pub async fn sync_backups(
    args: &[String],
    env: EnvFn<'_>,
    out: &mut dyn Write,
) -> Result<(), String> {
    const USAGE: &str = "usage: deployer-web sync-sauvegardes <jobs.yaml> --depot <cloud-infra> [--dry-run=false] [--supprimer-orphelins] [--coolify] [--rapport fichier.json]";
    let a = parse_args(
        args,
        &["dry-run", "supprimer-orphelins", "coolify"],
        &["depot", "rapport"],
    )?;
    if a.pos.len() != 1 || a.value("depot").is_empty() {
        return Err(USAGE.into());
    }
    let vue = a
        .flag("coolify", false)
        .then(|| domaines_coolify(&a.value("depot")))
        .transpose()?;
    let (_, r, _, _) = analyze_jobs_with(
        &a.pos[0],
        &a.value("depot"),
        false,
        env,
        vue.as_ref()
            .map(|v| v as &dyn deployer_domain::domaines::SourceUrls),
    )?;
    print_diagnostics(out, &r);
    if !r.ok() {
        return Err(format!(
            "{} erreur(s) de validation : synchronisation annulée",
            r.errors().len()
        ));
    }
    let mut plan = r.plan;
    let deps = prepare(&mut plan, env)?;
    let snapshot: BTreeMap<String, String> = std::env::vars().collect();
    let env_arc: deployer_application::backups::EnvFn = {
        let own: BTreeMap<String, String> = snapshot;
        Arc::new(move |k: &str| own.get(k).cloned().filter(|v| !v.is_empty()))
    };
    let opts = SyncOptions {
        dry_run: a.flag("dry-run", true),
        delete_orphans: a.flag("supprimer-orphelins", false),
        env: env_arc,
        op: String::new(),
    };
    let mut report = Report::default();
    let res = synchronize(&plan, &deps, &opts, &mut report).await;
    let _ = out.write_all(report.text().as_bytes());
    let file = a.value("rapport");
    if !file.is_empty() {
        let json = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
        std::fs::write(&file, format!("{json}\n")).map_err(|e| format!("{file} : {e}"))?;
    }
    res.map_err(|e| e.to_string())
}

/// Verdict lisible d'une variable lue : jamais de valeur.
async fn diagnose_resources(
    out: &mut dyn Write,
    cfg: &deployer_domain::deploy::BackupsConfig,
    env: EnvFn<'_>,
    envs_path: &str,
) -> bool {
    let mut all = true;
    let mut clients: BTreeMap<String, Arc<HttpCoolifyDeployer>> = BTreeMap::new();
    for (alias, r) in &cfg.resources {
        if !clients.contains_key(&r.team) {
            match (
                env(&format!("COOLIFY_{}_URL", r.team)),
                env(&format!("COOLIFY_{}_TOKEN", r.team)),
            ) {
                (Some(u), Some(t)) => {
                    clients.insert(
                        r.team.clone(),
                        Arc::new(HttpCoolifyDeployer::new(&u, &t, envs_path)),
                    );
                }
                _ => {
                    let _ = writeln!(out, "⚠️ {} : COOLIFY_{}_URL / _TOKEN absents de l'environnement local : ressource {alias} ignorée", r.team, r.team);
                    all = false;
                    continue;
                }
            }
        }
        let c = &clients[&r.team];
        let _ = writeln!(
            out,
            "Ressource {alias} : équipe {} ({}), uuid {}, type déclaré {}",
            r.team,
            c.host(),
            r.uuid,
            r.kind
        );
        let mut answered = String::new();
        for kind in ["application", "service"] {
            let mut ok_kind = true;
            for name in &r.variables {
                match c.read_variable(kind, &r.uuid, name).await {
                    Err(e) => {
                        ok_kind = false;
                        let _ = writeln!(out, "  {kind} : {name} : {e}");
                    }
                    Ok(None) => {
                        let _ = writeln!(out, "  ⚠️ {kind} : variable {name} absente (la ressource existe sous ce type)");
                        all = false;
                        answered = kind.into();
                    }
                    Ok(Some(v)) => {
                        let mut value = v.value.clone();
                        let nature = if v.reference && v.source == "real_value" {
                            "référence partagée résolue par Coolify (real_value)".to_string()
                        } else if v.reference {
                            match deployer_application::backups::variables::resolve_references(
                                &**c, r, &v.value,
                            )
                            .await
                            {
                                Ok((nv, scopes)) => {
                                    value = nv;
                                    format!(
                                        "référence partagée résolue (portée {})",
                                        scopes.join(", ")
                                    )
                                }
                                Err(e) => format!("référence NON résolue : {e}"),
                            }
                        } else {
                            "littérale".to_string()
                        };
                        let meta = format!(
                            " ({nature}, source {}, longueur {}, caractères spéciaux : {}{})",
                            v.source,
                            value.chars().count(),
                            if has_special_chars(&value) {
                                "oui"
                            } else {
                                "non"
                            },
                            if v.unquoted {
                                ", guillemets englobants retirés"
                            } else {
                                ""
                            }
                        );
                        if is_masked(&value) {
                            let _ = writeln!(out, "  ⚠️ {kind} : variable {name} présente mais valeur vide ou masquée (jeton sans read:sensitive ?)");
                            all = false;
                        } else if is_shared_reference(&value) {
                            let _ = writeln!(out, "  ⚠️ {kind} : variable {name} : la valeur ressemble à une référence non résolue ({{{{...}}}} ou ${{...}}){meta} : à remplacer par la valeur réelle");
                            all = false;
                        } else {
                            let _ = writeln!(
                                out,
                                "  ✅ {kind} : variable {name} lisible (valeur non affichée){meta}"
                            );
                        }
                        answered = kind.into();
                    }
                }
            }
            if ok_kind {
                break;
            }
        }
        if answered.is_empty() {
            all = false;
            let _ = writeln!(out, "  ❌ ni application ni service pour cet uuid dans l'équipe {} : mauvais jeton/équipe (champ equipe), uuid mal copié ou ressource de type database (non lisible)", r.team);
        } else if answered != r.kind {
            all = false;
            let _ = writeln!(out, "  ⚠️ la ressource répond comme {answered} alors que le type déclaré est {} : corrigez type: dans .coolify.yaml et dans sauvegardes.ressources", r.kind);
        }
    }
    all
}

/// Lectures seules (GET) de l'API Zerobyte ; la clé n'est jamais affichée.
async fn diagnose_zerobyte(
    out: &mut dyn Write,
    z: &dyn ZerobytePort,
    url: &str,
    key_present: bool,
) -> bool {
    let _ = writeln!(out, "Zerobyte : {url}");
    if !key_present {
        let _ = writeln!(out, "  ❌ ZEROBYTE_API_KEY absente de l'environnement local : clé d'API à créer dans Zerobyte (Settings → API keys)");
        return false;
    }
    let mut ok = true;
    let mut test = |name: &str,
                    r: Result<usize, deployer_application::backups::BackupError>,
                    out: &mut dyn Write| match r {
        Ok(n) => {
            let _ = writeln!(out, "  ✅ {name} : {n}");
        }
        Err(e) => {
            ok = false;
            let _ = writeln!(out, "  ❌ {name} : {e}");
        }
    };
    test(
        "GET /repositories",
        z.repositories().await.map(|l| l.len()),
        out,
    );
    test("GET /volumes", z.volumes().await.map(|l| l.len()), out);
    let schedules = z.schedules().await;
    if let Ok(pl) = &schedules {
        let (mut n, mut already) = (0, 0);
        let mut used = std::collections::BTreeSet::new();
        for p in pl {
            let managed = p
                .notifications
                .iter()
                .any(|a| a.name.starts_with(MANAGED_PREFIX))
                || p.volume
                    .as_ref()
                    .is_some_and(|v| v.name.starts_with(MANAGED_PREFIX));
            if managed {
            } else if p.name.starts_with("[OLD] ") {
                already += 1;
            } else {
                n += 1;
                used.extend(p.notifications.iter().map(|a| a.destination_id));
            }
        }
        let _ = writeln!(out, "  ℹ️ migration : {n} planning(s) non géré(s) seraient désactivés et renommés « [OLD] » ({already} déjà « [OLD] »), {} destination(s) de notification concernée(s) (supprimées si plus utilisées)", used.len());
    }
    test("GET /backups", schedules.map(|l| l.len()), out);
    test(
        "GET /notifications/destinations",
        z.destinations().await.map(|l| l.len()),
        out,
    );
    match z.machines().await {
        Err(e) => {
            let _ = writeln!(out, "  ⚠️ GET /volumes/source-machines : {e} (ENABLE_REMOTE_AGENTS absent ? sans objet tant qu'aucun job n'a d'agent)");
        }
        Ok(m) => {
            for x in &m {
                let roots: Vec<&str> = x.trusted_roots.iter().map(|t| t.label.as_str()).collect();
                let _ = writeln!(
                    out,
                    "  🖥️ machine {} ({}) : racines {}",
                    x.name,
                    x.status,
                    roots.join(", ")
                );
            }
            let _ = writeln!(
                out,
                "  ✅ GET /volumes/source-machines : {} machine(s)",
                m.len()
            );
        }
    }
    ok
}

/// `diagnostic-sauvegardes [ressources.yaml]` : lecture seule de Coolify (variables de la liste blanche) et de Zerobyte.
pub async fn diagnose_backups(
    args: &[String],
    env: EnvFn<'_>,
    out: &mut dyn Write,
) -> Result<(), String> {
    if args.len() > 1 {
        return Err("usage: deployer-web diagnostic-sauvegardes [ressources.yaml]".into());
    }
    let path = args.first().cloned().unwrap_or_else(|| {
        crate::gateway_config::resources_file_in(Path::new(
            &env("CLOUD_INFRA_DIR").unwrap_or_else(|| ".".into()),
        ))
        .display()
        .to_string()
    });
    let cfg = load_resources(Path::new(&path))?;
    let b = cfg
        .backups
        .as_ref()
        .filter(|b| !b.resources.is_empty() || !b.zerobyte_url.is_empty())
        .ok_or("aucune ressource dans sauvegardes.ressources (ni zerobyte_url)")?;
    let envs_path = env("DEPLOY_COOLIFY_ENVS_PATH").unwrap_or_else(|| DEFAULT_ENVS_PATH.into());
    let work = async {
        let mut ok = diagnose_resources(out, b, env, &envs_path).await;
        if !b.zerobyte_url.is_empty() {
            let key = env("ZEROBYTE_API_KEY");
            let z = HttpZerobyte::new(&b.zerobyte_url, &key.clone().unwrap_or_default());
            if !diagnose_zerobyte(out, &z, &b.zerobyte_url, key.is_some()).await {
                ok = false;
            }
        }
        ok
    };
    let ok = tokio::time::timeout(std::time::Duration::from_secs(60), work)
        .await
        .map_err(|_| "diagnostic : délai dépassé".to_string())?;
    if ok {
        Ok(())
    } else {
        Err("diagnostic : problème détecté".into())
    }
}

#[allow(dead_code)]
fn _depot_is_used(d: &dyn Depot) -> bool {
    d.is_dir("")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TESTDATA: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../domain/testdata/sauvegardes"
    );
    fn no_env(_: &str) -> Option<String> {
        None
    }
    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn options_are_accepted_before_or_after_the_positional_argument() {
        let a = parse_args(
            &s(&["--depot", "d", "jobs.yaml", "--secrets", "--dry-run=false"]),
            &["secrets", "dry-run"],
            &["depot"],
        )
        .unwrap();
        assert_eq!(a.pos, vec!["jobs.yaml"]);
        assert_eq!(a.value("depot"), "d");
        assert!(a.flag("secrets", false) && !a.flag("dry-run", true));
        assert!(parse_args(&s(&["--inconnue"]), &[], &[]).is_err());
        assert!(parse_args(&s(&["--depot"]), &[], &["depot"]).is_err());
    }

    #[test]
    fn validation_prints_diagnostics_and_generates_nothing_without_the_flag() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = dir.path().join("jobs.yaml");
        std::fs::copy(format!("{TESTDATA}/jobs.yaml"), &jobs).unwrap();
        let plan = dir.path().join("plan.json");
        let mut out = vec![];
        let args = s(&[
            jobs.to_str().unwrap(),
            "--depot",
            &format!("{TESTDATA}/depot"),
            "--plan",
            plan.to_str().unwrap(),
        ]);
        validate_backups(&args, &no_env, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("à régénérer (relancer avec --generer)"),
            "{text}"
        );
        assert!(
            text.contains(
                "OK: 4 job(s) database, 3 job(s) files, 2 namespace(s), jobs.yaml sha256="
            ),
            "{text}"
        );
        assert!(!dir.path().join(LOCK_FILE).exists());
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(plan).unwrap()).unwrap();
        assert_eq!(json["jobs"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn generation_writes_the_lock_next_to_jobs_yaml() {
        let dir = tempfile::tempdir().unwrap();
        let depot = dir.path().join("depot");
        copy_dir(&Path::new(TESTDATA).join("depot"), &depot);
        let jobs = dir.path().join("jobs.yaml");
        std::fs::copy(format!("{TESTDATA}/jobs.yaml"), &jobs).unwrap();
        let args = s(&[
            jobs.to_str().unwrap(),
            "--depot",
            depot.to_str().unwrap(),
            "--generer",
        ]);
        let mut out = vec![];
        validate_backups(&args, &no_env, &mut out).unwrap();
        assert!(dir.path().join(LOCK_FILE).exists());
        let serve = std::fs::read_to_string(
            depot.join("src/project/headscale/config/client/backup/serve.json"),
        )
        .unwrap();
        assert!(
            serve.contains("\"5441\": { \"TCPForward\": \"riftbound-database:27017\" }"),
            "{serve}"
        );
        // seconde exécution : plus rien à régénérer
        let mut out = vec![];
        validate_backups(&args, &no_env, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            !text.contains("écrit") && text.contains("inchangé"),
            "{text}"
        );
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let t = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy_dir(&e.path(), &t);
            } else {
                std::fs::copy(e.path(), t).unwrap();
            }
        }
    }

    #[test]
    fn validation_fails_with_the_error_count_and_usage_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = dir.path().join("jobs.yaml");
        std::fs::write(&jobs, "version: 2\nnamespaces:\n  a: { nom: A }\n").unwrap();
        let e = validate_backups(
            &s(&[
                jobs.to_str().unwrap(),
                "--depot",
                &format!("{TESTDATA}/depot"),
            ]),
            &no_env,
            &mut vec![],
        )
        .unwrap_err();
        assert!(e.contains("erreur(s) de validation"), "{e}");
        assert!(validate_backups(&[], &no_env, &mut vec![])
            .unwrap_err()
            .contains("usage"));
    }

    #[tokio::test]
    async fn sync_refuses_missing_urls_before_any_network_call() {
        let dir = tempfile::tempdir().unwrap();
        let jobs = dir.path().join("jobs.yaml");
        let text = std::fs::read_to_string(format!("{TESTDATA}/jobs.yaml")).unwrap();
        std::fs::write(&jobs, text).unwrap();
        // les URL sont déduites du dépôt de test : la validation passe ; sans clé Zerobyte la synchronisation échoue proprement
        let args = s(&[
            jobs.to_str().unwrap(),
            "--depot",
            &format!("{TESTDATA}/depot"),
        ]);
        let e = sync_backups(
            &args,
            &|k| (k == "HC_URL").then(|| "http://127.0.0.1:1".to_string()),
            &mut vec![],
        )
        .await;
        assert!(e.is_err());
        assert!(sync_backups(&[], &no_env, &mut vec![])
            .await
            .unwrap_err()
            .contains("usage"));
    }

    #[tokio::test]
    async fn diagnostic_requires_a_backups_block() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("r.yaml");
        std::fs::write(&p, include_str!("../../domain/testdata/valide.yaml")).unwrap();
        let e = diagnose_backups(&s(&[p.to_str().unwrap()]), &no_env, &mut vec![])
            .await
            .unwrap_err();
        assert!(e.contains("aucune ressource"), "{e}");
        assert!(diagnose_backups(&s(&["a", "b"]), &no_env, &mut vec![])
            .await
            .unwrap_err()
            .contains("usage"));
    }
}
