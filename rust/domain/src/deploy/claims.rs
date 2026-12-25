/// Revendications d'un jeton OIDC GitHub Actions utilisées pour l'autorisation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Claims {
    pub issuer: String,
    pub subject: String,
    pub repository: String,
    pub repository_owner_id: String,
    pub git_ref: String,
    pub environment: String,
    pub job_workflow_ref: String,
    pub actor: String,
    pub sha: String,
    pub run_id: String,
}
