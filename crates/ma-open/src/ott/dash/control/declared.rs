//! Déclaré contre mesuré (`DASH.CHECK.08`, `DASH.ENC.01`, partie des inits de `DASH.CHECK.10`) :
//! règles pures, sans lecture.

use std::collections::BTreeSet;

use ma_bmff::Movie;
use ma_core::{Codec, MsgDef, Param, Severity};
use ma_dash::{ContentProtection, Representation, hex_uuid, sub};

use crate::messages::{
    DASH_CODECS_MISMATCH, DASH_FRAMERATE_MISMATCH, DASH_KID_MISMATCH, DASH_MIME_MISMATCH,
    DASH_PROTECTION_MISMATCH, DASH_RESOLUTION_MISMATCH, DASH_SAR_MISMATCH,
};
use crate::ott::control::{declared_video, fourcc, size_matches};
use crate::ott::dash::Container;

/// Constat à situer.
pub(super) type Fault = (
    (&'static MsgDef, Severity, &'static str),
    Vec<(&'static str, Param)>,
);

/// Valeurs lues dans l'init ou en tête du 1er segment.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Seen {
    pub(super) codec: Option<Codec>,
    pub(super) profile_level: Option<(u8, u8)>,
    pub(super) resolution: Option<(u32, u32)>,
    pub(super) sar: Option<(u32, u32)>,
}

fn pair(
    def: &'static MsgDef,
    severity: Severity,
    sub: &'static str,
    declared: String,
    measured: String,
) -> Fault {
    (
        (def, severity, sub),
        vec![
            ("declared", Param::Text(declared)),
            ("measured", Param::Text(measured)),
        ],
    )
}

fn warning(def: &'static MsgDef, declared: String, measured: String) -> Fault {
    pair(def, Severity::Warning, sub::DECLARED, declared, measured)
}

/// Chiffrement des segments entiers (ISO/IEC 23009-4), init compris : les boîtes n'en disent rien.
const SEA_SCHEME: &str = "urn:mpeg:dash:sea:2012";

pub(super) fn is_sea(c: &ContentProtection) -> bool {
    c.scheme.trim().eq_ignore_ascii_case(SEA_SCHEME)
}

/// `@codecs`, `@width`, `@height` et `@sar` de `r` contre `seen` ; ce qui manque d'un côté n'est pas
/// jugé. `@width` et `@height` se comptent dans la grille de `@sar`, en pixels carrés sans lui (ISO/IEC
/// 23009-1, table des attributs communs) : une image anamorphosée peut être déclarée étirée.
pub(super) fn values(r: &Representation, seen: &Seen) -> Vec<Fault> {
    let mut out = Vec::new();
    let declared = r.codecs.as_deref();
    if let (Some(codecs), Some(codec)) = (declared, seen.codec)
        && let Some((family, pl)) = declared_video(codecs)
        && (family != codec
            || pl
                .zip(seen.profile_level)
                .is_some_and(|(declared, seen)| declared != seen))
    {
        let (profile, level) = seen.profile_level.unwrap_or((0, 0));
        out.push((
            (&DASH_CODECS_MISMATCH, Severity::Warning, sub::DECLARED),
            vec![
                ("declared", Param::Text(codecs.to_owned())),
                ("codec", Param::Text(fourcc(codec).to_owned())),
                ("profile", Param::UInt(u64::from(profile))),
                ("level", Param::UInt(u64::from(level))),
            ],
        ));
    }
    if let Some((w, h)) = seen.resolution
        && !size_matches(
            (r.width.unwrap_or(w), r.height.unwrap_or(h)),
            (w, h),
            seen.sar.filter(|_| r.sar.is_none_or(|(n, d)| n == d)),
        )
    {
        let text = |n: Option<u32>| n.map_or_else(|| "?".to_owned(), |n| n.to_string());
        let declared = format!("{}x{}", text(r.width), text(r.height));
        out.push(warning(
            &DASH_RESOLUTION_MISMATCH,
            declared,
            format!("{w}x{h}"),
        ));
    }
    if let (Some((a, b)), Some((c, d))) = (r.sar, seen.sar)
        && a > 0
        && b > 0
        && u64::from(a) * u64::from(d) != u64::from(b) * u64::from(c)
    {
        out.push(warning(
            &DASH_SAR_MISMATCH,
            format!("{a}:{b}"),
            format!("{c}:{d}"),
        ));
    }
    out
}

/// `@frameRate` (`n`/`m`) contre la durée `ticks` d'une image, en `scale` par seconde : écart d'une
/// unité ou plus (l'arrondi d'une cadence qui ne tombe pas juste n'est pas un défaut).
pub(super) fn frame_rate((n, m): (u32, u32), (ticks, scale): (u32, u32)) -> Option<Fault> {
    if n == 0 || m == 0 || ticks == 0 {
        return None;
    }
    let ideal = u64::from(scale) * u64::from(m);
    let real = u64::from(ticks) * u64::from(n);
    if ideal.abs_diff(real) < u64::from(n) {
        return None;
    }
    let declared = if m == 1 {
        n.to_string()
    } else {
        format!("{n}/{m}")
    };
    let fps = format!("{:.3}", f64::from(scale) / f64::from(ticks));
    let fps = fps.trim_end_matches('0').trim_end_matches('.').to_owned();
    Some(warning(&DASH_FRAMERATE_MISMATCH, declared, fps))
}

