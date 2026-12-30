//! Reconnaissance, comparaison et sélection des tags numériques d'images (spécification IMAGES-DOCKER-EVOLUTION, section 5).
//!
//! Tout est pur : le registre, l'horloge et les règles sont fournis par l'appelant.

use super::DockerImageUpdatePolicy;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;

/// Tag numérique reconnu : `[préfixe][v]X[.Y[.Z]][suffixe]` (un à trois composants séparés par des points).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagVersion {
    /// Tag exact publié, jamais réécrit.
    pub raw: String,
    /// Préfixe de variante, séparateur final compris (`alpine-`) ; vide sans variante.
    pub prefix: String,
    /// Présence d'un `v` devant la partie numérique : simple tolérance, hors variante.
    pub has_v: bool,
    pub parts: Vec<u64>,
    /// Suffixe de variante, séparateur initial compris (`-amd64`) ; vide sans variante.
    pub suffix: String,
}

impl TagVersion {
    pub fn precision(&self) -> usize {
        self.parts.len()
    }

    /// Composants complétés par des zéros, pour comparer `16` à `16.2.9`.
    pub fn padded(&self) -> [u64; 3] {
        let mut out = [0; 3];
        for (slot, part) in out.iter_mut().zip(&self.parts) {
            *slot = *part;
        }
        out
    }

    pub fn same_variant(&self, prefix: &str, suffix: &str) -> bool {
        self.prefix == prefix && self.suffix == suffix
    }
}

/// `latest`, avec ou sans variante : `alpine-latest`, `latest-amd64`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatestTag {
    pub prefix: String,
    pub suffix: String,
}

/// Nature d'un tag déclaré.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclaredTag {
    Latest(LatestTag),
    Numeric(TagVersion),
    /// Alias opaque (`stable`) ou structure non interprétable de façon fiable.
    Opaque,
}

pub fn classify_tag(tag: &str) -> DeclaredTag {
    if let Some(latest) = parse_latest(tag) {
        return DeclaredTag::Latest(latest);
    }
    match parse_tag(tag) {
        Some(version) => DeclaredTag::Numeric(version),
        None => DeclaredTag::Opaque,
    }
}

fn is_separator(c: char) -> bool {
    matches!(c, '-' | '_')
}

/// Reconnaît `latest`, `<variante>-latest` et `latest-<variante>`.
pub fn parse_latest(tag: &str) -> Option<LatestTag> {
    if tag == "latest" {
        return Some(LatestTag {
            prefix: String::new(),
            suffix: String::new(),
        });
    }
    if let Some(prefix) = tag.strip_suffix("latest") {
        if prefix.len() > 1 && prefix.ends_with(is_separator) {
            return Some(LatestTag {
                prefix: prefix.to_string(),
                suffix: String::new(),
            });
        }
    }
    if let Some(suffix) = tag.strip_prefix("latest") {
        if suffix.len() > 1 && suffix.starts_with(is_separator) {
            return Some(LatestTag {
                prefix: String::new(),
                suffix: suffix.to_string(),
            });
        }
    }
    None
}

/// Scanne `[v]X[.Y[.Z]]` au début de `rest` ; renvoie (v, composants, reste).
fn scan_version(rest: &str) -> Option<(bool, Vec<u64>, &str)> {
    let (has_v, body) = match rest.strip_prefix('v') {
        Some(body) => (true, body),
        None => (false, rest),
    };
    let bytes = body.as_bytes();
    let mut parts = Vec::new();
    let mut index = 0;
    loop {
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if start == index {
            return None;
        }
        parts.push(body[start..index].parse::<u64>().ok()?);
        let continues =
            index + 1 < bytes.len() && bytes[index] == b'.' && bytes[index + 1].is_ascii_digit();
        if !continues {
            break;
        }
        if parts.len() == 3 {
            // Quatre composants ou plus : hors du format reconnu.
            return None;
        }
        index += 1;
    }
    Some((has_v, parts, &body[index..]))
}

/// Préfixes des tags qui désignent une révision de code (empreinte de commit) et non une version.
fn is_revision_prefix(prefix: &str) -> bool {
    let name = prefix
        .trim_end_matches(is_separator)
        .rsplit(is_separator)
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "sha" | "sha1" | "sha256" | "git" | "commit" | "rev" | "revision" | "build"
    )
}

