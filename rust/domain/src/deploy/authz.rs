use super::claims::Claims;
use super::resources::{Resource, ResourcesConfig};

/// Refus d'autorisation. La raison est destinée au journal d'audit : elle n'est jamais renvoyée au client
/// (alias inconnu et refus restent indiscernables côté appelant).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied(pub String);

fn short(s: &str) -> String {
    if s.chars().count() > 80 {
        format!("{}…", s.chars().take(80).collect::<String>())
    } else {
        s.to_string()
    }
}

/// Retourne la ressource si les revendications correspondent à sa liste blanche (dépôt, ref, environnement, workflow).
pub fn authorize<'a>(
    cfg: &'a ResourcesConfig,
    claims: &Claims,
    alias: &str,
) -> Result<&'a Resource, Denied> {
    let Some(res) = cfg.resources.get(alias) else {
        return Err(Denied(format!("alias inconnu : {}", short(alias))));
    };
    if !res.allows_repository(&claims.repository) {
        return Err(Denied(format!(
            "dépôt non listé pour cette ressource : {}",
            short(&claims.repository)
        )));
    }
    if !res.allows_ref(&claims.git_ref) {
        return Err(Denied(format!(
            "ref non autorisée : {} (autorisées : {})",
            short(&claims.git_ref),
            res.refs.join(", ")
        )));
    }
    if !res.allows_environment(&claims.environment) {
        return Err(Denied(format!(
            "environnement non autorisé : {} (autorisés : {})",
            short(&claims.environment),
            res.environments.join(", ")
        )));
    }
    // le workflow doit venir du même propriétaire que le dépôt appelant
    let owner = claims.repository.split('/').next().unwrap_or("");
    let prefix = format!("{}/", owner.to_lowercase());
    if owner.is_empty() || !claims.job_workflow_ref.to_lowercase().starts_with(&prefix) {
        return Err(Denied(format!(
            "job_workflow_ref d'un autre propriétaire : {}",
            short(&claims.job_workflow_ref)
        )));
    }
    Ok(res)
}

