//! Liste d'édition (MP4.CHECK.04) : entrée au-delà de la fin du média, vitesse autre que 1,
//! liste prise en charge en partie (vide, sans entrée normale, plusieurs entrées normales, ou
//! entrée vide après une entrée normale : seule la 1re entrée normale est appliquée,
//! [`crate::Timeline`]).
//!
//! Fin du média : la plus grande de la durée de `mdhd` et de la fin de présentation des
//! échantillons parcourus (`dts + cts + durée` : avec des images B, la composition dépasse la
//! somme des durées) ; tolérance d'un tick du film (arrondi de la durée de l'entrée). Pas de
//! contrôle de fin dans un film fragmenté (les fragments allongent le média).

use ma_core::{MsgDef, Param, Severity};

use super::tables::MediaEnds;
use super::{Ctx, below};
use crate::cursor::read_head;
use crate::finding::SubFamily;
use crate::messages::{MP4_ELST_BEYOND_TRACK, MP4_ELST_PARTIAL, MP4_ELST_RATE_UNSUPPORTED};
use crate::movie::Track;
use crate::sample_entry::child;
use crate::source::ReadError;

/// `media_rate` 1 en 16.16.
const RATE_ONE: i32 = 0x0001_0000;

pub(super) fn check(cx: &mut Ctx<'_>, ends: &MediaEnds) -> Result<(), ReadError> {
    let movie = cx.movie;
    for t in &movie.tracks {
        cx.cancelled()?;
        let Some(elst) = child(cx.tree, t.node, *b"edts").and_then(|e| child(cx.tree, e, *b"elst"))
        else {
            continue;
        };
        let head = read_head(cx.src, cx.tree, elst, 8)?;
        if head.len() < 8 {
            continue;
        }
        let end = ends
            .get(&t.track_id)
            .copied()
            .unwrap_or(0)
            .max(i128::from(t.media_duration));
        track(cx, t, elst, end);
    }
    Ok(())
}

fn track(cx: &mut Ctx<'_>, t: &Track, elst: u32, media_end: i128) {
    let at = (cx.offset(elst), below(&t.path, &[*b"edts", *b"elst"]));
    let push = |cx: &mut Ctx<'_>, def: &'static MsgDef, severity, params| {
        let mut all = vec![("track", Param::UInt(u64::from(t.track_id)))];
        let mut params: Vec<(&'static str, Param)> = params;
        all.append(&mut params);
        let f = cx.push(def, severity, SubFamily::Samples, at.clone(), all);
        f.track = Some(t.track_id);
    };
    let normal = || {
        t.edits
            .iter()
            .enumerate()
            .filter(|(_, e)| e.media_time != -1)
    };
    let non_empty = normal().count();
    let empty_after = t
        .edits
        .iter()
        .skip_while(|e| e.media_time == -1)
        .any(|e| e.media_time == -1);
    if non_empty != 1 || empty_after {
        push(
            cx,
            &MP4_ELST_PARTIAL,
            Severity::Info,
            vec![("entries", Param::UInt(non_empty as u64))],
        );
    }
    if let Some((i, e)) = normal().find(|(_, e)| e.rate != RATE_ONE) {
        push(
            cx,
            &MP4_ELST_RATE_UNSUPPORTED,
            Severity::Warning,
            vec![
                ("entry", Param::UInt(i as u64 + 1)),
                ("rate", Param::Text(fixed_16_16(e.rate))),
            ],
        );
    }
    let (tm, tt) = (i128::from(cx.movie.timescale), i128::from(t.timescale));
    if cx.movie.extends.is_some() || tm == 0 || tt == 0 {
        return;
    }
    // media_time + durée (en timescale de la piste) > fin du média, à un tick du film près :
    // tout multiplié par le timescale du film.
    let limit = media_end.saturating_mul(tm).saturating_add(tt);
    if let Some((i, _)) = normal().find(|(_, e)| {
        e.duration > 0
            && i128::from(e.media_time)
                .saturating_mul(tm)
                .saturating_add(i128::from(e.duration).saturating_mul(tt))
                > limit
    }) {
        push(
            cx,
            &MP4_ELST_BEYOND_TRACK,
            Severity::Warning,
            vec![("entry", Param::UInt(i as u64 + 1))],
        );
    }
}

/// `media_rate` (virgule fixe 16.16 signée) en décimal, au plus 4 décimales, zéros de fin
/// retirés : `0x8000` → « 0.5 », `0x0002_0000` → « 2 ».
fn fixed_16_16(rate: i32) -> String {
    let s = format!("{:.4}", f64::from(rate) / 65_536.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}