/// Analyse un tag numérique d'un à trois composants ; `None` pour tout autre tag (non comparable).
pub fn parse_tag(raw: &str) -> Option<TagVersion> {
    let mut starts = vec![0];
    starts.extend(
        raw.char_indices()
            .filter(|(_, c)| is_separator(*c))
            .map(|(i, c)| i + c.len_utf8()),
    );
    for start in starts {
        let Some((has_v, parts, suffix)) = scan_version(&raw[start..]) else {
            continue;
        };
        if !(suffix.is_empty() || suffix.starts_with(['-', '_', '+'])) || suffix.len() == 1 {
            continue;
        }
        // Un identifiant de commit (`sha-7598620`, `git-…`) contient des chiffres mais n'est pas une version : jamais comparé.
        if is_revision_prefix(&raw[..start]) {
            return None;
        }
        return Some(TagVersion {
            raw: raw.to_string(),
            prefix: raw[..start].to_string(),
            has_v,
            parts,
            suffix: suffix.to_string(),
        });
    }
    None
}

/// Tag publié par un registre, avec sa date de publication quand elle est connue et fiable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryTag {
    pub name: String,
    pub published_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Eligibility {
    Eligible,
    /// Au-delà de la règle `max_update`.
    PolicyBlocked,
    /// Publié depuis moins que l'âge minimal.
    TooRecent {
        eligible_at: DateTime<Utc>,
    },
    /// Éligible, mais la date de publication est inconnue ou incertaine : avertissement, pas d'exclusion.
    AgeUnknown,
}

