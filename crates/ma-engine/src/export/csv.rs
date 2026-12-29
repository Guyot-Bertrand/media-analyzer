//! CSV machine du rapport : le même octet pour octet en toute langue (aucun texte rendu, aucune
//! date), UTF-8 sans BOM, séparateur `,`, fin de ligne `\n`, point décimal.
//!
//! Colonnes ([`HEADER`]) : `seq`, `run`, `severity` (`error`, `warning`, `info`), `family`
//! (`file`, `transport`, `video`, `decode`, `tr101290`, `syntax` : noms du contrat),
//! `sub_family`, `video` et `decode_idx` (image du message, `ReportRow::frame`), `offset`
//! (octet), `pid`, `packet`, `program`, `arrival_s` (ticks de 27 MHz en secondes, 9 décimales ;
//! toute heure d'arrivée est estimée d'après les PCR),
//! `id` (identifiant Fluent) et `params` (`nom=valeur` séparés par `;`, noms triés ; PID en
//! décimal ; dans une valeur, `%`, `;` et `=` encodés en `%25`, `%3B`, `%3D`), puis
//! `arrival_source` (ajoutée en dernier, RPT.ARRIVAL.01 : `estimated` si le **contrôle** qui a levé
//! le message dépend de l'heure d'arrivée, estimée ; vide sinon, même avec `arrival_s`). Le CSV
//! n'a pas d'en-tête de fichier : l'origine de l'heure n'y est dite que par cette colonne. Un champ absent
//! est vide ; un champ qui contient `,`, `"`, `\n` ou `\r` est mis entre guillemets (guillemet
//! doublé).

use std::fmt::Write as _;

use crate::api::{ArrivalSource, FamilyName, MsgRef, ParamValue, ReportRow, Severity};

/// Ligne d'en-tête (sans fin de ligne).
pub(crate) const HEADER: &str = concat!(
    "seq,run,severity,family,sub_family,video,decode_idx,offset,",
    "pid,packet,program,arrival_s,id,params,arrival_source"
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
        FamilyName::Hls => "hls",
        FamilyName::Mp4 => "mp4",
        FamilyName::Dash => "dash",
    }
}

pub(crate) fn arrival_source_name(a: ArrivalSource) -> &'static str {
    match a {
        ArrivalSource::Estimated => "estimated",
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

/// Valeur d'un paramètre, `%`, `;` et `=` encodés (`%25`, `%3B`, `%3D`) : la liste `params`
/// se découpe sans ambiguïté (sur `;` puis sur le premier `=`), puis chaque valeur se décode.
pub(crate) fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '%' => out.push_str("%25"),
            ';' => out.push_str("%3B"),
            '=' => out.push_str("%3D"),
            _ => out.push(c),
        }
    }
    out
}

fn param_text(v: &ParamValue) -> String {
    match v {
        ParamValue::Int(i) => i.to_string(),
        ParamValue::UInt(u) => u.to_string(),
        ParamValue::Pid(p) => p.to_string(),
        ParamValue::Text(t) => encode(t),
    }
}

