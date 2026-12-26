//! Durées `xs:duration` et instants `xs:dateTime` du MPD, lus exactement.

/// Durée exacte, en nanosecondes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Nanos(pub u64);

impl Nanos {
    /// Durée en secondes (affichage et calculs approchés).
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn secs_f64(self) -> f64 {
        self.0 as f64 / 1e9
    }
}

/// Instant UTC, en nanosecondes depuis l'époque Unix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    pub unix_ns: i128,
}

const NS_PER_SEC: u64 = 1_000_000_000;

/// Lit une durée `xs:duration` (`PnDTnHnMn.nS`) en nanosecondes exactes (chiffres au-delà de la
/// nanoseconde ignorés).
///
/// # Errors
/// `"calendar"` pour des années ou des mois (`P1Y`, `P1M`, durée non fixe), `"syntax"` sinon
/// (texte mal formé, durée négative, débordement).
pub fn parse_duration(s: &str) -> Result<Nanos, &'static str> {
    let s = s.trim();
    let rest = s.strip_prefix('P').ok_or("syntax")?;
    let (date, time) = match rest.split_once('T') {
        Some((d, t)) if !t.is_empty() => (d, Some(t)),
        Some(_) => return Err("syntax"),
        None => (rest, None),
    };
    if date.is_empty() && time.is_none() {
        return Err("syntax");
    }
    let mut total: u64 = 0;
    let mut add = |v: u64| -> Result<(), &'static str> {
        total = total.checked_add(v).ok_or("syntax")?;
        Ok(())
    };
    for (num, unit) in components(date)? {
        let (int, frac) = number(num)?;
        if frac != 0 {
            return Err("syntax");
        }
        match unit {
            'Y' | 'M' => return Err("calendar"),
            'W' => add(int.checked_mul(7 * 86_400 * NS_PER_SEC).ok_or("syntax")?)?,
            'D' => add(int.checked_mul(86_400 * NS_PER_SEC).ok_or("syntax")?)?,
            _ => return Err("syntax"),
        }
    }
    if let Some(time) = time {
        let comps = components(time)?;
        if comps.is_empty() {
            return Err("syntax");
        }
        for (num, unit) in comps {
            let (int, frac) = number(num)?;
            let scale = match unit {
                'H' => 3_600 * NS_PER_SEC,
                'M' => 60 * NS_PER_SEC,
                'S' => NS_PER_SEC,
                _ => return Err("syntax"),
            };
            if frac != 0 && unit != 'S' {
                return Err("syntax");
            }
            add(int.checked_mul(scale).ok_or("syntax")?)?;
            add(frac)?;
        }
    }
    Ok(Nanos(total))
}

/// Découpe `12H3M` en `[("12", 'H'), ("3", 'M')]`.
fn components(s: &str) -> Result<Vec<(&str, char)>, &'static str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in s.char_indices() {
        if c.is_ascii_digit() || c == '.' {
            continue;
        }
        if i == start || !c.is_ascii_uppercase() {
            return Err("syntax");
        }
        out.push((&s[start..i], c));
        start = i + 1;
    }
    if start != s.len() {
        return Err("syntax");
    }
    Ok(out)
}

/// Partie entière et fraction en nanosecondes de `3.5` (`(3, 500_000_000)`).
fn number(s: &str) -> Result<(u64, u64), &'static str> {
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    if int.is_empty() && frac.is_empty() {
        return Err("syntax");
    }
    if !int.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return Err("syntax");
    }
    let int = if int.is_empty() {
        0
    } else {
        int.parse::<u64>().map_err(|_| "syntax")?
    };
    let mut ns = 0u64;
    for (i, b) in frac.bytes().take(9).enumerate() {
        ns += u64::from(b - b'0') * 10u64.pow(8 - u32::try_from(i).unwrap_or(8));
    }
    Ok((int, ns))
}

