use std::fmt;
use zeroize::Zeroize;

/// Valeur confidentielle (secret de client, jeton d'accès) : jamais affichée ni journalisée, effacée de la mémoire à la libération.
/// Pas de `Serialize` : un secret ne sort jamais dans une réponse ni dans la base.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(valeur: impl Into<String>) -> Self {
        Secret(valeur.into())
    }
    /// Valeur en clair : à n'utiliser qu'au moment de l'envoyer à son destinataire (en-tête, corps de requête).
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Comparaison en temps constant (état « ok / divergent » des secrets, étapes suivantes).
    pub fn constant_time_eq(&self, autre: &Secret) -> bool {
        let (a, b) = (self.0.as_bytes(), autre.0.as_bytes());
        let mut diff = a.len() ^ b.len();
        for i in 0..a.len().max(b.len()) {
            diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
        }
        diff == 0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(«masqué»)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("«masqué»")
    }
}

#[cfg(test)]
mod tests {
    use super::Secret;

    #[test]
    fn jamais_affiche() {
        let s = Secret::new("sentinelle-super-secrete");
        for texte in [format!("{s:?}"), format!("{s}"), format!("{:#?}", Some(&s))] {
            assert!(!texte.contains("sentinelle"), "{texte}");
        }
        assert_eq!(s.expose(), "sentinelle-super-secrete");
    }

    #[test]
    fn comparaison() {
        let a = Secret::new("abc");
        assert!(a.constant_time_eq(&Secret::new("abc")));
        assert!(!a.constant_time_eq(&Secret::new("abd")));
        assert!(!a.constant_time_eq(&Secret::new("abcd")));
    }
}