/// Nom de paramètre d'un catalogue (`[a-z0-9_-]`) : ni `;` ni `=` ni `%` à encoder.
pub(crate) fn is_param_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// `nom=valeur` séparés par `;`, noms triés, valeurs encodées ([`encode`]).
pub(crate) fn params(m: &MsgRef) -> String {
    let mut sorted: Vec<&(String, ParamValue)> = m.params.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted
        .iter()
        .map(|(k, v)| {
            debug_assert!(is_param_name(k), "nom de paramètre hors catalogue : {k}");
            format!("{k}={}", param_text(v))
        })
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
    out.push(',');
    out.push_str(r.arrival_source.map_or("", arrival_source_name));
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{ArrivalSource, FrameRef};

    fn sample() -> ReportRow {
        ReportRow {
            hint: None,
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
            arrival_source: None,
            segment: None,
            manifest: None,
            box_pos: None,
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
                "ts-cc-gap,expected=3;got=-5;pid=257,\n"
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
        assert_eq!(out, "12,3,warning,tr101290,p1,,,,,,,,file-short,,\n");
    }

    /// RPT.ARRIVAL.01 : colonne `arrival_source` ajoutée en dernier, `estimated` ou vide.
    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn arrival_source_is_the_last_column() {
        assert!(HEADER.ends_with(",params,arrival_source"), "{HEADER}");
        let marked = ReportRow {
            arrival_source: Some(ArrivalSource::Estimated),
            ..sample()
        };
        let mut out = String::new();
        row(&mut out, &marked);
        assert!(out.ends_with(";pid=257,estimated\n"), "{out}");
        assert_eq!(HEADER.split(',').count(), out.trim_end().split(',').count());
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

    /// Découpe `params` comme un lecteur : sur `;`, puis sur le premier `=`, valeur décodée.
    fn decode_params(text: &str) -> Vec<(String, String)> {
        text.split(';')
            .map(|p| {
                let (k, v) = p.split_once('=').expect("nom=valeur");
                let v = v
                    .replace("%3B", ";")
                    .replace("%3D", "=")
                    .replace("%25", "%");
                (k.to_owned(), v)
            })
            .collect()
    }

    #[test]
    fn param_values_are_percent_encoded() {
        assert_eq!(encode("a;b=c%"), "a%3Bb%3Dc%25");
        assert_eq!(encode("%3B"), "%253B");
        let m = MsgRef {
            id: "x".to_owned(),
            params: vec![
                ("v".to_owned(), ParamValue::Text("a;b=c%".to_owned())),
                ("w".to_owned(), ParamValue::Text("%3D".to_owned())),
                ("n".to_owned(), ParamValue::Int(-1)),
            ],
        };
        let text = params(&m);
        assert_eq!(text, "n=-1;v=a%3Bb%3Dc%25;w=%253D");
        assert_eq!(
            decode_params(&text),
            [
                ("n".to_owned(), "-1".to_owned()),
                ("v".to_owned(), "a;b=c%".to_owned()),
                ("w".to_owned(), "%3D".to_owned()),
            ]
        );
    }

    /// Les noms de variables des catalogues (ceux des paramètres) n'ont rien à encoder.
    #[test]
    fn catalog_variable_names_are_plain() {
        assert!(is_param_name("expected_pid-2"));
        assert!(!is_param_name("a=b") && !is_param_name("A") && !is_param_name(""));
        let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let mut seen = 0;
        for lang in ["fr", "en"] {
            let text = std::fs::read_to_string(locales.join(lang).join("engine.ftl")).unwrap();
            for (i, _) in text.match_indices('$') {
                let name: String = text[i + 1..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .collect();
                assert!(is_param_name(&name), "{lang} : variable « {name} »");
                seen += 1;
            }
        }
        assert!(seen > 100, "{seen} variables lues");
        for def in crate::messages::MESSAGES {
            assert!(def.params.iter().all(|p| is_param_name(p)), "{}", def.id);
        }
    }

    /// Les noms écrits sont les noms serde du contrat, pour chaque variante.
    #[test]
    fn names_are_the_serde_names() {
        let serde_name = |v: serde_json::Value| v.as_str().unwrap().to_owned();
        for s in [Severity::Error, Severity::Warning, Severity::Info] {
            match s {
                Severity::Error | Severity::Warning | Severity::Info => {}
            }
            assert_eq!(
                severity_name(s),
                serde_name(serde_json::to_value(s).unwrap())
            );
        }
        for f in [
            FamilyName::File,
            FamilyName::Transport,
            FamilyName::Video,
            FamilyName::Decode,
            FamilyName::Tr101290,
            FamilyName::Syntax,
            FamilyName::Hls,
            FamilyName::Mp4,
            FamilyName::Dash,
        ] {
            match f {
                FamilyName::File
                | FamilyName::Transport
                | FamilyName::Video
                | FamilyName::Decode
                | FamilyName::Tr101290
                | FamilyName::Syntax
                | FamilyName::Hls
                | FamilyName::Mp4
                | FamilyName::Dash => {}
            }
            assert_eq!(family_name(f), serde_name(serde_json::to_value(f).unwrap()));
        }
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
