//! Profils déclarés (`MPD@profiles`, `DASH.PROFILE.01`) : profil inconnu signalé (information),
//! règle d'un profil reconnu non suivie (avertissement).

use ma_core::Severity;

use crate::messages::{DASH_PROFILE_UNKNOWN, DASH_PROFILE_VIOLATION};
use crate::rules::{Emit, text};
use crate::{ContentKind, ElementPath, Mpd, Pos};

/// Profils ISO/IEC 23009-1 et DASH-IF reconnus.
pub const KNOWN_PROFILES: &[&str] = &[
    "urn:mpeg:dash:profile:isoff-on-demand:2011",
    "urn:mpeg:dash:profile:isoff-live:2011",
    "urn:mpeg:dash:profile:isoff-main:2011",
    "urn:mpeg:dash:profile:isoff-ext-on-demand:2014",
    "urn:mpeg:dash:profile:isoff-ext-live:2014",
    "urn:mpeg:dash:profile:full:2011",
    "urn:mpeg:dash:profile:mp2t-main:2011",
    "urn:mpeg:dash:profile:mp2t-simple:2011",
    "urn:mpeg:dash:profile:cmaf:2019",
    "urn:mpeg:dash:profile:cmaf:extended:2019",
    "http://dashif.org/guidelines/dash264",
    "http://dashif.org/guidelines/dash-if-simple",
    "http://dashif.org/guidelines/dash264main",
    "http://dashif.org/guidelines/dash264high",
    "http://dashif.org/guidelines/dashif#ac-4",
    "http://dashif.org/guidelines/dash-if-uhd#hevc-hdr-pq10",
    "http://dashif.org/guidelines/dash-if-ondemand",
    "http://dashif.org/guidelines/dash-if-live",
    "urn:dvb:dash:profile:dvb-dash:2014",
    "urn:dvb:dash:profile:dvb-dash:isoff-ext-live:2014",
    "urn:dvb:dash:profile:dvb-dash:isoff-ext-on-demand:2014",
    "urn:hbbtv:dash:profile:isoff-live:2012",
];

pub(crate) fn check(mpd: &Mpd, emit: &mut Emit<'_>) {
    let pos = Pos {
        line: mpd.pos.line,
        end_line: mpd.pos.line,
        start: mpd.pos.start,
        path: ElementPath("MPD@profiles".to_owned()),
    };
    for p in &mpd.profiles {
        if !KNOWN_PROFILES.contains(&p.as_str()) {
            let mut pp = pos.clone();
            pp.path.0 = format!("MPD@profiles[{}]", p.chars().take(64).collect::<String>());
            emit(
                &pp,
                &DASH_PROFILE_UNKNOWN,
                Severity::Info,
                vec![("profile", text(p))],
            );
        }
    }
    let on_demand = mpd
        .profiles
        .iter()
        .any(|p| p.contains(":isoff-on-demand:") || p.contains(":isoff-ext-on-demand:"));
    let live = mpd
        .profiles
        .iter()
        .any(|p| p.contains(":isoff-live:") || p.contains(":isoff-ext-live:"));
    for period in &mpd.periods {
        for a in &period.adaptation_sets {
            for r in &a.representations {
                // Les règles de segment d'un profil visent les médias : des sous-titres en un seul
                // fichier texte ne les enfreignent pas.
                if !matches!(a.kind, ContentKind::Video | ContentKind::Audio) {
                    continue;
                }
                let levels = [&r.segment_info, &a.segment_info, &period.segment_info];
                let template = levels.iter().any(|l| l.template.is_some());
                let list = levels.iter().any(|l| l.list.is_some());
                let base_index = levels
                    .iter()
                    .find_map(|l| l.base.as_ref())
                    .is_some_and(|b| b.index_range.is_some());
                // Un profil satisfait parmi ceux déclarés suffit.
                let ok_od = base_index && !template && !list;
                let ok_live = template;
                let violation = match (on_demand, live) {
                    (true, true) => {
                        (!ok_od && !ok_live).then_some(("isoff-on-demand", "segment_base_index"))
                    }
                    (true, false) => (!ok_od).then_some(("isoff-on-demand", "segment_base_index")),
                    (false, true) => (!ok_live).then_some(("isoff-live", "segment_template")),
                    (false, false) => None,
                };
                if let Some((profile, rule)) = violation {
                    emit(
                        &r.pos,
                        &DASH_PROFILE_VIOLATION,
                        Severity::Warning,
                        vec![("profile", text(profile)), ("rule", text(rule))],
                    );
                }
            }
        }
    }
}
