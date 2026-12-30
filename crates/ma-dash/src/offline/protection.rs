//! `ContentProtection` d'un MPD réduit : l'élément cité par `@ref` peut être parti avec son
//! `AdaptationSet`. Le premier élément gardé qui le cite reçoit alors ses attributs, son contenu et son
//! `@refId` ; les suivants le citent toujours.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;
use std::rc::Rc;

use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::PrefixDeclaration;

use super::{CANCEL_EVERY, escaped, value};
use crate::MAX_MPD_BYTES;
use crate::parse::{Ns, ns_kind};

/// Octets d'espaces de noms en vigueur retenus au plus, pour un élément puis en tout ; au-delà, il n'est
/// ni source ni citation. Une déclaration longue vaudrait sinon pour chacun de ceux qu'elle contient.
const MAX_SCOPE_BYTES: usize = 16 << 10;
const MAX_KEPT_BYTES: usize = 16 << 20;
/// Coût d'une déclaration, en plus de son texte.
const BINDING_BYTES: usize = 64;

/// Espaces de noms en vigueur : (préfixe, adresse) ; vide : celui par défaut.
type Bindings = Rc<Vec<(String, String)>>;

/// Un `ContentProtection` qui cite, ou qui peut l'être.
struct Protection {
    period: Option<u32>,
    id: Option<String>,
    cites: Option<String>,
    name: String,
    /// Attributs écrits (« nom="valeur" »), sans les espaces de noms.
    attributes: Vec<(String, String)>,
    /// Les déclarations d'espaces de noms de l'élément, telles quelles.
    declares: String,
    bindings: Bindings,
    whole: Range<usize>,
    inner: Range<usize>,
}

/// Les `ContentProtection` de `text` à `@ref` ou `@refId`, dans l'ordre ; ceux d'un MPD illisible, jusqu'à
/// l'erreur. `None` : annulé.
fn protections(text: &str, cancelled: &mut dyn FnMut() -> bool) -> Option<Vec<Protection>> {
    let mut reader = NsReader::from_str(text);
    let place = |p: u64| usize::try_from(p).map_or(text.len(), |p| p.min(text.len()));
    let mut out: Vec<Protection> = Vec::new();
    let mut last: Bindings = Rc::default();
    let (mut depth, mut periods, mut ticks, mut stored) = (0usize, 0u32, 0u32, 0usize);
    // Élément ouvert, et sa profondeur : ce qu'il contient est à lui.
    let mut open: Option<(usize, Option<Protection>)> = None;
    loop {
        if ticks.is_multiple_of(CANCEL_EVERY) && cancelled() {
            return None;
        }
        ticks = ticks.wrapping_add(1);
        let start = place(reader.buffer_position());
        let Ok((ns, ev)) = reader.read_resolved_event() else {
            return Some(out);
        };
        let dash = ns_kind(&ns) == Ns::Dash;
        let (e, empty) = match ev {
            Event::Eof => return Some(out),
            Event::Start(e) => (e, false),
            Event::Empty(e) => (e, true),
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if let Some((_, one)) = open.take_if(|(at, _)| *at == depth)
                    && let Some(mut one) = one
                {
                    one.inner.end = start;
                    one.whole.end = place(reader.buffer_position());
                    out.push(one);
                }
                continue;
            }
            _ => continue,
        };
        let local = e.local_name();
        let local: &str = local.as_ref();
        if dash && depth == 1 && local == "Period" {
            periods += 1;
        }
        if dash && open.is_none() && local == "ContentProtection" {
            let one = protection(&e, start..place(reader.buffer_position()));
            let one = one.and_then(|mut one| {
                one.period = periods.checked_sub(1).filter(|_| depth > 1);
                let all = reader.resolver().bindings().map(|(p, n)| {
                    let p: &str = match p {
                        PrefixDeclaration::Default => "",
                        PrefixDeclaration::Named(p) => p,
                    };
                    (p, n.into_inner())
                });
                // Jugé avant toute copie.
                let mut bytes = 0;
                let mut same = 0;
                for (i, (p, n)) in all.clone().enumerate() {
                    bytes += BINDING_BYTES + p.len() + n.len();
                    if bytes > MAX_SCOPE_BYTES {
                        return None;
                    }
                    let known = last.get(i).is_some_and(|(q, m)| q == p && m == n);
                    same += usize::from(known);
                }
                let count = all.clone().count();
                if same != count || last.len() != count {
                    stored += bytes;
                    if stored > MAX_KEPT_BYTES {
                        return None;
                    }
                    let all = all.map(|(p, n)| (p.to_owned(), n.to_owned())).collect();
                    last = Rc::new(all);
                }
                one.bindings = Rc::clone(&last);
                Some(one)
            });
            if empty {
                out.extend(one);
            } else {
                open = Some((depth, one));
            }
        }
        depth += usize::from(!empty);
    }
}

