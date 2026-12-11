//! CSV machine du rapport : le même octet pour octet en toute langue (aucun texte rendu, aucune
//! date), UTF-8 sans BOM, séparateur `,`, fin de ligne `\n`, point décimal.
//!
//! Colonnes ([`HEADER`]) : `seq`, `run`, `severity` (`error`, `warning`, `info`), `family`
//! (`file`, `transport`, `video`, `decode`, `tr101290`, `syntax` : noms du contrat),
//! `sub_family`, `video` et `decode_idx` (image du message, `ReportRow::frame`), `offset`
//! (octet), `pid`, `packet`, `program`, `arrival_s` (ticks de 27 MHz en secondes, 9 décimales),
//! `id` (identifiant Fluent) et `params` (`nom=valeur` séparés par `;`, noms triés ; PID en
//! décimal). Un champ absent est vide ; un champ qui contient `,`, `"`, `\n` ou `\r` est mis
//! entre guillemets (guillemet doublé).

use std::fmt::Write as _;

use crate::api::{FamilyName, MsgRef, ParamValue, ReportRow, Severity};

/// Ligne d'en-tête (sans fin de ligne).
pub(crate) const HEADER: &str = concat!(
    "seq,run,severity,family,sub_family,video,decode_idx,offset,",
    "pid,packet,program,arrival_s,id,params"
);

/// Ticks par seconde de l'horloge de 27 MHz.
const TICKS_PER_SECOND: i128 = 27_000_000;

pub(crate) fn severity_name(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

pub(crate) fn family_name(f: FamilyName) -> &'static str {
    match f {
        FamilyName::File => "file",
        FamilyName::Transport => "transport",
        FamilyName::Video => "video",
        FamilyName::Decode => "decode",
        FamilyName::Tr101290 => "tr101290",
        FamilyName::Syntax => "syntax",
    }
}

/// `ticks` (27 MHz) en secondes, 9 décimales, point décimal, arrondi au plus proche.
pub(crate) fn seconds(ticks: i64) -> String {
    let nanos = i128::from(ticks).unsigned_abs() * 1_000_000_000;
    let divisor = TICKS_PER_SECOND.unsigned_abs();
    let nanos = (nanos + divisor / 2) / divisor;
    let sign = if ticks < 0 { "-" } else { "" };
    format!(
        "{sign}{}.{:09}",
        nanos / 1_000_000_000,
        nanos % 1_000_000_000
    )
}

fn param_text(v: &ParamValue) -> String {
    match v {
        ParamValue::Int(i) => i.to_string(),
        ParamValue::UInt(u) => u.to_string(),
        ParamValue::Pid(p) => p.to_string(),
        ParamValue::Text(t) => t.clone(),
    }
}

/// `nom=valeur` séparés par `;`, noms triés.
pub(crate) fn params(m: &MsgRef) -> String {
    let mut sorted: Vec<&(String, ParamValue)> = m.params.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted
        .iter()
        .map(|(k, v)| format!("{k}={}", param_text(v)))
        .collect::<Vec<_>>()
        .join(";")
}

/// Ajoute le champ `value` à `out`, entre guillemets s'il le faut.
pub(crate) fn field(out: &mut String, value: &str) {
    if value.contains([',', '"', '\n', '\r']) {
        out.push('"');
        out.push_str(&value.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(value);
    }
}

fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(String::new, |v| v.to_string())
}

/// Ligne du message `r`, fin de ligne comprise.
pub(crate) fn row(out: &mut String, r: &ReportRow) {
    let _ = write!(
        out,
        "{},{},{},{},",
        r.seq,
        r.run,
        severity_name(r.severity),
        family_name(r.family)
    );
    field(out, &r.sub_family);
    let _ = write!(
        out,
        ",{},{},{},{},{},{},{},",
        opt(r.frame.map(|f| f.video)),
        opt(r.frame.map(|f| f.decode_idx)),
        opt(r.offset),
        opt(r.pid),
        opt(r.packet),
        opt(r.program),
        r.arrival.map_or_else(String::new, seconds),
    );
    field(out, &r.description.id);
    out.push(',');
    field(out, &params(&r.description));
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::FrameRef;

    fn sample() -> ReportRow {
        ReportRow {
            seq: 12,
            run: 3,
            severity: Severity::Warning,
            family: FamilyName::Tr101290,
            sub_family: "p1".to_owned(),
            indicator: None,
            tr_priority: None,
            frame: Some(FrameRef {
                video: 256,
                decode_idx: 7,
                pres_idx: Some(5),
            }),
            offset: Some(1_880),
            description: MsgRef {
                id: "ts-cc-gap".to_owned(),
                params: vec![
                    ("pid".to_owned(), ParamValue::Pid(257)),
                    ("got".to_owned(), ParamValue::Int(-5)),
                    ("expected".to_owned(), ParamValue::UInt(3)),
                ],
            },
            pid: Some(257),
            packet: Some(10),
            program: Some(1),
            arrival: Some(27_000_000 + 13_500_000),
            cause: None,
        }
    }

    #[test]
    fn row_has_every_column_in_header_order() {
        let mut out = String::new();
        row(&mut out, &sample());
        assert_eq!(
            out,
            concat!(
                "12,3,warning,tr101290,p1,256,7,1880,257,10,1,1.500000000,",
                "ts-cc-gap,expected=3;got=-5;pid=257\n"
            )
        );
        assert_eq!(HEADER.split(',').count(), out.trim_end().split(',').count());
        let global = ReportRow {
            frame: None,
            offset: None,
            pid: None,
            packet: None,
            program: None,
            arrival: None,
            description: MsgRef {
                id: "file-short".to_owned(),
                params: Vec::new(),
            },
            ..sample()
        };
        let mut out = String::new();
        row(&mut out, &global);
        assert_eq!(out, "12,3,warning,tr101290,p1,,,,,,,,file-short,\n");
    }

    #[test]
    fn seconds_have_nine_decimals_and_a_point() {
        assert_eq!(seconds(0), "0.000000000");
        assert_eq!(seconds(27), "0.000001000");
        assert_eq!(seconds(1), "0.000000037");
        assert_eq!(seconds(2), "0.000000074");
        assert_eq!(seconds(27_000_000 * 3_600), "3600.000000000");
        assert_eq!(seconds(-13_500_000), "-0.500000000");
        assert!(seconds(i64::MAX).contains('.'));
        assert!(seconds(i64::MIN).starts_with('-'));
    }

    #[test]
    fn special_characters_are_quoted() {
        let mut out = String::new();
        field(&mut out, "a,\"b\"\nc");
        assert_eq!(out, "\"a,\"\"b\"\"\nc\"");
        let mut out = String::new();
        field(&mut out, "simple");
        assert_eq!(out, "simple");
        let mut out = String::new();
        field(&mut out, "x\ry");
        assert_eq!(out, "\"x\ry\"");
    }
}
