use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;

/// Fenêtres fixes d'une minute ; deux compteurs (dépôt, ressource) consommés ensemble.
#[derive(Debug, Default)]
pub struct RateLimiter {
    windows: HashMap<String, (DateTime<Utc>, usize)>,
}

impl RateLimiter {
    /// `Ok(())` si la requête passe, sinon le nombre de secondes avant la prochaine fenêtre.
    pub fn check(
        &mut self,
        now: DateTime<Utc>,
        key1: &str,
        max1: usize,
        key2: &str,
        max2: usize,
    ) -> Result<(), u32> {
        let minute = Duration::minutes(1);
        self.windows.retain(|_, (start, _)| now - *start < minute);
        for k in [key1, key2] {
            self.windows.entry(k.to_string()).or_insert((now, 0));
        }
        let (s1, n1) = self.windows[key1];
        let (s2, n2) = self.windows[key2];
        if n1 >= max1 || n2 >= max2 {
            let mut left = minute - (now - s1);
            let left2 = minute - (now - s2);
            if left2 > left && n2 >= max2 {
                left = left2;
            }
            return Err((left.num_seconds().max(0) + 1) as u32);
        }
        self.windows.get_mut(key1).unwrap().1 += 1;
        self.windows.get_mut(key2).unwrap().1 += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_after_the_limit_then_reopens_with_the_next_window() {
        let t0 = Utc::now();
        let mut l = RateLimiter::default();
        for _ in 0..3 {
            assert!(l.check(t0, "depot:a", 3, "res:x", 10).is_ok());
        }
        let retry = l.check(t0, "depot:a", 3, "res:x", 10).unwrap_err();
        assert!((1..=61).contains(&retry), "{retry}");
        // un autre dépôt n'est pas gêné, la ressource partagée compte pour tous
        assert!(l.check(t0, "depot:b", 3, "res:x", 10).is_ok());
        assert!(l
            .check(t0 + Duration::seconds(61), "depot:a", 3, "res:x", 10)
            .is_ok());
    }

    #[test]
    fn the_resource_counter_also_blocks() {
        let t0 = Utc::now();
        let mut l = RateLimiter::default();
        assert!(l.check(t0, "d1", 5, "r", 2).is_ok());
        assert!(l.check(t0, "d2", 5, "r", 2).is_ok());
        assert!(l.check(t0, "d3", 5, "r", 2).is_err());
    }

    #[test]
    fn a_refused_request_consumes_nothing() {
        let t0 = Utc::now();
        let mut l = RateLimiter::default();
        assert!(l.check(t0, "d", 1, "r", 5).is_ok());
        assert!(l.check(t0, "d", 1, "r", 5).is_err());
        // « r » n'a compté qu'une requête
        for i in 0..4 {
            assert!(l.check(t0, &format!("d{i}"), 5, "r", 5).is_ok());
        }
    }
}
