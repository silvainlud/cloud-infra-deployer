//! Expressions cron à cinq champs et durées (`90s`, `1h30m`, `2j`).

use std::time::Duration;

struct Field {
    name: &'static str,
    min: i64,
    max: i64,
    names: &'static [&'static str],
    names_start: i64,
}

const FIELDS: [Field; 5] = [
    Field {
        name: "minute",
        min: 0,
        max: 59,
        names: &[],
        names_start: 0,
    },
    Field {
        name: "heure",
        min: 0,
        max: 23,
        names: &[],
        names_start: 0,
    },
    Field {
        name: "jour du mois",
        min: 1,
        max: 31,
        names: &[],
        names_start: 0,
    },
    Field {
        name: "mois",
        min: 1,
        max: 12,
        names: &[
            "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
        ],
        names_start: 1,
    },
    Field {
        name: "jour de la semaine",
        min: 0,
        max: 7,
        names: &["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
        names_start: 0,
    },
];

/// Entier décimal sans signe (Go `strconv.Atoi` accepte « +1 » ; le signe est refusé ensuite).
fn atoi(s: &str) -> Option<i64> {
    s.parse::<i64>().ok()
}

impl Field {
    fn value(&self, s: &str) -> Result<i64, String> {
        if let Some(n) = atoi(s) {
            if !s.starts_with('+') && !s.starts_with('-') {
                if n < self.min || n > self.max {
                    return Err(format!(
                        "champ {} : {n} hors de {}-{}",
                        self.name, self.min, self.max
                    ));
                }
                return Ok(n);
            }
        }
        for (i, n) in self.names.iter().enumerate() {
            if n.eq_ignore_ascii_case(s) {
                return Ok(self.names_start + i as i64);
            }
        }
        Err(format!("champ {} : valeur {s:?} invalide", self.name))
    }

    fn validate(&self, field: &str) -> Result<(), String> {
        for part in field.split(',') {
            let (base, step) = match part.split_once('/') {
                Some((b, s)) => (b, Some(s)),
                None => (part, None),
            };
            if let Some(step) = step {
                match atoi(step) {
                    Some(n) if n >= 1 && n <= self.max => {}
                    _ => return Err(format!("champ {} : pas {step:?} invalide", self.name)),
                }
            }
            if base == "*" {
                continue;
            }
            let (a, b) = match base.split_once('-') {
                Some((a, b)) => (a, Some(b)),
                None => (base, None),
            };
            let va = self.value(a)?;
            if let Some(b) = b {
                let vb = self.value(b)?;
                if vb < va {
                    return Err(format!("champ {} : intervalle {base:?} inversé", self.name));
                }
            }
        }
        Ok(())
    }
}

/// Contrôle une expression cron à cinq champs (minute heure jour mois jour-semaine) : listes, intervalles, pas.
pub fn validate_expression(expr: &str) -> Result<(), String> {
    let f: Vec<&str> = expr.split_whitespace().collect();
    if f.len() != 5 || f.join(" ") != expr {
        return Err(format!(
            "cinq champs séparés par un espace attendus (minute heure jour mois jour-semaine), pas {}",
            f.len()
        ));
    }
    for (i, c) in f.iter().enumerate() {
        FIELDS[i].validate(c)?;
    }
    Ok(())
}

/// Lit « 90s », « 1h30m », « 6h », « 2j » ou « 1j12h » (j = 24 h).
pub fn parse_duration(s: &str) -> Result<Duration, String> {
    let bad = || format!("durée {s:?} invalide (exemples : 30m, 1h30m, 2j)");
    if s.is_empty() {
        return Err(bad());
    }
    let b = s.as_bytes();
    let mut i = 0;
    let mut total: u64 = 0;
    // jours : 1 à 4 chiffres puis « j »
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 4 && b.get(digits) == Some(&b'j') {
        total += s[..digits].parse::<u64>().map_err(|_| bad())? * 24 * 3600;
        i = digits + 1;
    }
    let rest = &s[i..];
    let mut n_units = 0;
    let rb = rest.as_bytes();
    let mut j = 0;
    while j < rb.len() {
        let d = rb[j..].iter().take_while(|c| c.is_ascii_digit()).count();
        if d == 0 {
            return Err(bad());
        }
        let n = rest[j..j + d].parse::<u64>().map_err(|_| bad())?;
        let unit = match rb.get(j + d) {
            Some(b'h') => 3600,
            Some(b'm') => 60,
            Some(b's') => 1,
            _ => return Err(bad()),
        };
        total = total
            .checked_add(n.checked_mul(unit).ok_or_else(bad)?)
            .ok_or_else(bad)?;
        n_units += 1;
        j += d + 1;
    }
    if i == 0 && n_units == 0 {
        return Err(bad());
    }
    Ok(Duration::from_secs(total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions() {
        for ok in [
            "* * * * *",
            "*/5 * * * *",
            "0 6 * * 1-5",
            "0,30 8-18/2 1 JAN MON",
            "15 6 * * 7",
        ] {
            assert_eq!(validate_expression(ok), Ok(()), "{ok}");
        }
        for ko in [
            "",
            "* * * *",
            "0 24 * * *",
            "0 0 0 * *",
            "0 0 * 13 *",
            "*/0 * * * *",
            "5-1 * * * *",
            "a * * * *",
            "0  6 * * *",
            "0 6 * * 8",
        ] {
            assert!(validate_expression(ko).is_err(), "{ko:?} : refus attendu");
        }
        assert!(validate_expression("0 0 6 * * *")
            .unwrap_err()
            .contains("cinq champs"));
        assert!(validate_expression("60 6 * * *")
            .unwrap_err()
            .contains("hors de 0-59"));
    }

    #[test]
    fn durations() {
        for (s, secs) in [
            ("90s", 90),
            ("1h30m", 5400),
            ("2j", 172800),
            ("1j12h", 129600),
            ("6h", 21600),
            ("30m", 1800),
        ] {
            assert_eq!(parse_duration(s).unwrap().as_secs(), secs, "{s}");
        }
        for ko in ["", "h", "1", "-5m", "1.5h", "2 h", "1d", "j", "1j1j", "5h2"] {
            assert!(parse_duration(ko).is_err(), "{ko:?} : refus attendu");
        }
    }
}
