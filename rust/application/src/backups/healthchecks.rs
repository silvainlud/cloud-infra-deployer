//! Port Healthchecks.io (API v3) : upsert d'un check par slug, lecture, suppression. Une clé d'API par projet (namespace).

use super::BackupError;
use async_trait::async_trait;
use deployer_domain::backups::AlertChannel;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Marque du deployer : seuls les checks qui la portent peuvent être supprimés par lui.
pub const TAG_MANAGED: &str = "cloud-infra-deployer";
/// Marque des checks des crons applicatifs : la synchronisation des sauvegardes les ignore.
pub const TAG_CRONS: &str = "cloud-infra-crons";
/// Mots-clés des corps du webhook Databasus.
pub const WORD_SUCCESS: &str = "Backup completed";
pub const WORD_FAILURE: &str = "Backup failed";

/// État voulu d'un check (champs de `POST /api/v3/checks/`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spec {
    pub name: String,
    pub slug: String,
    pub tags: String,
    pub desc: String,
    /// Cron à cinq champs.
    pub schedule: String,
    pub tz: String,
    /// Période attendue entre deux pings (check « simple »), exclusive de `schedule` : s'il est non nul, `schedule` et `tz` ne sont
    /// pas envoyés.
    pub timeout_secs: u32,
    pub grace_secs: u32,
    /// `POST` : seules les requêtes POST comptent.
    pub methods: String,
    pub filter_http_body: bool,
    pub success_kw: String,
    pub failure_kw: String,
    pub filter_default_fail: bool,
    /// `*` (tous), identifiants séparés par des virgules, ou vide (aucun) ; ignoré si `channels_set` est faux.
    pub channels: String,
    pub channels_set: bool,
}

/// Intégration d'un projet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub kind: String,
}

/// État lu d'un check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Check {
    pub uuid: String,
    pub name: String,
    pub slug: String,
    pub tags: String,
    pub desc: String,
    pub schedule: String,
    pub tz: String,
    pub timeout: u32,
    pub grace: u32,
    pub methods: String,
    pub filter_http_body: bool,
    pub success_kw: String,
    pub failure_kw: String,
    pub filter_default_fail: bool,
    pub status: String,
    /// Dernier ping reçu (RFC 3339), vide si le check n'en a jamais reçu ; lecture seule, ignorée de la synchronisation.
    pub last_ping: String,
    /// Identifiants séparés par des virgules.
    pub channels: String,
}

fn same_channels(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> BTreeSet<String> {
        s.split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(String::from)
            .collect()
    };
    norm(a) == norm(b)
}

impl Spec {
    /// Champs du check qui ne correspondent pas à l'état voulu (vide = inchangé).
    pub fn differences(&self, c: &Check) -> Vec<&'static str> {
        let mut d = vec![];
        let mut add = |ok: bool, n: &'static str| {
            if !ok {
                d.push(n);
            }
        };
        add(self.name == c.name, "name");
        add(self.tags == c.tags, "tags");
        add(self.desc == c.desc, "desc");
        if self.timeout_secs > 0 {
            add(
                self.timeout_secs == c.timeout && c.schedule.is_empty(),
                "timeout",
            );
        } else {
            add(self.schedule == c.schedule, "schedule");
            add(self.tz == c.tz, "tz");
        }
        add(self.grace_secs == c.grace, "grace");
        add(self.methods == c.methods, "methods");
        add(
            self.filter_http_body == c.filter_http_body,
            "filter_http_body",
        );
        add(self.success_kw == c.success_kw, "success_kw");
        add(self.failure_kw == c.failure_kw, "failure_kw");
        add(
            self.filter_default_fail == c.filter_default_fail,
            "filter_default_fail",
        );
        if self.channels_set && !same_channels(&self.channels, &c.channels) {
            d.push("channels");
        }
        d
    }
}

impl Check {
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.split_whitespace().any(|t| t == tag)
    }
    /// Le check porte la marque du deployer.
    pub fn is_managed(&self) -> bool {
        self.has_tag(TAG_MANAGED)
    }
}