/// L'élément de balise `e`, écrite en `tag` ; `None` : il ne cite pas et ne peut pas l'être, ou est mal
/// écrit.
fn protection(e: &BytesStart<'_>, tag: Range<usize>) -> Option<Protection> {
    let (id, cites) = (value(e, "refId"), value(e, "ref"));
    if id.is_none() && cites.is_none() {
        return None;
    }
    let mut attributes = Vec::new();
    let mut declares = String::new();
    for a in e.attributes().with_checks(false) {
        let a = a.ok()?;
        let key: &str = a.key.as_ref();
        let v: &str = &a.value;
        let quote = if v.contains('"') { '\'' } else { '"' };
        let raw = format!(" {key}={quote}{v}{quote}").replace('\n', " ");
        if a.key.as_namespace_binding().is_some() {
            declares.push_str(&raw);
        } else {
            attributes.push((key.to_owned(), raw));
        }
    }
    Some(Protection {
        period: None,
        id,
        cites,
        name: AsRef::<str>::as_ref(&e.name()).to_owned(),
        attributes,
        declares,
        bindings: Rc::default(),
        inner: tag.end..tag.end,
        whole: tag,
    })
}

/// Rang de l'élément cité, par Period puis dans tout le MPD : le premier de ce nom.
struct Sources<'a> {
    here: HashMap<(Option<u32>, &'a str), usize>,
    any: HashMap<&'a str, usize>,
}