#[allow(clippy::many_single_char_names)]
/// Lit un instant `xs:dateTime` (`2026-12-24T13:00:00.5Z`, fuseau `Z`, `±hh:mm` ou absent : UTC).
///
/// # Errors
/// `"syntax"` si le texte est mal formé.
pub fn parse_datetime(s: &str) -> Result<DateTime, &'static str> {
    let s = s.trim();
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| -> Result<i64, &'static str> {
        let t = s.get(r).ok_or("syntax")?;
        if t.is_empty() || !t.bytes().all(|c| c.is_ascii_digit()) {
            return Err("syntax");
        }
        t.parse::<i64>().map_err(|_| "syntax")
    };
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return Err("syntax");
    }
    let (y, mo, d) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let (h, mi, sec) = (digits(11..13)?, digits(14..16)?, digits(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 24 || mi > 59 || sec > 60 {
        return Err("syntax");
    }
    let mut i = 19;
    let mut frac_ns: i128 = 0;
    if b.get(i) == Some(&b'.') {
        let start = i + 1;
        i = start;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return Err("syntax");
        }
        let (_, ns) = number(&format!("0.{}", &s[start..i]))?;
        frac_ns = i128::from(ns);
    }
    // Comparaisons sur les octets : le texte n'est pas sûr (aucune tranche hors d'une frontière
    // de caractère ; `digits` passe par `str::get`).
    let tz = &b[i..];
    let offset_s: i64 = match tz {
        b"" | b"Z" => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let v = digits(i + 1..i + 3)? * 3600 + digits(i + 4..i + 6)? * 60;
            if *sign == b'-' { -v } else { v }
        }
        _ => return Err("syntax"),
    };
    let days = days_from_civil(y, mo, d);
    let secs = days * 86_400 + h * 3600 + mi * 60 + sec - offset_s;
    Ok(DateTime {
        unix_ns: i128::from(secs) * 1_000_000_000 + frac_ns,
    })
}

/// Instant en `AAAA-MM-JJThh:mm:ssZ` (secondes tronquées ; algorithme de H. Hinnant).
#[allow(clippy::many_single_char_names)]
#[must_use]
pub fn format_datetime(t: DateTime) -> String {
    let secs = i64::try_from(t.unix_ns.div_euclid(1_000_000_000)).unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}

/// Jours depuis le 1970-01-01 (algorithme de H. Hinnant).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datetime() {
        assert_eq!(parse_datetime("1970-01-01T00:00:00Z").unwrap().unix_ns, 0);
        assert_eq!(
            parse_datetime("2026-12-24T13:00:00.5+01:00")
                .unwrap()
                .unix_ns,
            1_798_113_600_500_000_000
        );
        assert!(parse_datetime("2026-12-24").is_err());
        // Fuseau non ASCII de 6 octets : refusé sans panique (revue C1).
        assert_eq!(
            parse_datetime("2026-12-24T13:00:00+0\u{e9}:0"),
            Err("syntax")
        );
        assert_eq!(
            parse_datetime("2026-12-24T13:00:00+\u{20ac}00"),
            Err("syntax")
        );
        assert_eq!(parse_datetime("2026-12-24T13:00:0\u{e9}Z"), Err("syntax"));
        assert_eq!(parse_datetime("2026-12-24T13:00:00.\u{e9}"), Err("syntax"));
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("PT2.0S"), Ok(Nanos(2_000_000_000)));
        assert_eq!(parse_duration("P1W"), Ok(Nanos(604_800 * NS_PER_SEC)));
        assert_eq!(parse_duration("P1M"), Err("calendar"));
        assert_eq!(parse_duration("PT1M"), Ok(Nanos(60 * NS_PER_SEC)));
        assert_eq!(parse_duration("P"), Err("syntax"));
        assert_eq!(parse_duration("PT"), Err("syntax"));
        assert_eq!(parse_duration("-PT1S"), Err("syntax"));
    }
}