/// Client Healthchecks d'un projet (la clé d'API en détermine le projet).
#[async_trait]
pub trait HealthchecksPort: Send + Sync {
    async fn list(&self) -> Result<Vec<Check>, BackupError>;
    async fn channels(&self) -> Result<Vec<Channel>, BackupError>;
    /// Check de ce slug, `None` s'il n'existe pas.
    async fn read(&self, slug: &str) -> Result<Option<Check>, BackupError>;
    /// Crée ou met à jour le check de ce slug ; vrai si créé.
    async fn upsert(&self, spec: &Spec) -> Result<(Check, bool), BackupError>;
    /// Check de cet uuid dans le projet de la clé, `None` s'il n'existe pas.
    async fn read_uuid(&self, uuid: &str) -> Result<Option<Check>, BackupError>;
    /// Modifie le check de cet uuid sans changer son URL de ping ni son historique.
    async fn update(&self, uuid: &str, spec: &Spec) -> Result<Check, BackupError>;
    async fn pause(&self, uuid: &str) -> Result<(), BackupError>;
    async fn delete(&self, uuid: &str) -> Result<(), BackupError>;
}

/// Fabrique de clients d'après la clé d'API d'un projet.
pub trait HealthchecksFactory: Send + Sync {
    fn client(&self, api_key: &str) -> Arc<dyn HealthchecksPort>;
}

