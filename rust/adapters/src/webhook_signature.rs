//! Signature des webhooks GitHub : `X-Hub-Signature-256: sha256=<hex>` = HMAC-SHA256(secret, corps brut).

use sha2::{Digest, Sha256};

const BLOCK: usize = 64;

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Signature attendue, au format de l'en-tête.
pub fn sign(secret: &str, body: &[u8]) -> String {
    format!("sha256={}", hex(&hmac_sha256(secret.as_bytes(), body)))
}

/// Vérifie l'en-tête reçu, en temps constant.
pub fn verify(secret: &str, body: &[u8], header: Option<&str>) -> bool {
    let Some(h) = header else { return false };
    let want = sign(secret, body);
    let (a, b) = (want.as_bytes(), h.trim().as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_rfc_4231_vector() {
        // cas 2 : clé « Jefe »
        let s = sign("Jefe", b"what do ya want for nothing?");
        assert_eq!(
            s,
            "sha256=5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn github_documented_example_and_tampering() {
        // exemple de la documentation GitHub
        let s = sign("It's a Secret to Everybody", b"Hello, World!");
        assert_eq!(
            s,
            "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17"
        );
        assert!(verify(
            "It's a Secret to Everybody",
            b"Hello, World!",
            Some(&s)
        ));
        assert!(!verify(
            "It's a Secret to Everybody",
            b"Hello, World?",
            Some(&s)
        ));
        assert!(!verify("autre", b"Hello, World!", Some(&s)));
        assert!(!verify(
            "It's a Secret to Everybody",
            b"Hello, World!",
            None
        ));
    }

    #[test]
    fn long_keys_are_hashed_first() {
        let long = "k".repeat(100);
        assert_ne!(sign(&long, b"x"), sign(&"k".repeat(64), b"x"));
    }
}
