//! Chaîne des `BaseURL` (ISO/IEC 23009-1 §5.6) : emplacement du MPD › `MPD` › `Period` ›
//! `AdaptationSet` › `Representation`. Une `BaseURL` absolue remplace ce qui précède ; plusieurs au
//! même niveau : la première sert, les autres en `dash-baseurl-alternate`.

use ma_core::{Param, Severity};
use url::Url;

use crate::messages::{DASH_BASEURL_ALTERNATE, DASH_MALFORMED_ATTRIBUTE, sub_family};
use crate::{BaseUrl, Finding, MAX_PARAM_CHARS, Mpd};

/// `Representation` désignée par ses rangs (`Period`, `AdaptationSet`, `Representation`), à partir de 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RepRef {
    pub period: u32,
    pub set: u32,
    pub rep: u32,
}

/// Niveaux de `BaseURL` de la Representation, du MPD à elle ; `None` si un rang manque.
pub(crate) fn levels(mpd: &Mpd, rep: RepRef) -> Option<[&[BaseUrl]; 4]> {
    let p = mpd.periods.get(rep.period as usize)?;
    let s = p.adaptation_sets.get(rep.set as usize)?;
    let r = s.representations.get(rep.rep as usize)?;
    Some([&mpd.base_urls, &p.base_urls, &s.base_urls, &r.base_urls])
}

/// URL de base effective de la Representation et constats `dash-baseurl-alternate` (et
/// `dash-malformed-attribute` pour une `BaseURL` irrésoluble, sautée). Rang inconnu : l'emplacement.
///
/// Les constats des niveaux `MPD`, `Period` et `AdaptationSet` reviennent pour chaque
/// Representation qui en hérite : à dédoublonner par position chez l'appelant qui les parcourt
/// toutes.
#[must_use]
pub fn base_url(mpd: &Mpd, rep: RepRef, location: &Url) -> (Url, Vec<Finding>) {
    let mut cur = location.clone();
    let mut findings = Vec::new();
    let Some(levels) = levels(mpd, rep) else {
        return (cur, findings);
    };
    for level in levels {
        let Some(first) = level.first() else {
            continue;
        };
        match cur.join(first.url.trim()) {
            Ok(u) => cur = u,
            Err(_) => findings.push(Finding {
                pos: first.pos.clone(),
                def: &DASH_MALFORMED_ATTRIBUTE,
                severity: Severity::Error,
                sub_family: sub_family(&DASH_MALFORMED_ATTRIBUTE),
                params: vec![
                    ("attribute", Param::Text("BaseURL".to_owned())),
                    (
                        "value",
                        Param::Text(first.url.chars().take(MAX_PARAM_CHARS).collect()),
                    ),
                    ("reason", Param::Text("syntax".to_owned())),
                ],
            }),
        }
        for alt in &level[1..] {
            findings.push(Finding {
                pos: alt.pos.clone(),
                def: &DASH_BASEURL_ALTERNATE,
                severity: Severity::Info,
                sub_family: sub_family(&DASH_BASEURL_ALTERNATE),
                params: vec![(
                    "url",
                    Param::Text(alt.url.chars().take(MAX_PARAM_CHARS).collect()),
                )],
            });
        }
    }
    (cur, findings)
}
