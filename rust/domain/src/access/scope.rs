//! Périmètres (§3.2) : nom exact d'une stack principale, ou `tous` explicite.

use std::collections::BTreeSet;
use std::fmt;

/// Valeur réservée pour l'affectation explicite à tous les périmètres.
pub const ALL_KEYWORD: &str = "tous";

/// Nom exact d'une stack principale. Jamais une sous-stack, jamais le mot réservé `tous` (quelle qu'en soit la casse).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StackName(String);

impl StackName {
    /// Validation stricte : `[A-Za-z0-9][A-Za-z0-9._-]{0,62}`, ni `tous` ni espace, séparateur ou joker.
    pub fn parse(raw: &str) -> Option<StackName> {
        let ok = !raw.is_empty()
            && raw.len() <= 63
            && !raw.eq_ignore_ascii_case(ALL_KEYWORD)
            && raw
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            && raw
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        ok.then(|| StackName(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for StackName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Périmètre d'une affectation. `All` n'existe que par la valeur explicite `tous`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    Stack(StackName),
    All,
}

impl Scope {
    /// Aucune valeur vide, aucune normalisation (casse, espaces) : toute valeur inattendue est refusée.
    pub fn parse(raw: &str) -> Option<Scope> {
        if raw == ALL_KEYWORD {
            return Some(Scope::All);
        }
        StackName::parse(raw).map(Scope::Stack)
    }

    pub fn as_str(&self) -> &str {
        match self {
            Scope::Stack(s) => s.as_str(),
            Scope::All => ALL_KEYWORD,
        }
    }
}

/// Impact d'une ressource ou d'une opération : l'ensemble complet des stacks principales concernées,
/// ou « non résolu » (absent, conflictuel, incomplet). Un ensemble vide est non résolu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Impact {
    Stacks(BTreeSet<StackName>),
    Unresolved,
}

impl Impact {
    pub fn of(stacks: impl IntoIterator<Item = StackName>) -> Impact {
        let set: BTreeSet<_> = stacks.into_iter().collect();
        if set.is_empty() {
            Impact::Unresolved
        } else {
            Impact::Stacks(set)
        }
    }

    pub fn single(stack: StackName) -> Impact {
        Impact::Stacks(BTreeSet::from([stack]))
    }

    pub fn stacks(&self) -> Option<&BTreeSet<StackName>> {
        match self {
            Impact::Stacks(s) => Some(s),
            Impact::Unresolved => None,
        }
    }

    /// Union d'impacts : un seul impact non résolu rend l'ensemble non résolu.
    pub fn union(impacts: impl IntoIterator<Item = Impact>) -> Impact {
        let mut all = BTreeSet::new();
        let mut any = false;
        for i in impacts {
            any = true;
            match i {
                Impact::Stacks(s) => all.extend(s),
                Impact::Unresolved => return Impact::Unresolved,
            }
        }
        if any {
            Impact::of(all)
        } else {
            Impact::Unresolved
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_names_are_exact_and_strict() {
        for ok in [
            "losc",
            "keycloak",
            "a",
            "my-stack",
            "my_stack.v2",
            "RCL",
            "9lives",
        ] {
            assert!(StackName::parse(ok).is_some(), "{ok}");
        }
        for bad in [
            "",
            " losc",
            "losc ",
            "a/b",
            "*",
            "?",
            "-x",
            ".x",
            "tous",
            "losc\n",
            "é",
            "a b",
            "project/losc",
            "losc#api",
            &"a".repeat(64),
        ] {
            assert!(StackName::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn scope_all_only_from_explicit_keyword() {
        assert_eq!(Scope::parse("tous"), Some(Scope::All));
        assert_eq!(Scope::parse("TOUS"), None);
        assert_eq!(Scope::parse("Tous"), None);
        assert_eq!(Scope::parse(""), None);
        assert_eq!(Scope::parse("*"), None);
        assert_eq!(Scope::parse("losc-site"), Scope::parse("losc-site"));
        assert_ne!(Scope::parse("losc-site"), Scope::parse("losc"));
    }

    #[test]
    fn impact_empty_and_unresolved_union() {
        assert_eq!(Impact::of([]), Impact::Unresolved);
        let a = Impact::single(StackName::parse("a").unwrap());
        let b = Impact::single(StackName::parse("b").unwrap());
        assert_eq!(
            Impact::union([a.clone(), b.clone()])
                .stacks()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            Impact::union([a, Impact::Unresolved, b]),
            Impact::Unresolved
        );
        assert_eq!(Impact::union([]), Impact::Unresolved);
    }
}
