use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub subject: String,
    pub name: String,
    pub email: Option<String>,
    /// URL https de l'avatar (revendication OIDC `picture`), absente si non fournie.
    #[serde(default)]
    pub picture: Option<String>,
    pub groups: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Lecture : traces, rapports, diagrammes.
    Viewer,
    /// Lecture + lancement des pipelines autorisées.
    Operator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    View,
    LaunchPipeline,
    /// Décider des éléments à confirmer et proposer une pull request sur cloud-infra.
    ProposeChanges,
}

/// Correspondance groupes OIDC → rôle.
#[derive(Debug, Clone, Default)]
pub struct Policy {
    pub viewer_groups: Vec<String>,
    pub operator_groups: Vec<String>,
}

impl Policy {
    pub fn role_for(&self, who: &Identity) -> Option<Role> {
        let has = |list: &[String]| {
            who.groups.iter().any(|g| {
                list.iter()
                    .any(|x| x.trim_start_matches('/') == g.trim_start_matches('/'))
            })
        };
        if has(&self.operator_groups) {
            Some(Role::Operator)
        } else if has(&self.viewer_groups) {
            Some(Role::Viewer)
        } else {
            None
        }
    }
}

impl Role {
    pub fn allows(self, action: Action) -> bool {
        match action {
            Action::View => true,
            Action::LaunchPipeline | Action::ProposeChanges => self >= Role::Operator,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(groups: &[&str]) -> Identity {
        Identity {
            subject: "s".into(),
            name: "n".into(),
            email: None,
            picture: None,
            groups: groups.iter().map(|g| g.to_string()).collect(),
        }
    }

    #[test]
    fn operator_wins_and_slash_prefix_is_ignored() {
        let p = Policy {
            viewer_groups: vec!["deployer-viewers".into()],
            operator_groups: vec!["deployer-admins".into()],
        };
        assert_eq!(
            p.role_for(&who(&["/deployer-admins"])),
            Some(Role::Operator)
        );
        assert_eq!(p.role_for(&who(&["deployer-viewers"])), Some(Role::Viewer));
        assert_eq!(p.role_for(&who(&["autre"])), None);
        assert!(!Role::Viewer.allows(Action::LaunchPipeline));
        assert!(Role::Operator.allows(Action::LaunchPipeline));
    }
}

/// Ne garde que les URL https plausibles pour un avatar (pas de `javascript:`, `data:`, http clair).
pub fn sanitize_picture(raw: Option<&str>) -> Option<String> {
    let u = raw?.trim();
    (u.len() <= 2048
        && u.starts_with("https://")
        && !u.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then(|| u.to_string())
}

#[cfg(test)]
mod picture_tests {
    use super::sanitize_picture;

    #[test]
    fn keeps_only_https_urls() {
        assert_eq!(
            sanitize_picture(Some("https://a.eu/x.png")).as_deref(),
            Some("https://a.eu/x.png")
        );
        for bad in [
            "http://a.eu/x",
            "javascript:alert(1)",
            "data:image/png;base64,AA",
            "",
            "https://a b",
        ] {
            assert_eq!(sanitize_picture(Some(bad)), None, "{bad}");
        }
        assert_eq!(sanitize_picture(None), None);
    }
}