/// Autorise la gestion des crons d'une ressource : la ressource doit avoir un bloc `crons`, et le workflow appelant y être admis.
/// Les revendications ont déjà été contrôlées par [`authorize`].
pub fn authorize_crons<'a>(
    cfg: &'a ResourcesConfig,
    claims: &Claims,
    alias: &str,
) -> Result<&'a super::backups_config::CronsConfig, Denied> {
    let res = authorize(cfg, claims, alias)?;
    let Some(c) = res.crons.as_ref() else {
        return Err(Denied(format!(
            "crons non activés pour la ressource {}",
            short(alias)
        )));
    };
    if !c.allows_workflow(&claims.repository, &claims.job_workflow_ref) {
        return Err(Denied(format!(
            "workflow non autorisé pour les crons : {}",
            short(&claims.job_workflow_ref)
        )));
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> ResourcesConfig {
        ResourcesConfig::parse(
            r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  riftbound-api:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
  site-web:
    serveur: project
    uuid: "bbbbbbbbbbbbbbbbbbbbbbbb"
    depots: [silvainlud/site, silvainlud/site-bis]
    refs: [refs/tags/v*]
    environnements: [production, staging]
    variable: { nom: TAG, valeur: '^[0-9.]+$' }
"#,
        )
        .unwrap()
    }

    fn cl(repo: &str, git_ref: &str, env: &str) -> Claims {
        Claims {
            repository: repo.into(),
            git_ref: git_ref.into(),
            environment: env.into(),
            repository_owner_id: "1".into(),
            job_workflow_ref: format!("{repo}/.github/workflows/d.yml@{git_ref}"),
            ..Default::default()
        }
    }

    #[test]
    fn authorization_matrix() {
        let c = cfg();
        let api = "silvainlud/riftbound-api";
        let cases: Vec<(&str, &str, Claims, bool)> = vec![
            (
                "nominal",
                "riftbound-api",
                cl(api, "refs/heads/main", "production"),
                true,
            ),
            (
                "master par défaut",
                "riftbound-api",
                cl(api, "refs/heads/master", "production"),
                true,
            ),
            (
                "casse du dépôt",
                "riftbound-api",
                cl("SilvainLud/Riftbound-API", "refs/heads/main", "production"),
                true,
            ),
            (
                "ref hors liste",
                "riftbound-api",
                cl(api, "refs/heads/dev", "production"),
                false,
            ),
            (
                "ref de PR",
                "riftbound-api",
                cl(api, "refs/pull/3/merge", "production"),
                false,
            ),
            (
                "tag non prévu par défaut",
                "riftbound-api",
                cl(api, "refs/tags/v1", "production"),
                false,
            ),
            (
                "mauvais environnement",
                "riftbound-api",
                cl(api, "refs/heads/main", "staging"),
                false,
            ),
            (
                "sans environnement",
                "riftbound-api",
                cl(api, "refs/heads/main", ""),
                false,
            ),
            (
                "dépôt d'une autre ressource",
                "riftbound-api",
                cl("silvainlud/site", "refs/heads/main", "production"),
                false,
            ),
            (
                "dépôt tiers",
                "riftbound-api",
                cl("evil/riftbound-api", "refs/heads/main", "production"),
                false,
            ),
            (
                "fork homonyme",
                "riftbound-api",
                cl(
                    "silvainlud/riftbound-api-fork",
                    "refs/heads/main",
                    "production",
                ),
                false,
            ),
            (
                "alias inconnu",
                "inconnu",
                cl(api, "refs/heads/main", "production"),
                false,
            ),
            (
                "alias vide",
                "",
                cl(api, "refs/heads/main", "production"),
                false,
            ),
            (
                "refs explicites : tag",
                "site-web",
                cl("silvainlud/site", "refs/tags/v1.2.0", "staging"),
                true,
            ),
            (
                "refs explicites : main refusée",
                "site-web",
                cl("silvainlud/site", "refs/heads/main", "staging"),
                false,
            ),
            (
                "second dépôt",
                "site-web",
                cl("silvainlud/site-bis", "refs/tags/v2", "production"),
                true,
            ),
            (
                "workflow d'un autre propriétaire",
                "riftbound-api",
                Claims {
                    job_workflow_ref: "evil/x/.github/workflows/d.yml@refs/heads/main".into(),
                    ..cl(api, "refs/heads/main", "production")
                },
                false,
            ),
            (
                "workflow absent",
                "riftbound-api",
                Claims {
                    job_workflow_ref: String::new(),
                    ..cl(api, "refs/heads/main", "production")
                },
                false,
            ),
        ];
        for (name, alias, claims, ok) in cases {
            assert_eq!(authorize(&c, &claims, alias).is_ok(), ok, "{name}");
        }
    }

    #[test]
    fn denial_reasons_are_precise_for_the_audit_log() {
        let c = cfg();
        let api = "silvainlud/riftbound-api";
        let reason = |alias: &str, cl: Claims| authorize(&c, &cl, alias).unwrap_err().0;
        assert!(
            reason("inconnu", cl(api, "refs/heads/main", "production")).contains("alias inconnu")
        );
        assert!(reason(
            "riftbound-api",
            cl("evil/x", "refs/heads/main", "production")
        )
        .contains("dépôt non listé pour cette ressource : evil/x"));
        assert!(reason("riftbound-api", cl(api, "refs/heads/dev", "production"))
            .contains("ref non autorisée : refs/heads/dev (autorisées : refs/heads/main, refs/heads/master)"));
        assert!(
            reason("riftbound-api", cl(api, "refs/heads/main", "staging"))
                .contains("environnement non autorisé : staging (autorisés : production)")
        );
        let wf = Claims {
            job_workflow_ref: "evil/x/.github/workflows/d.yml@r".into(),
            ..cl(api, "refs/heads/main", "production")
        };
        assert!(reason("riftbound-api", wf).contains("job_workflow_ref d'un autre propriétaire"));
    }
}