/// Apparie chaque canal voulu (nom exact ET type, ou identifiant) à une intégration du projet et renvoie leurs identifiants triés,
/// séparés par des virgules. Un canal absent, ambigu ou d'un autre type est une erreur : mieux vaut ne pas créer de check qu'en créer
/// un sans alerte. L'API ne crée pas d'intégration : le message donne la marche à suivre manuelle.
pub fn resolve_channels(
    wanted: &[AlertChannel],
    available: &[Channel],
    project: &str,
) -> Result<String, BackupError> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for v in wanted {
        if !v.id.is_empty() {
            let Some(c) = available.iter().rfind(|c| c.id.eq_ignore_ascii_case(&v.id)) else {
                return Err(BackupError::config(format!(
                    "canal {} introuvable dans le projet « {project} » : clé API du mauvais projet ?",
                    v.id
                )));
            };
            if !c.kind.eq_ignore_ascii_case(&v.kind) {
                return Err(BackupError::config(format!(
                    "canal {} du projet « {project} » : type {:?}, {:?} attendu dans jobs.yaml",
                    v.id, c.kind, v.kind
                )));
            }
            seen.insert(c.id.clone());
            continue;
        }
        let (mut found, mut same_name, mut same_kind) = (vec![], vec![], vec![]);
        for c in available {
            let good_name = c.name == v.name;
            let good_kind = c.kind.eq_ignore_ascii_case(&v.kind);
            if good_name && good_kind {
                found.push(c);
            } else if good_name {
                same_name.push(c);
            } else if good_kind {
                same_kind.push(c);
            }
        }
        match found.len() {
            0 => {
                let mut msg = format!(
                    "intégration « {} » (type {}) introuvable dans le projet Healthchecks « {project} »",
                    v.name, v.kind
                );
                if let Some(c) = same_name.first() {
                    msg += &format!(" : une intégration de ce nom existe mais son type est {:?}", c.kind);
                } else if !same_kind.is_empty() {
                    let names: Vec<String> = same_kind
                        .iter()
                        .map(|c| {
                            let n = if c.name.is_empty() { "(sans nom)" } else { &c.name };
                            format!("« {n} »")
                        })
                        .collect();
                    msg += &format!(
                        " : intégrations de type {} présentes : {}",
                        v.kind,
                        names.join(", ")
                    );
                }
                return Err(BackupError::config(format!(
                    "{msg}. À faire dans Healthchecks (l'API ne crée pas les intégrations) : projet « {project} » → Integrations → Add Integration → {}, puis donnez-lui le nom exact « {} » (ou corrigez le nom dans jobs.yaml)",
                    v.kind, v.name
                )));
            }
            1 => {
                seen.insert(found[0].id.clone());
            }
            n => {
                return Err(BackupError::config(format!(
                    "intégration « {} » (type {}) ambiguë dans le projet « {project} » ({n} correspondances) : renommez-en pour que le nom soit unique",
                    v.name, v.kind
                )))
            }
        }
    }
    Ok(seen.into_iter().collect::<Vec<_>>().join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec {
            name: "Sauvegarde keycloak".into(),
            slug: "db-keycloak".into(),
            tags: format!("{TAG_MANAGED} infra"),
            desc: "Géré".into(),
            schedule: "0 2 * * *".into(),
            tz: "UTC".into(),
            grace_secs: 7200,
            methods: "POST".into(),
            filter_http_body: true,
            success_kw: WORD_SUCCESS.into(),
            failure_kw: WORD_FAILURE.into(),
            ..Default::default()
        }
    }

    fn chan(id: &str, name: &str, kind: &str) -> Channel {
        Channel {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
        }
    }
    fn want(id: &str, name: &str, kind: &str) -> AlertChannel {
        AlertChannel {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
        }
    }

    #[test]
    fn differences_name_the_changed_fields() {
        let s = spec();
        let ck = crate::backups::fakes::check_of(&s, "u1");
        assert!(s.differences(&ck).is_empty());
        let mut s2 = s.clone();
        s2.grace_secs = 3600;
        s2.schedule = "30 2 * * *".into();
        assert_eq!(s2.differences(&ck), ["schedule", "grace"]);
        let mut s3 = s.clone();
        s3.channels_set = true;
        s3.channels = "b,a".into();
        let mut ck2 = ck.clone();
        ck2.channels = "a, b".into();
        assert!(s3.differences(&ck2).is_empty(), "ordre et espaces ignorés");
        ck2.channels = "a".into();
        assert_eq!(s3.differences(&ck2), ["channels"]);
        // sans channels_set, les canaux existants ne comptent pas
        s3.channels_set = false;
        assert!(s3.differences(&ck2).is_empty());
    }

    #[test]
    fn tags_are_whole_words() {
        let ck = Check {
            tags: "cloud-infra-deployer-x infra".into(),
            ..Default::default()
        };
        assert!(!ck.is_managed());
        let ck = Check {
            tags: "a cloud-infra-deployer".into(),
            ..Default::default()
        };
        assert!(ck.is_managed() && !ck.has_tag(TAG_CRONS));
    }

    #[test]
    fn channels_match_by_name_and_kind_or_id() {
        let dispo = [chan("id-b", "Mail", "email"), chan("id-a", "Chat", "slack")];
        assert_eq!(
            resolve_channels(
                &[want("", "Mail", "email"), want("", "Chat", "SLACK")],
                &dispo,
                "P"
            )
            .unwrap(),
            "id-a,id-b"
        );
        assert_eq!(
            resolve_channels(&[want("ID-B", "", "email")], &dispo, "P").unwrap(),
            "id-b"
        );
        assert_eq!(resolve_channels(&[], &dispo, "P").unwrap(), "");
    }

    #[test]
    fn missing_ambiguous_or_mistyped_channels_are_explicit_errors() {
        let dispo = [
            chan("1", "Mail", "email"),
            chan("2", "Mail", "email"),
            chan("3", "Chat", "slack"),
        ];
        let err = |w: AlertChannel, d: &[Channel]| {
            resolve_channels(&[w], d, "Infra").unwrap_err().to_string()
        };
        assert!(err(want("", "Mail", "email"), &dispo).contains("ambiguë"));
        assert!(err(want("", "Chat", "email"), &dispo).contains("son type est \"slack\""));
        assert!(err(want("", "Autre", "slack"), &dispo)
            .contains("intégrations de type slack présentes : « Chat »"));
        assert!(err(want("", "Autre", "pushover"), &dispo).contains("Add Integration → pushover"));
        assert!(err(want("zzz", "", "email"), &dispo).contains("clé API du mauvais projet"));
        assert!(err(want("3", "", "email"), &dispo).contains("type \"slack\", \"email\" attendu"));
    }
}