/// `@mimeType` contre le conteneur `seen` ; type sans conteneur connu : non jugé.
pub(super) fn mime(declared: Option<&str>, seen: Container) -> Option<Fault> {
    let declared = declared?;
    let kind = declared.split(';').next()?.trim().rsplit('/').next()?;
    let expected = match kind.to_ascii_lowercase().as_str() {
        "mp4" => Container::Mp4,
        "mp2t" => Container::Mp2t,
        "webm" => Container::WebM,
        _ => return None,
    };
    let name = match seen {
        Container::Mp4 => "mp4",
        Container::Mp2t => "mp2t",
        Container::WebM => "webm",
    };
    (expected != seen).then(|| {
        pair(
            &DASH_MIME_MISMATCH,
            Severity::Error,
            sub::DECLARED,
            declared.to_owned(),
            name.to_owned(),
        )
    })
}

/// `ContentProtection` effectifs `declared` contre les pistes vidéo et audio de `movie` ; un
/// chiffrement des segments entiers ([`is_sea`]) n'y laisse aucune trace : déclaré seul, il n'est pas
/// jugé.
pub(super) fn protection<'a>(
    declared: impl Iterator<Item = &'a ContentProtection> + Clone,
    movie: &Movie,
) -> Option<Fault> {
    let mut entries = movie
        .tracks
        .iter()
        .filter(|t| matches!(&t.handler, b"vide" | b"soun"))
        .flat_map(|t| &t.entries)
        .peekable();
    entries.peek()?;
    let locked: Vec<_> = entries.filter_map(|e| e.protection.as_ref()).collect();
    let sealed = declared.clone().any(is_sea);
    let declared = declared.filter(|c| !is_sea(c));
    let announced = declared.clone().next().is_some();
    if sealed && !announced {
        return None;
    }
    if announced == locked.is_empty() {
        return Some((
            (
                &DASH_PROTECTION_MISMATCH,
                Severity::Warning,
                sub::PROTECTION,
            ),
            vec![("declared", Param::Text(announced.to_string()))],
        ));
    }
    let mpd: BTreeSet<_> = declared
        .flat_map(|c| c.default_kids.iter().copied())
        .collect();
    let init: BTreeSet<_> = locked.iter().filter_map(|p| p.default_kid).collect();
    if mpd.is_empty() || init.is_empty() || !mpd.is_disjoint(&init) {
        return None;
    }
    let text = |s: &BTreeSet<[u8; 16]>| s.first().map(hex_uuid).unwrap_or_default();
    Some(pair(
        &DASH_KID_MISMATCH,
        Severity::Error,
        sub::PROTECTION,
        text(&mpd),
        text(&init),
    ))
}

#[cfg(test)]
mod tests {
    use ma_trace::covers;

    use super::*;

    #[covers("DASH.CHECK.08")]
    #[test]
    fn frame_rate_admits_the_rounding_of_the_clock() {
        let fault = |d, s| frame_rate(d, s).map(|f| f.1);
        assert!(fault((25, 1), (512, 12_800)).is_none());
        assert!(fault((30_000, 1_001), (3_003, 90_000)).is_none());
        // 23,976 images par seconde en ms : 41 ou 42.
        assert!(fault((24_000, 1_001), (42, 1_000)).is_none());
        assert!(fault((24_000, 1_001), (41, 1_000)).is_none());
        assert!(fault((24_000, 1_001), (40, 1_000)).is_some());
        assert!(fault((0, 1), (512, 12_800)).is_none());
        let p = fault((30, 1), (3_600, 90_000)).unwrap();
        assert_eq!(p[0].1, Param::Text("30".to_owned()));
        assert_eq!(p[1].1, Param::Text("25".to_owned()));
        let p = fault((50, 1), (1_001, 30_000)).unwrap();
        assert_eq!(p[1].1, Param::Text("29.97".to_owned()));
    }

    /// Image anamorphosée : sa taille codée, ou étirée en pixels carrés tant que `@sar` ne dit pas
    /// autre chose ; un seul des deux attributs se juge seul.
    #[covers("DASH.CHECK.08")]
    #[test]
    fn size_in_square_pixels() {
        let fault = |declared: &str| {
            let mpd = format!(
                r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011"><Period><AdaptationSet><Representation {declared}/></AdaptationSet></Period></MPD>"#
            );
            let base = ma_dash::Url::parse("http://h/m.mpd").unwrap();
            let (mpd, _) = ma_dash::parse_str(&mpd, &base).unwrap();
            let r = &mpd.periods[0].adaptation_sets[0].representations[0];
            let seen = Seen {
                resolution: Some((720, 576)),
                sar: Some((64, 45)),
                ..Seen::default()
            };
            values(r, &seen)
                .into_iter()
                .map(|((def, ..), _)| def.id)
                .collect::<Vec<_>>()
        };
        let size = "dash-resolution-mismatch";
        for good in [
            r#"width="720" height="576""#,
            r#"width="1024" height="576""#,
            r#"width="1024""#,
            r#"width="720" height="576" sar="64:45""#,
        ] {
            assert_eq!(fault(good), [""; 0], "{good}");
        }
        assert_eq!(fault(r#"width="1000" height="576""#), [size]);
        assert_eq!(fault(r#"height="500""#), [size]);
        let stretched = r#"width="1024" height="576" sar="64:45""#;
        assert_eq!(fault(stretched), [size]);
    }

    #[covers("DASH.CHECK.08")]
    #[test]
    fn mime_type_against_the_container() {
        assert!(mime(Some("video/mp4"), Container::Mp4).is_none());
        assert!(mime(Some("Video/MP2T; x=1"), Container::Mp2t).is_none());
        assert!(mime(Some("application/octet-stream"), Container::Mp4).is_none());
        assert!(mime(None, Container::Mp4).is_none());
        assert!(mime(Some("video/mp4"), Container::Mp2t).is_some());
    }
}