impl Eligibility {
    pub fn is_suggestable(&self) -> bool {
        matches!(self, Self::Eligible | Self::AgeUnknown)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionOption {
    pub tag: String,
    pub published_at: Option<DateTime<Utc>>,
    pub eligibility: Eligibility,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionStatus {
    UpdateAvailable,
    UpToDate,
    /// Des versions plus récentes existent, mais toutes dépassent la règle `max_update`.
    PolicyBlocked,
    /// Une version autorisée par la règle existe, mais elle est trop récente.
    AgeBlocked,
    /// Tag opaque, ou aucun tag de la même variante dans le registre.
    NotComparable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Selection {
    pub status: SelectionStatus,
    /// Meilleure version trouvée sans restriction de politique ni d'âge.
    pub best_overall: Option<VersionOption>,
    /// Meilleure version autorisée par la politique et l'âge minimal.
    pub suggested: Option<VersionOption>,
    /// Tag plus précis de même variante prolongeant une déclaration à moins de trois composants.
    pub more_precise: Option<VersionOption>,
    /// `latest` avec une politique `minor`/`patch` : la version de départ est inconnue, la restriction n'est pas vérifiable.
    pub policy_unverifiable: bool,
    /// Le registre publie au moins un tag de la variante attendue.
    pub variant_found: bool,
}

pub struct SelectionInput<'a> {
    pub declared_tag: &'a str,
    pub policy: DockerImageUpdatePolicy,
    pub min_age: Duration,
    pub now: DateTime<Utc>,
    pub tags: &'a [RegistryTag],
}

struct Candidate {
    version: TagVersion,
    published_at: Option<DateTime<Utc>>,
}

fn policy_depth(policy: DockerImageUpdatePolicy) -> Option<usize> {
    match policy {
        DockerImageUpdatePolicy::Major => Some(0),
        DockerImageUpdatePolicy::Minor => Some(1),
        DockerImageUpdatePolicy::Patch => Some(2),
        DockerImageUpdatePolicy::None => None,
    }
}

fn age_eligibility(
    published_at: Option<DateTime<Utc>>,
    min_age: Duration,
    now: DateTime<Utc>,
) -> Eligibility {
    if min_age <= Duration::zero() {
        return Eligibility::Eligible;
    }
    match published_at {
        None => Eligibility::AgeUnknown,
        Some(published) => match published.checked_add_signed(min_age) {
            Some(eligible_at) if now < eligible_at => Eligibility::TooRecent { eligible_at },
            _ => Eligibility::Eligible,
        },
    }
}

/// Clé de classement : précision, puis version numérique, puis forme (`v`) préférée, puis tag le plus court.
fn rank_key(
    candidate: &Candidate,
    prefer_v: bool,
) -> (usize, [u64; 3], bool, Reverse<(usize, String)>) {
    (
        candidate.version.precision(),
        candidate.version.padded(),
        candidate.version.has_v == prefer_v,
        Reverse((candidate.version.raw.len(), candidate.version.raw.clone())),
    )
}

fn best<'a>(
    candidates: impl IntoIterator<Item = &'a Candidate>,
    prefer_v: bool,
) -> Option<&'a Candidate> {
    candidates
        .into_iter()
        .max_by_key(|candidate| rank_key(candidate, prefer_v))
}

/// Sélectionne la suggestion pour un tag déclaré (section 5.2 à 5.4).
pub fn select_version(input: &SelectionInput<'_>) -> Selection {
    let declared = classify_tag(input.declared_tag);
    let empty = |variant_found| Selection {
        status: SelectionStatus::NotComparable,
        best_overall: None,
        suggested: None,
        more_precise: None,
        policy_unverifiable: false,
        variant_found,
    };
    let (prefix, suffix, current, prefer_v) = match &declared {
        DeclaredTag::Opaque => return empty(false),
        DeclaredTag::Latest(latest) => (latest.prefix.clone(), latest.suffix.clone(), None, false),
        DeclaredTag::Numeric(current) => (
            current.prefix.clone(),
            current.suffix.clone(),
            Some(current),
            current.has_v,
        ),
    };
    let variant: Vec<Candidate> = input
        .tags
        .iter()
        .filter_map(|tag| {
            parse_tag(&tag.name)
                .filter(|version| version.same_variant(&prefix, &suffix))
                .map(|version| Candidate {
                    version,
                    published_at: tag.published_at,
                })
        })
        .collect();
    if variant.is_empty() {
        return empty(false);
    }
    // Aucune régression : seule une version strictement plus récente, ou égale mais plus précise, est proposable.
    let newer: Vec<&Candidate> = variant
        .iter()
        .filter(|candidate| match current {
            None => true,
            Some(current) => {
                let (new, old) = (candidate.version.padded(), current.padded());
                new > old || (new == old && candidate.version.precision() > current.precision())
            }
        })
        .collect();
    let policy_unverifiable = current.is_none()
        && matches!(
            input.policy,
            DockerImageUpdatePolicy::Minor | DockerImageUpdatePolicy::Patch
        );
    let eligibility_of = |candidate: &Candidate| -> Eligibility {
        if let (Some(current), Some(depth)) = (current, policy_depth(input.policy)) {
            let fixed = depth.min(current.parts.len());
            if candidate.version.padded()[..fixed] != current.padded()[..fixed] {
                return Eligibility::PolicyBlocked;
            }
        } else if current.is_some() {
            return Eligibility::PolicyBlocked;
        }
        age_eligibility(candidate.published_at, input.min_age, input.now)
    };
    let option = |candidate: &Candidate| VersionOption {
        tag: candidate.version.raw.clone(),
        published_at: candidate.published_at,
        eligibility: eligibility_of(candidate),
    };
    let best_overall = best(newer.iter().copied(), prefer_v).map(option);
    let suggested = best(
        newer
            .iter()
            .copied()
            .filter(|candidate| eligibility_of(candidate).is_suggestable()),
        prefer_v,
    )
    .map(option);
    let more_precise = current
        .filter(|current| current.precision() < 3)
        .and_then(|current| {
            best(
                variant.iter().filter(|candidate| {
                    candidate.version.precision() > current.precision()
                        && candidate.version.parts[..current.precision()] == current.parts[..]
                }),
                prefer_v,
            )
        })
        .map(option);
    let status = if suggested.is_some() {
        SelectionStatus::UpdateAvailable
    } else if newer.is_empty() {
        SelectionStatus::UpToDate
    } else if newer
        .iter()
        .any(|candidate| matches!(eligibility_of(candidate), Eligibility::TooRecent { .. }))
    {
        SelectionStatus::AgeBlocked
    } else {
        SelectionStatus::PolicyBlocked
    };
    Selection {
        status,
        best_overall,
        suggested,
        more_precise,
        policy_unverifiable,
        variant_found: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        "2026-01-10T12:00:00Z".parse().unwrap()
    }

    fn tags(names: &[&str]) -> Vec<RegistryTag> {
        names
            .iter()
            .map(|name| RegistryTag {
                name: (*name).to_string(),
                published_at: Some(now() - Duration::days(30)),
            })
            .collect()
    }

    fn select(declared: &str, policy: DockerImageUpdatePolicy, tags: &[RegistryTag]) -> Selection {
        select_version(&SelectionInput {
            declared_tag: declared,
            policy,
            min_age: Duration::days(2),
            now: now(),
            tags,
        })
    }

    #[test]
    fn reconnait_un_a_trois_composants_avec_v_prefixe_et_suffixe() {
        for (raw, parts, prefix, suffix, has_v) in [
            ("1", vec![1], "", "", false),
            ("1.2", vec![1, 2], "", "", false),
            ("v1.2.3", vec![1, 2, 3], "", "", true),
            ("v1.106.6", vec![1, 106, 6], "", "", true),
            ("alpine-v1.2.3", vec![1, 2, 3], "alpine-", "", true),
            ("1.2.3-amd64", vec![1, 2, 3], "", "-amd64", false),
            ("16.2-alpine3.19", vec![16, 2], "", "-alpine3.19", false),
        ] {
            let tag = parse_tag(raw).unwrap_or_else(|| panic!("{raw} devrait être reconnu"));
            assert_eq!(tag.parts, parts, "{raw}");
            assert_eq!(
                (tag.prefix.as_str(), tag.suffix.as_str(), tag.has_v),
                (prefix, suffix, has_v),
                "{raw}"
            );
            assert_eq!(tag.raw, raw);
        }
    }

    #[test]
    fn refuse_les_tags_opaques_ou_a_plus_de_trois_composants() {
        for raw in [
            "stable",
            "latest",
            "1.2.3.4",
            "rc1",
            "1.2.3rc1",
            "",
            "v",
            "1.",
            "99999999999999999999999",
        ] {
            assert!(parse_tag(raw).is_none() || raw == "latest", "{raw}");
        }
        assert!(parse_tag("latest").is_none());
    }

    #[test]
    fn reconnait_latest_et_ses_variantes() {
        assert!(
            matches!(classify_tag("latest"), DeclaredTag::Latest(l) if l.prefix.is_empty() && l.suffix.is_empty())
        );
        assert!(
            matches!(classify_tag("alpine-latest"), DeclaredTag::Latest(l) if l.prefix == "alpine-" && l.suffix.is_empty())
        );
        assert!(
            matches!(classify_tag("latest-amd64"), DeclaredTag::Latest(l) if l.suffix == "-amd64" && l.prefix.is_empty())
        );
        assert_eq!(classify_tag("stable"), DeclaredTag::Opaque);
        assert_eq!(classify_tag("notlatest"), DeclaredTag::Opaque);
    }

    #[test]
    fn compare_numeriquement_et_non_comme_du_texte() {
        let result = select(
            "v1.99.6",
            DockerImageUpdatePolicy::Major,
            &tags(&["v1.99.6", "v1.106.6", "v1.100.0"]),
        );
        assert_eq!(result.suggested.unwrap().tag, "v1.106.6");
    }

    #[test]
    fn variante_alpine_acceptee_et_autre_variante_refusee() {
        let result = select(
            "alpine-v1.2",
            DockerImageUpdatePolicy::Major,
            &tags(&["alpine-1.3.4", "slim-1.9.9", "1.8.0", "alpine-1.2"]),
        );
        assert_eq!(result.suggested.unwrap().tag, "alpine-1.3.4");
        let other = select(
            "alpine-v1.2",
            DockerImageUpdatePolicy::Major,
            &tags(&["slim-1.9.9", "1.8.0"]),
        );
        assert_eq!(other.status, SelectionStatus::NotComparable);
        assert!(!other.variant_found);
    }

    #[test]
    fn prefere_la_precision_puis_la_version_sans_regression() {
        let result = select(
            "16.1",
            DockerImageUpdatePolicy::Major,
            &tags(&["16.2.9", "16.3", "16.1"]),
        );
        assert_eq!(result.suggested.unwrap().tag, "16.2.9");
        // Pas de régression : une version plus ancienne n'est jamais proposée.
        let none = select(
            "16.3.1",
            DockerImageUpdatePolicy::Major,
            &tags(&["16.2.9", "16.3.1"]),
        );
        assert_eq!(none.status, SelectionStatus::UpToDate);
        assert!(none.suggested.is_none() && none.best_overall.is_none());
    }

    #[test]
    fn la_politique_limite_la_suggestion_mais_pas_la_meilleure_version_globale() {
        let registry = tags(&["16.2", "16.4.1", "17.1.0"]);
        let result = select("16.2", DockerImageUpdatePolicy::Minor, &registry);
        assert_eq!(result.suggested.as_ref().unwrap().tag, "16.4.1");
        let best = result.best_overall.unwrap();
        assert_eq!(best.tag, "17.1.0");
        assert_eq!(best.eligibility, Eligibility::PolicyBlocked);
        let patch = select(
            "16.2.1",
            DockerImageUpdatePolicy::Patch,
            &tags(&["16.2.1", "16.2.5", "16.3.0"]),
        );
        assert_eq!(patch.suggested.unwrap().tag, "16.2.5");
        let blocked = select(
            "16.4.1",
            DockerImageUpdatePolicy::Minor,
            &tags(&["16.4.1", "17.0.0"]),
        );
        assert_eq!(blocked.status, SelectionStatus::PolicyBlocked);
        let none = select(
            "16.4.1",
            DockerImageUpdatePolicy::None,
            &tags(&["16.4.1", "16.5.0"]),
        );
        assert!(none.suggested.is_none());
    }

    #[test]
    fn l_age_minimal_exclut_a_la_limite_exacte_elle_est_eligible() {
        let mut registry = tags(&["1.0.0"]);
        registry.push(RegistryTag {
            name: "1.1.0".into(),
            published_at: Some(now() - Duration::hours(47)),
        });
        registry.push(RegistryTag {
            name: "1.0.5".into(),
            published_at: Some(now() - Duration::hours(48)),
        });
        let result = select("1.0.0", DockerImageUpdatePolicy::Major, &registry);
        // 1.1.0 a 47 h : trop récent ; 1.0.5 a exactement 48 h : éligible.
        assert_eq!(result.suggested.as_ref().unwrap().tag, "1.0.5");
        let best = result.best_overall.unwrap();
        assert_eq!(best.tag, "1.1.0");
        assert_eq!(
            best.eligibility,
            Eligibility::TooRecent {
                eligible_at: now() + Duration::hours(1)
            }
        );
    }

    #[test]
    fn une_surcharge_d_age_et_la_desactivation_sont_prises_en_compte() {
        let registry = vec![RegistryTag {
            name: "1.1.0".into(),
            published_at: Some(now() - Duration::days(3)),
        }];
        let strict = select_version(&SelectionInput {
            declared_tag: "1.0.0",
            policy: DockerImageUpdatePolicy::Major,
            min_age: Duration::days(7),
            now: now(),
            tags: &registry,
        });
        assert_eq!(strict.status, SelectionStatus::AgeBlocked);
        assert!(strict.suggested.is_none());
        let off = select_version(&SelectionInput {
            declared_tag: "1.0.0",
            policy: DockerImageUpdatePolicy::Major,
            min_age: Duration::zero(),
            now: now(),
            tags: &registry,
        });
        assert_eq!(off.suggested.unwrap().tag, "1.1.0");
    }

    #[test]
    fn une_date_inconnue_avertit_sans_exclure() {
        let registry = vec![RegistryTag {
            name: "1.1.0".into(),
            published_at: None,
        }];
        let result = select("1.0.0", DockerImageUpdatePolicy::Major, &registry);
        let suggested = result.suggested.unwrap();
        assert_eq!(suggested.eligibility, Eligibility::AgeUnknown);
    }

    #[test]
    fn prefere_la_forme_avec_ou_sans_v_de_la_declaration() {
        let registry = tags(&["v1.3.4", "1.3.4", "v1.0"]);
        assert_eq!(
            select("v1.2", DockerImageUpdatePolicy::Major, &registry)
                .suggested
                .unwrap()
                .tag,
            "v1.3.4"
        );
        assert_eq!(
            select("1.2", DockerImageUpdatePolicy::Major, &registry)
                .suggested
                .unwrap()
                .tag,
            "1.3.4"
        );
        // Pour `latest`, la forme sans v est préférée.
        assert_eq!(
            select("latest", DockerImageUpdatePolicy::Major, &registry)
                .suggested
                .unwrap()
                .tag,
            "1.3.4"
        );
        // Une forme non préférée reste proposable si elle est la seule.
        assert_eq!(
            select("latest", DockerImageUpdatePolicy::Major, &tags(&["v1.3.4"]))
                .suggested
                .unwrap()
                .tag,
            "v1.3.4"
        );
        assert_eq!(
            select("1.2", DockerImageUpdatePolicy::Major, &tags(&["v1.3.4"]))
                .suggested
                .unwrap()
                .tag,
            "v1.3.4"
        );
    }

    #[test]
    fn avertit_d_une_precision_possible_seulement_si_un_tag_prolonge_la_declaration() {
        let with = select(
            "1.2",
            DockerImageUpdatePolicy::Major,
            &tags(&["1.2", "1.2.7", "1.3.4"]),
        );
        assert_eq!(with.more_precise.unwrap().tag, "1.2.7");
        let without = select(
            "1.2",
            DockerImageUpdatePolicy::Major,
            &tags(&["1.2", "1.3.4"]),
        );
        assert!(without.more_precise.is_none());
        let major = select(
            "1",
            DockerImageUpdatePolicy::Major,
            &tags(&["1", "1.2", "1.2.7", "2.0.0"]),
        );
        assert_eq!(major.more_precise.unwrap().tag, "1.2.7");
        let full = select(
            "1.2.3",
            DockerImageUpdatePolicy::Major,
            &tags(&["1.2.3", "1.2.4"]),
        );
        assert!(full.more_precise.is_none());
    }

    #[test]
    fn la_precision_possible_est_distincte_de_l_age_et_de_la_politique() {
        let mut registry = tags(&["1.2"]);
        registry.push(RegistryTag {
            name: "1.2.7".into(),
            published_at: Some(now() - Duration::hours(1)),
        });
        let result = select("1.2", DockerImageUpdatePolicy::Patch, &registry);
        let precise = result.more_precise.unwrap();
        assert_eq!(precise.tag, "1.2.7");
        assert!(matches!(precise.eligibility, Eligibility::TooRecent { .. }));
    }

    #[test]
    fn latest_conserve_la_variante_et_signale_la_politique_non_verifiable() {
        let registry = tags(&[
            "1.4.0",
            "alpine-1.4.0",
            "alpine-1.5.2",
            "1.5.0-amd64",
            "1.3.0-amd64",
        ]);
        assert_eq!(
            select("latest", DockerImageUpdatePolicy::Major, &registry)
                .suggested
                .unwrap()
                .tag,
            "1.4.0"
        );
        assert_eq!(
            select("alpine-latest", DockerImageUpdatePolicy::Major, &registry)
                .suggested
                .unwrap()
                .tag,
            "alpine-1.5.2"
        );
        assert_eq!(
            select("latest-amd64", DockerImageUpdatePolicy::Major, &registry)
                .suggested
                .unwrap()
                .tag,
            "1.5.0-amd64"
        );
        let postgres = select(
            "latest",
            DockerImageUpdatePolicy::Minor,
            &tags(&["16.4", "17.2"]),
        );
        assert!(postgres.policy_unverifiable);
        assert_eq!(postgres.suggested.unwrap().tag, "17.2");
        assert!(!select("latest", DockerImageUpdatePolicy::Major, &registry).policy_unverifiable);
    }

    #[test]
    fn une_empreinte_de_commit_n_est_pas_une_version() {
        assert!(parse_tag("sha-7598620").is_none());
        assert!(parse_tag("sha256-0367246").is_none());
        assert!(parse_tag("main-sha-7598620").is_none());
        let result = select(
            "latest",
            DockerImageUpdatePolicy::Major,
            &tags(&["sha-7598620", "sha-0367246", "latest"]),
        );
        assert!(result.suggested.is_none(), "{result:?}");
    }

    #[test]
    fn un_tag_opaque_n_est_jamais_compare() {
        let result = select("stable", DockerImageUpdatePolicy::Major, &tags(&["1.0.0"]));
        assert_eq!(result.status, SelectionStatus::NotComparable);
    }

    #[test]
    fn departage_deterministe_des_zeros_initiaux() {
        let result = select(
            "1.0.0",
            DockerImageUpdatePolicy::Major,
            &tags(&["1.02.0", "1.2.0"]),
        );
        assert_eq!(result.suggested.unwrap().tag, "1.2.0");
    }
}
