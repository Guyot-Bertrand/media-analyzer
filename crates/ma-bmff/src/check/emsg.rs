//! Contrôles des `emsg` (MP4.CHECK.07, ISO/IEC 23009-1 §5.10.3.3) : version, `scheme_id_uri`,
//! `timescale`, place (avant le 1er `moof` du segment), conflits (même schéma, valeur et
//! identifiant, données différentes).
//!
//! # Place (F11)
//!
//! Un `emsg` après le 1er `moof` de son segment lève `mp4-cmaf-emsg-after-moof` sous marque
//! CMAF, `mp4-emsg-misplaced` sinon : jamais les deux.
//!
//! # Bornes
//!
//! - Un constat par appel (fragment) et par message.
//! - Conflits : au plus [`MAX_EMSG_EVENTS`] événements distincts retenus, chacun par deux
//!   empreintes de 64 bits (schéma, valeur et identifiant ; longueur et début des données, au
//!   plus `EMSG_DATA_MAX` octets lus) : mémoire fixe quelle que soit la taille des chaînes.
//!   Au-delà, les nouveaux événements ne sont pas comparés (`mp4-count-limit`, `emsg-events`,
//!   une fois). Des données qui ne diffèrent qu'au-delà des octets lus ne sont pas vues.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use ma_core::{Param, Severity};

use super::cmaf::cmaf;
use super::fragments::{FragmentChecker, Out};
use crate::emsg::Emsg;
use crate::finding::SubFamily;
use crate::messages::{
    MP4_CMAF_EMSG_AFTER_MOOF, MP4_COUNT_LIMIT, MP4_EMSG_CONFLICT, MP4_EMSG_MISPLACED,
    MP4_EMSG_SCHEME_EMPTY, MP4_EMSG_TIMESCALE_ZERO, MP4_EMSG_VERSION_UNKNOWN,
};
use crate::path::BoxPath;

/// Événements `emsg` distincts retenus au plus pour les conflits (24 octets chacun, environ).
pub const MAX_EMSG_EVENTS: usize = 1 << 16;

/// Caractères du schéma cités au plus (`mp4-emsg-conflict`).
const SCHEME_SHOWN: usize = 200;

/// Événements vus : empreinte de (schéma, valeur, id) ⇒ empreinte des données.
#[derive(Debug, Clone, Default)]
pub(super) struct Events {
    seen: HashMap<u64, u64>,
    cut: bool,
}

fn digest(h: impl Hash) -> u64 {
    let mut s = DefaultHasher::new();
    h.hash(&mut s);
    s.finish()
}

const fn fr(
    def: &'static ma_core::MsgDef,
    severity: Severity,
) -> (&'static ma_core::MsgDef, Severity, SubFamily) {
    (def, severity, SubFamily::Fragments)
}

/// Contrôles des `emsg` `list` (dans l'ordre des octets) ; `after(e)` : `e` suit le 1er `moof`
/// de son segment ; `cmaf` : marques CMAF.
pub(super) fn check(
    cx: &mut FragmentChecker,
    list: &[Emsg],
    after: &dyn Fn(&Emsg) -> bool,
    cmaf_brand: bool,
    o: &mut Out,
) {
    for e in list {
        let rank = cx.emsg_rank;
        cx.emsg_rank = cx.emsg_rank.saturating_add(1);
        let at = || (e.offset, BoxPath(vec![(*b"emsg", rank)]));
        if e.version > 1 {
            if !o.has(&MP4_EMSG_VERSION_UNKNOWN) {
                o.push(
                    fr(&MP4_EMSG_VERSION_UNKNOWN, Severity::Warning),
                    at(),
                    None,
                    vec![("version", Param::UInt(u64::from(e.version)))],
                );
            }
        } else {
            if e.scheme.is_empty() && !o.has(&MP4_EMSG_SCHEME_EMPTY) {
                o.push(
                    fr(&MP4_EMSG_SCHEME_EMPTY, Severity::Error),
                    at(),
                    None,
                    Vec::new(),
                );
            }
            if e.timescale == 0 && !o.has(&MP4_EMSG_TIMESCALE_ZERO) {
                o.push(
                    fr(&MP4_EMSG_TIMESCALE_ZERO, Severity::Error),
                    at(),
                    None,
                    Vec::new(),
                );
            }
            conflict(cx, e, rank, o);
        }
        if after(e) {
            let def = if cmaf_brand {
                cmaf(&MP4_CMAF_EMSG_AFTER_MOOF)
            } else {
                fr(&MP4_EMSG_MISPLACED, Severity::Error)
            };
            if !o.has(def.0) {
                o.push(def, at(), None, Vec::new());
            }
        }
    }
}

/// Même événement (schéma, valeur, id) qu'un précédent, données différentes.
fn conflict(cx: &mut FragmentChecker, e: &Emsg, rank: u32, o: &mut Out) {
    let key = digest((&e.scheme, &e.value, e.id));
    let data = digest((e.data_len, &e.data));
    let ev = &mut cx.events;
    match ev.seen.get(&key) {
        Some(&d) if d != data => {
            if !o.has(&MP4_EMSG_CONFLICT) {
                let scheme: String = e.scheme.chars().take(SCHEME_SHOWN).collect();
                o.push(
                    fr(&MP4_EMSG_CONFLICT, Severity::Error),
                    (e.offset, BoxPath(vec![(*b"emsg", rank)])),
                    None,
                    vec![
                        ("scheme", Param::Text(scheme)),
                        ("id", Param::UInt(u64::from(e.id))),
                    ],
                );
            }
        }
        Some(_) => {}
        None if ev.seen.len() < MAX_EMSG_EVENTS => {
            ev.seen.insert(key, data);
        }
        None => {
            if !std::mem::replace(&mut ev.cut, true) {
                o.push(
                    (&MP4_COUNT_LIMIT, Severity::Warning, SubFamily::Fragments),
                    (e.offset, BoxPath(vec![(*b"emsg", rank)])),
                    None,
                    vec![
                        ("kind", Param::Text("emsg-events".into())),
                        ("limit", Param::UInt(MAX_EMSG_EVENTS as u64)),
                    ],
                );
            }
        }
    }
}