impl<'a> Sources<'a> {
    fn new(all: &'a [Protection], period: impl Fn(Option<u32>) -> Option<u32>) -> Sources<'a> {
        let (mut here, mut any) = (HashMap::new(), HashMap::new());
        for (i, p) in all.iter().enumerate() {
            if let Some(id) = p.id.as_deref() {
                here.entry((period(p.period), id)).or_insert(i);
                any.entry(id).or_insert(i);
            }
        }
        Sources { here, any }
    }

    fn of(&self, period: Option<u32>, id: &str) -> Option<usize> {
        let here = self.here.get(&(period, id));
        here.or_else(|| self.any.get(id)).copied()
    }
}

/// `out`, écrit depuis `text` sans les Period `lost`, où une citation dont la source est partie en reçoit
/// le contenu. Une citation déjà pendante, ou dont les espaces de noms contredisent ceux de la source,
/// reste telle quelle. Aucune ligne ne se décale. `None` : annulé.
pub(super) fn relinked(
    text: &str,
    out: String,
    lost: &HashSet<u32>,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<String> {
    if !text.contains("refId") {
        return Some(out);
    }
    let was = protections(text, cancelled)?;
    let now = protections(&out, cancelled)?;
    let kept: Vec<u32> = {
        let end = was.iter().filter_map(|p| p.period).max().unwrap_or(0);
        (0..=end).filter(|p| !lost.contains(p)).collect()
    };
    // Rang, dans `text`, d'une Period de `out`.
    let origin = |p: Option<u32>| p.and_then(|p| kept.get(p as usize).copied());
    let (sources, left) = (Sources::new(&was, |p| p), Sources::new(&now, origin));
    let mut placed: HashSet<usize> = HashSet::new();
    let mut result = String::new();
    let mut from = 0;
    let mut alike: HashMap<(usize, usize), bool> = HashMap::new();
    for one in &now {
        if cancelled() {
            return None;
        }
        let Some(id) = one.cites.as_deref() else {
            continue;
        };
        let period = origin(one.period);
        let Some(rank) = sources.of(period, id) else {
            continue;
        };
        let source = &was[rank];
        // Longues, et citées partout, les mêmes ne se comparent qu'une fois.
        let same = |i: usize| {
            let compare = || out[now[i].whole.clone()] == text[source.whole.clone()];
            *alike.entry((rank, i)).or_insert_with(compare)
        };
        if placed.contains(&rank) || left.of(period, id).is_some_and(same) {
            continue;
        }
        let Some(by) = merged(one, &out, source, text) else {
            continue;
        };
        if (result.len() + by.len() + out.len() - from) as u64 > 2 * MAX_MPD_BYTES {
            break;
        }
        result.push_str(&out[from..one.whole.start]);
        result.push_str(&by);
        from = one.whole.end;
        if one.id.is_none() {
            placed.insert(rank);
        }
    }
    if from == 0 {
        return Some(out);
    }
    result.push_str(&out[from..]);
    Some(result)
}

/// La citation `one` de `out`, avec ce que sa source, lue dans `text`, dit de plus ; `None` : un préfixe
/// n'y désigne pas le même espace de noms.
fn merged(one: &Protection, out: &str, source: &Protection, text: &str) -> Option<String> {
    let mut by = format!("<{}{}", one.name, one.declares);
    if !Rc::ptr_eq(&one.bindings, &source.bindings) {
        let here: HashMap<&str, &str> = one
            .bindings
            .iter()
            .map(|(p, n)| (p.as_str(), n.as_str()))
            .collect();
        for (prefix, name) in source.bindings.iter() {
            match here.get(prefix.as_str()) {
                Some(n) if n == name => {}
                None if !prefix.is_empty() && !name.is_empty() => {
                    let _ = write!(by, " xmlns:{prefix}=\"{}\"", escaped(name));
                }
                _ => return None,
            }
        }
    }
    let own = one.attributes.iter().filter(|(k, _)| k != "ref");
    let has: HashSet<&str> = one.attributes.iter().map(|(k, _)| k.as_str()).collect();
    let more = source.attributes.iter();
    let more = more.filter(|(k, _)| !has.contains(k.as_str()));
    by.extend(own.chain(more).map(|(_, raw)| raw.as_str()));
    // Autant de lignes que dans la balise d'origine.
    let tag = &out[one.whole.start..one.inner.start];
    by.extend(std::iter::repeat_n('\n', tag.matches('\n').count()));
    by.push('>');
    by.push_str(&out[one.inner.clone()]);
    by.push_str(&text[source.inner.clone()].replace('\n', " "));
    match &out[one.inner.end..one.whole.end] {
        "" => {
            let _ = write!(by, "</{}>", one.name);
        }
        end => by.push_str(end),
    }
    Some(by)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const SOURCE: &str = "<ContentProtection schemeIdUri=\"urn:x\" refId=\"k\">";
    const CITE: &str = "<ContentProtection schemeIdUri=\"urn:x\" ref=\"k\"/>";

    /// Source longue, citée par beaucoup, partie avec son `AdaptationSet` alors qu'une autre, identique, reste :
    /// (MPD de départ, MPD réduit).
    fn hostile(long: usize, cites: usize) -> (String, String) {
        let source = format!("{SOURCE}{}</ContentProtection>", "A".repeat(long));
        let cites = CITE.repeat(cites);
        let mpd = |first: &str| {
            format!(
                "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"><Period>{first}<AdaptationSet>{source}{cites}\
                 </AdaptationSet></Period></MPD>"
            )
        };
        let whole = mpd(&format!("<AdaptationSet>{source}</AdaptationSet>"));
        (whole, mpd(""))
    }

    /// Une source n'est comparée qu'une fois à celle qui reste, si nombreuses que soient ses citations.
    #[ma_trace::covers("COPY.PLAY.01")]
    #[test]
    fn many_citations_of_a_long_source_stay_linear() {
        let (text, out) = hostile(8 << 20, 100_000);
        let start = Instant::now();
        // Comparée à chaque citation : 800 Go à relire.
        let late = &mut || start.elapsed() > Duration::from_secs(10);
        let got = relinked(&text, out.clone(), &HashSet::new(), late);
        assert!(got.as_ref() == Some(&out), "annulé : {}", got.is_none());
    }

    /// L'annulation est vue pendant le raccord des citations, pas seulement pendant les lectures.
    #[ma_trace::covers("COPY.PLAY.01")]
    #[test]
    fn relinking_can_be_cancelled() {
        let (text, out) = hostile(16, 5_000);
        let (mut read, mut calls) = (0u32, 0u32);
        for t in [&text, &out] {
            protections(t, &mut || {
                read += 1;
                false
            })
            .unwrap();
        }
        let got = relinked(&text, out, &HashSet::new(), &mut || {
            calls += 1;
            calls > read
        });
        assert!(got.is_none());
    }
}
