//! Chaîne des `BaseURL` (ISO/IEC 23009-1 §5.6) : emplacement du MPD › `MPD` › `Period` ›
//! `AdaptationSet` › `Representation`. Une `BaseURL` absolue remplace ce qui précède ; plusieurs au
//! même niveau : la première sert, les autres en `dash-baseurl-alternate`.

use ma_core::{Param, Severity};
use url::Url;

use crate::messages::{
    DASH_BASEURL_ALTERNATE, DASH_FINDINGS_CAPPED, DASH_MALFORMED_ATTRIBUTE, sub_family,
};
use crate::{
    BaseUrl, ElementPath, Finding, MAX_FINDINGS_PER_MESSAGE, MAX_PARAM_CHARS, MAX_URL_BYTES, Mpd,
    Pos,
};

/// `Representation` désignée par ses rangs (`Period`, `AdaptationSet`, `Representation`), à partir de 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

/// URL de base effective de la Representation, sans constat : la première `BaseURL`
/// résoluble de chaque niveau (MPD, Period, `AdaptationSet`, Representation). Rang inconnu :
/// l'emplacement. Coût borné par le nombre de niveaux (S21-1).
#[must_use]
pub fn resolve_base(mpd: &Mpd, rep: RepRef, location: &Url) -> Url {
    let mut cur = location.clone();
    if let Some(levels) = levels(mpd, rep) {
        for level in levels {
            if let Some(u) = level
                .first()
                .and_then(|b| crate::addressing::join_bounded(&cur, &b.url))
            {
                cur = u;
            }
        }
    }
    cur
}

/// URL de base effective de la Representation et constats de **sa** chaîne :
/// `dash-baseurl-alternate` et `dash-malformed-attribute` (`BaseURL` irrésoluble, sautée).
/// Rang inconnu : l'emplacement.
///
/// Les constats des niveaux `MPD`, `Period` et `AdaptationSet` reviennent pour chaque
/// Representation qui en hérite : pour tout le MPD, [`base_url_findings`] les rend une fois.
#[must_use]
pub fn base_url(mpd: &Mpd, rep: RepRef, location: &Url) -> (Url, Vec<Finding>) {
    let mut cur = location.clone();
    let mut findings = Vec::new();
    let Some(levels) = levels(mpd, rep) else {
        return (cur, findings);
    };
    for level in levels {
        level_findings(level, &mut cur, &mut |f| findings.push(f));
    }
    (cur, findings)
}

/// Constats des `BaseURL` de tout le MPD, **une fois par élément** qui les porte (MPD, chaque
/// Period, `AdaptationSet` et Representation ; S21-1), au plus [`MAX_FINDINGS_PER_MESSAGE`] par
/// message, les suivants comptés dans `dash-findings-capped` (situé sur la racine).
#[must_use]
pub fn base_url_findings(mpd: &Mpd, location: &Url) -> Vec<Finding> {
    base_url_findings_cancellable(mpd, location, &mut || false).unwrap_or_default()
}

/// [`base_url_findings`] annulable : `cancelled` est consulté avant chaque Period, chaque
/// `AdaptationSet` et chaque Representation (chacun peut copier une base de 16 Kio) ; vrai, le
/// parcours s'arrête et rend `None`. Une URL n'est copiée que pour un élément qui porte ses
/// propres `BaseURL` : le travail suit la taille du MPD, pas le nombre d'héritiers.
#[must_use]
pub fn base_url_findings_cancellable(
    mpd: &Mpd,
    location: &Url,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<Vec<Finding>> {
    let mut out = Vec::new();
    let mut counts: Vec<(&'static str, usize)> = Vec::new();
    let mut push = |f: Finding| {
        let id = f.def.id;
        let i = counts
            .iter()
            .position(|(i, _)| *i == id)
            .unwrap_or_else(|| {
                counts.push((id, 0));
                counts.len() - 1
            });
        counts[i].1 += 1;
        if counts[i].1 <= MAX_FINDINGS_PER_MESSAGE {
            out.push(f);
        }
    };
    // Niveau suivant : copie de `cur` seulement s'il porte des `BaseURL`.
    let level = |own: &[BaseUrl], cur: &Url, push: &mut dyn FnMut(Finding)| -> Option<Url> {
        if own.is_empty() {
            return None;
        }
        let mut next = cur.clone();
        level_findings(own, &mut next, push);
        Some(next)
    };
    let m = level(&mpd.base_urls, location, &mut push);
    let m = m.as_ref().unwrap_or(location);
    for p in &mpd.periods {
        if cancelled() {
            return None;
        }
        let pu = level(&p.base_urls, m, &mut push);
        let pu = pu.as_ref().unwrap_or(m);
        for a in &p.adaptation_sets {
            if cancelled() {
                return None;
            }
            let au = level(&a.base_urls, pu, &mut push);
            let au = au.as_ref().unwrap_or(pu);
            for r in &a.representations {
                if cancelled() {
                    return None;
                }
                level(&r.base_urls, au, &mut push);
            }
        }
    }
    for (id, n) in counts {
        if n > MAX_FINDINGS_PER_MESSAGE {
            out.push(Finding {
                pos: Pos {
                    line: mpd.pos.line,
                    end_line: mpd.pos.end_line,
                    start: mpd.pos.start,
                    path: ElementPath("MPD".to_owned()),
                },
                def: &DASH_FINDINGS_CAPPED,
                severity: Severity::Info,
                sub_family: sub_family(&DASH_FINDINGS_CAPPED),
                params: vec![
                    ("message", Param::Text(id.to_owned())),
                    (
                        "omitted",
                        Param::UInt(u64::try_from(n - MAX_FINDINGS_PER_MESSAGE).unwrap_or(0)),
                    ),
                ],
            });
        }
    }
    Some(out)
}

/// Un niveau de la chaîne : `cur` avance par sa première `BaseURL` résoluble ; constats de
/// celle-ci si elle ne l'est pas, et de chaque `BaseURL` de rechange.
fn level_findings(level: &[BaseUrl], cur: &mut Url, push: &mut dyn FnMut(Finding)) {
    let Some(first) = level.first() else {
        return;
    };
    // Texte borné avant la jonction, URL jointe bornée après (S22-2).
    let reason = if first.url.trim().len() > MAX_URL_BYTES {
        Err("too_long")
    } else {
        match cur.join(first.url.trim()) {
            Ok(u) if u.as_str().len() > MAX_URL_BYTES => Err("too_long"),
            Ok(u) => Ok(u),
            Err(_) => Err("syntax"),
        }
    };
    match reason {
        Ok(u) => *cur = u,
        Err(reason) => push(Finding {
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
                ("reason", Param::Text(reason.to_owned())),
            ],
        }),
    }
    for alt in &level[1..] {
        push(Finding {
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
