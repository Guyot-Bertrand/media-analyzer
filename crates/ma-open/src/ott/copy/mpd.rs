//! Copie locale d'un MPD (`NET.DL.03`) : réécriture ([`rewrite`]) et contrôle final ([`confine`])
//! des URI qu'extrait [`ma_dash::mpd_uris`]. Le MPD vient d'un serveur : rien n'y est cru.
//!
//! - **Chaîne des `BaseURL`** : une URI se résout à travers elles. Une `BaseURL` devient relative
//!   si elle est une ressource du plan ou mène à une ressource du plan ; sinon elle devient
//!   absolue, et ce qui en dépend reste distant (Representation non choisie). Une `BaseURL` de
//!   rechange (seconde de son niveau) reste toujours distante.
//! - **Modèles** : développés avec les valeurs réelles des Representations, `$Number$` et `$Time$`
//!   avec des chiffres. Un texte réécrit n'est gardé que si, développé pour **chaque**
//!   Representation, il désigne la même ressource que l'original ; à défaut il reste distant. Un
//!   modèle est du plan si l'un de ses développements en est ; les autres (Representation non
//!   choisie d'un modèle partagé) désignent un fichier absent, sous le dossier d'un hôte du plan.
//! - **Une valeur, plusieurs chaînes** : un texte hérité par des Representations à `BaseURL`
//!   différentes doit convenir à toutes ; sinon il devient absolu, ou refusé.
//! - **Tout lecteur** : la copie doit rester sous la destination même lue par un autre programme, qui
//!   ignore les espaces de noms ou la casse, ne voit pas une `BaseURL` (CDATA, préfixe), colle des
//!   textes au lieu de résoudre des URL, ou substitue `$RepresentationID$` dans tout le chemin
//!   (`FFmpeg`). Un texte relatif n'est donc écrit que s'il est **simple** ([`Steps`] : caractères
//!   d'une liste admise, sans « & », ni segment vide) et ne remonte pas au-dessus de la
//!   destination même sans les `BaseURL` qui le précèdent, et sans identifiant `$…$` hors d'un
//!   modèle ([`names_identifier`]) ; une adresse absolue, sous sa forme canonique ([`canonical`])
//!   et sans blanc devant elle ([`leading_blank`]). À défaut : absolu, ou refusé.
//! - **« & »** : `FFmpeg` réécrit le contenu de ses nœuds `BaseURL`, que libxml2 relit comme du XML.
//!   « &…; » y disparaît ; un « & » seul fait perdre tout le texte (2.9 à 2.12) ou disparaît seul
//!   (2.13 et suivantes : `.&.` devient « .. », `&/x/` un chemin absolu). Aucun texte du serveur
//!   gardé local n'en porte donc ; la ressource reste distante.
//! - **Valeurs insérées** : un modèle ne reste local que si toute valeur qu'un lecteur pourrait y
//!   insérer (chaque `@id` et chaque `@bandwidth` à sa portée, lus ou non par le modèle) est
//!   inoffensive par elle-même : des chiffres, ou un identifiant sans séparateur, « % », « : » ni
//!   « $ ». Aucune passe de substitution ne peut alors en faire sortir, quel que soit leur ordre.
//! - **Emplacement** ([`check_location`]) : un MPD rangé sous un chemin que des lecteurs coupent
//!   (« ? », « # »), relisent comme du XML (« & » dans l'adresse ; dans la destination, résolue,
//!   « &…; » ou un dossier réduit à rien, « . » ou « .. » sans ses « & »), substituent (`$Time$`)
//!   ou réduisent (`%2e%2e`) est refusé en entier.
//! - **Refus** : `file:`, sortie au-dessus de la racine du serveur, URI illisible ou trop longue,
//!   modèle invalide, `@id` qui change le chemin ([`path_safe_id`]), valeur qui finirait un encodage
//!   (`%$Number$E`) ; ce qui dépend d'une `BaseURL` refusée l'est aussi.
//! - **Bornes** : [`ma_dash::MAX_URIS_PER_ELEMENT`] URI par élément, celles de l'extracteur,
//!   [`MAX_WORK_BYTES`] octets d'URI examinés ; annulable.

use super::{
    Allowed, BudgetCause, Class, CopyError, LocationCause, MAX_REL_DEPTH, MAX_URI_BYTES,
    ManifestKind, Output, Planned, PlaylistUrl, REFUSED_URI, Rewritten, Seg, SpanRole,
    TemplateVars, Ticker, UriSpan, cancelled, classify, host_seg, local_walk, net_error, over,
    percent_decode, place, refused_url, rel_segs, relative, remote_only, reserved, safe_rel,
    same_resource, web,
};
use std::collections::HashSet;
use std::ops::Range;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};

use ma_dash::{DashError, MAX_FORMAT_WIDTH, MAX_URIS_PER_ELEMENT, Template, path_safe_id};
use ma_io::NetErrorKind;
use url::Url;

/// Octets d'URI (résolues, développées, comparées) examinés au plus pour un MPD, chaque examen en
/// comptant [`WORK_STEP`] de plus et chaque essai d'un modèle contre un nom [`WORK_TRIAL`] plus la
/// longueur des URL qu'il résout ;
/// au-delà, `ManifestBudget`. 200 000 `SegmentURL` en demandent environ 100 Mio, un million de
/// places héritées environ 800 Mio (`mpd_budget_real_constants`).
const MAX_WORK_BYTES: u64 = 4 << 30;
const WORK_STEP: u64 = 64;
const WORK_TRIAL: usize = 1 << 10;
/// Travail entre deux lectures du jeton d'annulation.
const CANCEL_WORK: u64 = 64 << 10;

/// Valeurs de `$Number$` et `$Time$` d'un développement d'essai. Avec une valeur de `OTHER`, tous
/// les chiffres de la variable changent, et rien d'autre : sa place s'en déduit, quels que soient
/// les chiffres écrits autour d'elle.
const NUMBER: u64 = 1_111_111_111_111_111_111;
const TIME: u64 = 2_222_222_222_222_222_222;
const OTHER: u64 = 3_333_333_333_333_333_333;

/// URI du MPD `text` ([`super::spans`]).
pub(super) fn spans(text: &str, cancel: &AtomicBool, on: &Url) -> Result<Vec<UriSpan>, CopyError> {
    let stop = &mut || cancel.load(Ordering::Relaxed);
    let found = match ma_dash::mpd_uris_cancellable(text, stop) {
        None => return Err(cancelled(on)),
        Some(Ok(v)) => v,
        Some(Err(DashError::TooLarge { .. })) => return Err(over(BudgetCause::Rewrite, false)),
        Some(Err(e)) => {
            return Err(net_error(NetErrorKind::Protocol, on, &e.to_string()).into());
        }
    };
    let mut ticker = Ticker { n: 0, cancel };
    for element in found.chunk_by(|a, b| a.tag == b.tag) {
        if ticker.tick() {
            return Err(cancelled(on));
        }
        // Une valeur rendue sous plusieurs chaînes ne compte qu'une fois.
        let n = element.chunk_by(|a, b| a.range == b.range).count();
        if n > MAX_URIS_PER_ELEMENT {
            return Err(over(BudgetCause::UrisPerElement, false));
        }
    }
    let mut out = Vec::with_capacity(found.len());
    for u in found {
        if ticker.tick() {
            return Err(cancelled(on));
        }
        out.push(UriSpan {
            range: u.range,
            remote: u.remote,
            base_chain: u.base_chain,
            template: u.template.then(|| {
                let doubtful = u.doubtful;
                let (rep_ids, bandwidths) = u
                    .rep_scope
                    .into_iter()
                    .map(|(id, bw)| (id, bw.unwrap_or(0)))
                    .unzip();
                TemplateVars {
                    rep_ids,
                    bandwidths,
                    doubtful,
                }
            }),
            role: match (u.element, u.alternate) {
                (_, true) => SpanRole::Alternate,
                ("BaseURL", false) => SpanRole::Base,
                _ => SpanRole::Leaf,
            },
            attribute: u.attr.is_some(),
        });
    }
    Ok(out)
}

/// Noms locaux triés, pour trouver ceux qu'un modèle développe.
#[derive(Default)]
pub(super) struct Names<'a>(Vec<&'a str>);

impl<'a> Names<'a> {
    /// Annulable : trié par tranches, que le dernier tri réunit d'un passage.
    pub(super) fn new(
        rels: impl Iterator<Item = &'a Path>,
        cancel: &AtomicBool,
        on: &Url,
    ) -> Result<Names<'a>, CopyError> {
        let mut ticker = Ticker { n: 0, cancel };
        let mut v: Vec<&str> = Vec::new();
        for r in rels {
            if ticker.tick() {
                return Err(cancelled(on));
            }
            v.extend(r.to_str());
        }
        for part in v.chunks_mut(1 << 15) {
            if cancel.load(Ordering::Relaxed) {
                return Err(cancelled(on));
            }
            part.sort_unstable();
        }
        // Stable : seul ce tri tire parti des tranches déjà en ordre.
        #[allow(clippy::stable_sort_primitive)]
        v.sort();
        Ok(Names(v))
    }

    /// Noms qui commencent par `prefix`, à partir du premier qui suit `prefix` + `from`.
    fn after<'s>(&'s self, prefix: &'s str, from: &str) -> impl Iterator<Item = &'a str> + 's {
        let first = format!("{prefix}{from}");
        let i = self.0.partition_point(|n| **n < *first);
        self.0[i..]
            .iter()
            .copied()
            .take_while(move |n| n.starts_with(prefix))
    }

    /// Vrai si un nom est `render(numéro, instant)` pour un numéro et un instant quelconques, et
    /// que `hit` l'accepte. `render` : nom que donne le modèle, `None` s'il n'en donne pas.
    ///
    /// `size` : octets que `render` résout à chaque essai.
    fn developed(
        &self,
        work: &mut Work<'_>,
        size: usize,
        render: &dyn Fn(u64, u64) -> Option<String>,
        hit: &dyn Fn(&str, u64, u64) -> bool,
    ) -> Result<bool, CopyError> {
        // Un essai développe et résout le modèle jusqu'à deux fois, plusieurs passes par octet : poids
        // mesuré pour que des URL longues ne coûtent pas plus de temps que des courtes.
        let trial = WORK_TRIAL + 16 * size;
        let Some(shown) = render(NUMBER, TIME) else {
            return Ok(false);
        };
        let spot = |other: Option<String>| {
            let other = other.unwrap_or_default();
            (other != shown).then(|| (common(&shown, &other), common_end(&shown, &other)))
        };
        let (number, time) = (spot(render(OTHER, TIME)), spot(render(NUMBER, OTHER)));
        let (at, number_first) = match (number, time) {
            (None, None) => {
                work.spend(shown.len())?;
                return Ok(self.0.binary_search(&&*shown).is_ok() && hit(&shown, NUMBER, TIME));
            }
            (Some((n, _)), Some((t, _))) if t < n => (t, false),
            (Some((n, _)), _) => (n, true),
            (None, Some((t, _))) => (t, false),
        };
        // Ce qui suit la dernière valeur ne dépend d'aucune : écarte d'un coup les noms d'une
        // autre famille.
        let end = [number, time].into_iter().flatten().map(|(_, e)| e).min();
        let tail = &shown[shown.len() - end.unwrap_or(0)..];
        let from = first_digit(&shown, at);
        for name in self.after(&shown[..from], "0") {
            work.spend(name.len())?;
            if digits(name, from).is_empty() {
                break;
            }
            if !name.ends_with(tail) {
                continue;
            }
            for v in values(name, from, at) {
                work.spend(trial)?;
                let (n, t) = if number_first { (v, TIME) } else { (NUMBER, v) };
                let Some(got) = render(n, t) else { continue };
                if got == name {
                    if hit(name, n, t) {
                        return Ok(true);
                    }
                    continue;
                }
                // Modèle à numéro **et** instant : le second se lit après le premier.
                let (n, t) = if number_first { (v, OTHER) } else { (OTHER, v) };
                let Some(other) = render(n, t).filter(|o| *o != got) else {
                    continue;
                };
                let at = common(&got, &other);
                let from = first_digit(&got, at);
                if name.get(..from) != Some(&got[..from]) {
                    continue;
                }
                for w in values(name, from, at) {
                    work.spend(trial)?;
                    let (n, t) = if number_first { (v, w) } else { (w, v) };
                    if render(n, t).as_deref() == Some(name) && hit(name, n, t) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }
}

/// Octets de tête communs à `a` et `b`, ramenés à un début de caractère.
fn common(a: &str, b: &str) -> usize {
    let n = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    (0..=n).rev().find(|i| a.is_char_boundary(*i)).unwrap_or(0)
}

/// Octets de fin communs à `a` et `b`, ramenés à un début de caractère.
fn common_end(a: &str, b: &str) -> usize {
    let ends = a.bytes().rev().zip(b.bytes().rev());
    let n = ends.take_while(|(x, y)| x == y).count();
    (0..=n)
        .rev()
        .find(|i| a.is_char_boundary(a.len() - i))
        .unwrap_or(0)
}

/// Place du premier chiffre possible d'une valeur vue en `at` : un nombre de 20 chiffres occupe
/// le dernier zéro qu'un format large (`%020d`) met devant les 19 chiffres d'une valeur d'essai.
fn first_digit(shown: &str, at: usize) -> usize {
    at - usize::from(shown[..at].ends_with('0'))
}

/// Chiffres de `s` à partir de `at`, au plus la largeur d'un format.
fn digits(s: &str, at: usize) -> &str {
    let rest = s.get(at..).unwrap_or_default();
    let n = rest
        .bytes()
        .take(MAX_FORMAT_WIDTH)
        .take_while(u8::is_ascii_digit)
        .count();
    &rest[..n]
}

/// Nombres que peuvent écrire les chiffres de `name` lus en `at`, puis en `from` s'il est avant,
/// du plus long au plus court (un chiffre du modèle peut suivre la valeur).
fn values(name: &str, from: usize, at: usize) -> impl Iterator<Item = u64> + '_ {
    [Some(at), (from < at).then_some(from)]
        .into_iter()
        .flatten()
        .flat_map(move |i| {
            let d = digits(name, i);
            (1..=d.len()).rev().filter_map(|n| d[..n].parse().ok())
        })
}

/// Travail fait, borné et annulable.
struct Work<'a> {
    left: u64,
    /// Travail depuis la dernière lecture du jeton.
    unread: u64,
    cancel: &'a AtomicBool,
    on: &'a Url,
}

impl<'a> Work<'a> {
    fn new(cancel: &'a AtomicBool, on: &'a Url) -> Work<'a> {
        Work {
            left: MAX_WORK_BYTES,
            unread: 0,
            cancel,
            on,
        }
    }

    fn spend(&mut self, bytes: usize) -> Result<(), CopyError> {
        let spent = WORK_STEP + bytes as u64;
        self.unread += spent;
        if self.unread >= CANCEL_WORK {
            self.unread = 0;
            if self.cancel.load(Ordering::Relaxed) {
                return Err(cancelled(self.on));
            }
        }
        self.left = self
            .left
            .checked_sub(spent)
            .ok_or_else(|| over(BudgetCause::Rewrite, false))?;
        Ok(())
    }
}

/// Octets que coûte une résolution sous ce niveau (longueur de son URL).
trait Cost {
    fn cost(&self) -> usize;
}

impl Cost for Option<Url> {
    fn cost(&self) -> usize {
        self.as_ref().map_or(0, |u| u.as_str().len())
    }
}

impl Cost for Option<Spot> {
    fn cost(&self) -> usize {
        self.as_ref().map_or(0, |s| s.url.as_str().len())
    }
}

impl Cost for Level {
    fn cost(&self) -> usize {
        self.url.as_str().len()
    }
}

/// États des niveaux d'une chaîne de `BaseURL`, le début commun avec la chaîne précédente gardé (au
/// plus un état par niveau en mémoire).
struct Chain<L>(Vec<(usize, L)>);

impl<L: Cost> Chain<L> {
    /// État au bout de `chain` depuis `root` ; `step` : état d'une `BaseURL` sous celui du dessus.
    fn at<'s>(
        &'s mut self,
        root: &'s L,
        chain: &[Range<usize>],
        work: &mut Work<'_>,
        step: &mut dyn FnMut(&L, &Range<usize>) -> L,
    ) -> Result<&'s L, CopyError> {
        let common = chain
            .iter()
            .zip(&self.0)
            .take_while(|(r, (at, _))| r.start == *at)
            .count();
        self.0.truncate(common);
        for r in &chain[common..] {
            let up = self.0.last().map_or(root, |(_, l)| l);
            work.spend(up.cost() + r.len())?;
            let next = step(up, r);
            self.0.push((r.start, next));
        }
        Ok(self.0.last().map_or(root, |(_, l)| l))
    }
}

/// Valeur lue de l'URI `range`, sans ses blancs de bord ; `None` : entité inconnue.
fn value(text: &str, range: &Range<usize>, attribute: bool) -> Option<String> {
    let v = ma_dash::uri_value(&text[range.clone()], attribute)?;
    Some(v.trim().to_owned())
}

/// Octets de blancs juste avant l'URI `range` : ceux que l'extracteur laisse hors d'elle.
fn blank_before(text: &str, range: &Range<usize>) -> usize {
    let head = &text[..range.start];
    head.len() - head.trim_end().len()
}

/// Vrai si un blanc peut précéder l'URI `range` : écrit tel quel devant elle, ou encodé
/// (`&#x2028;`, toute référence en tête compte). Un lecteur qui ne le retire pas (`FFmpeg`) ne
/// reconnaît plus une adresse `http`, et ouvre le texte comme un fichier du dossier courant.
fn leading_blank(text: &str, range: &Range<usize>) -> bool {
    let first = |c: char| c == '&' || c.is_whitespace();
    blank_before(text, range) > 0 || text[range.clone()].starts_with(first)
}

/// `by` à écrire à la place du texte `raw` : échappé une fois, pour un attribut (entre guillemets ou
/// apostrophes) comme pour un texte ; autant de fins de ligne que `raw`, à la fin (blancs de bord
/// d'une URI), pour qu'aucun élément ne change de ligne.
fn written(raw: &str, by: &str) -> String {
    let mut out = String::with_capacity(by.len() + 8);
    for c in by.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out.extend(raw.matches('\n'));
    out
}

/// `v` joint à `base` ; `None` s'il ne se résout pas, ou est plus long que [`MAX_URI_BYTES`].
fn join(base: &Url, v: &str) -> Option<Url> {
    if v.len() > MAX_URI_BYTES {
        return None;
    }
    base.join(v)
        .ok()
        .filter(|u| u.as_str().len() <= MAX_URI_BYTES)
}

/// Vrai si `v`, décodé, nomme un identifiant de modèle (`$RepresentationID$`…, à la casse près) :
/// hors d'un modèle, un autre lecteur le substituerait dans le chemin.
fn names_identifier(v: &str) -> bool {
    if !v.contains(['$', '%']) {
        return false;
    }
    // `%05d` d'un format se décoderait : lu tel quel aussi.
    [Some(v.to_owned()), percent_decode(v)]
        .into_iter()
        .flatten()
        .any(|v| {
            let v = v.to_ascii_lowercase();
            [
                "representationid",
                "bandwidth",
                "number",
                "subnumber",
                "time",
            ]
            .iter()
            .any(|n| {
                let mark = format!("${n}");
                v.match_indices(&mark)
                    .any(|(i, _)| v[i + mark.len()..].starts_with(['$', '%']))
            })
        })
}

/// Pas d'un chemin relatif, comptés sur le texte : dossiers remontés au plus haut, et profondeur
/// finale. Un « .. » encodé remonte (lecteur d'URL) sans qu'aucun lecteur n'en descende ; un dossier
/// à « & », « ? » ou « # » encodés, et ce qui le suit, ne descend pas (coupé ou relu là par un
/// lecteur qui décode).
#[derive(Clone, Copy)]
struct Steps {
    climb: usize,
    end: isize,
}

impl Steps {
    /// `None` : texte que deux lecteurs liraient différemment (absolu, caractère hors de la liste
    /// admise, dont « & », [`place::ambiguous`], segment vide, séparateur ou contrôle encodé,
    /// « : » qui se lirait comme un schéma), ou nom que la copie se réserve ([`reserved`], « / » de fin
    /// ou non) : un lecteur qui ne voit pas la `BaseURL` distante y lirait l'original du MPD, gardé tel
    /// que servi.
    fn of(v: &str) -> Option<Steps> {
        if v.is_empty() {
            return Some(Steps { climb: 0, end: 0 });
        }
        if place::ambiguous(v).is_some() {
            return None;
        }
        if v.split('/').next().is_some_and(|s| s.contains(':')) {
            return None;
        }
        let (mut end, mut low) = (0isize, 0isize);
        let mut cut = false;
        let mut segs = v.split('/').peekable();
        while let Some(s) = segs.next() {
            let last = segs.peek().is_none();
            if s.is_empty() && !last {
                return None;
            }
            let d = percent_decode(s)?;
            if d.contains(['/', '\\']) || d.chars().any(char::is_control) || reserved(&d) {
                return None;
            }
            cut |= place::ambiguous(&d).is_some();
            match &*d {
                "." => {}
                ".." => {
                    end -= 1;
                    low = low.min(end);
                }
                _ if last || cut => {}
                _ => end += 1,
            }
        }
        Some(Steps {
            climb: low.unsigned_abs(),
            end,
        })
    }
}

/// Profondeur sous la destination la plus faible qu'un lecteur puisse donner à un niveau, chaque
/// `BaseURL` lue ou non ; `None` : aucun texte relatif n'y est admis.
type Floor = Option<usize>;

/// Profondeur au plus faible sous la `BaseURL` relative `v` ; `None` si `v` ne peut pas rester
/// relative (`depth` dossiers au-dessus d'elle).
fn under(depth: Floor, v: &str) -> Floor {
    let steps = Steps::of(v)?;
    let depth = depth?;
    depth.checked_sub(steps.climb)?;
    Some(depth.min(depth.saturating_add_signed(steps.end)))
}

/// Refuse un MPD rangé en `rel` sous la destination `root`, résolue
/// ([`super::check_mpd_location`]) : règle commune ([`place::check`]), et aucun identifiant, que des
/// lecteurs substitueraient là aussi ; dans la destination, « & » retirés compris (`$Num&ber$`).
pub(super) fn check_location(rel: &Path, root: Option<&Path>, url: &Url) -> Result<(), CopyError> {
    place::check(ManifestKind::Dash, rel, root, url)?;
    let named = |p: &Path| names_identifier(&p.to_string_lossy());
    let refused = |destination| {
        Err(CopyError::Location {
            cause: LocationCause::Identifier,
            destination,
            url: PlaylistUrl(url.clone()),
        })
    };
    if named(rel) {
        return refused(false);
    }
    if root.is_some_and(|r| named(r) || names_identifier(&place::without_ampersands(r))) {
        return refused(true);
    }
    Ok(())
}

/// Profondeur du dossier où le MPD est rangé, `rel` sous la destination, si aucun lecteur ne la lit
/// autrement.
fn location(rel: Option<&str>, root: Option<&Path>, url: &Url) -> Result<Floor, CopyError> {
    let Some(r) = rel else { return Ok(None) };
    check_location(Path::new(r), root, url)?;
    Ok(Some(r.matches('/').count()))
}

/// Vrai si l'adresse absolue `v` se lit partout comme une adresse `http(s)` : schéma en minuscules,
/// ni « .. », ni « \ », ni blanc.
fn canonical(v: &str) -> bool {
    let Some(rest) = v.strip_prefix("http://").or(v.strip_prefix("https://")) else {
        return false;
    };
    !rest.contains('\\')
        && !rest.contains(|c: char| c.is_whitespace() || c.is_control())
        && !rest
            .split(['/', '?', '#'])
            .any(|s| s.to_ascii_lowercase().replace("%2e", ".") == "..")
}

/// Vrai si `v` peut rester comme URI distante : adresse canonique, ou identifiant d'un schéma
/// qu'aucun lecteur n'ouvre comme un fichier (`concat:`, `crypto:`… en ouvrent un).
fn stays_remote(v: &str) -> bool {
    let Ok(u) = Url::parse(v) else { return false };
    if web(&u) {
        return canonical(v);
    }
    matches!(u.scheme(), "urn" | "data" | "skd" | "tag" | "ws" | "wss")
        && !v.contains("..")
        && !ma_dash::reads_as_file(v)
}

/// Vrai si le modèle `text`, ses variables lues vides (`@id` ou `@bandwidth` absents), porte un
/// « .. » que son auteur n'a pas écrit (`.$RepresentationID$.`), ou un nom que la copie se réserve
/// (`m.mpd.orig$RepresentationID$`).
fn climbs_when_empty(text: &str) -> bool {
    text.split('/')
        .filter(|s| s.contains('$'))
        .map(|s| s.split('$').step_by(2).collect::<String>())
        .any(|s| s == ".." || reserved(&s))
}

/// Une valeur et, si c'est un modèle, de quoi la développer.
struct Model<'a> {
    text: &'a str,
    template: Option<(Template, &'a TemplateVars)>,
}

impl<'a> Model<'a> {
    /// `None` : modèle invalide, ou dont une valeur, absente comprise, change le chemin.
    fn new(text: &'a str, vars: Option<&'a TemplateVars>) -> Option<Model<'a>> {
        let Some(vars) = vars else {
            return Some(Model {
                text,
                template: None,
            });
        };
        let t = Template::parse(text).ok()?;
        if vars.doubtful
            || t.splits_escape()
            || climbs_when_empty(text)
            // Le nom seul suffit (`$$RepresentationID$$`) : un lecteur le substitue sans lire `$$`.
            || (text.to_ascii_lowercase().contains("representationid")
                && !vars.rep_ids.iter().all(|id| path_safe_id(id)))
        {
            return None;
        }
        Some(Model {
            text,
            template: Some((t, vars)),
        })
    }

    /// Autre texte pour les mêmes Representations.
    fn with<'b>(&self, text: &'b str) -> Option<Model<'b>>
    where
        'a: 'b,
    {
        Model::new(text, self.template.as_ref().map(|(_, v)| *v))
    }

    /// Nombre de développements différents (numéro et instant à part) ; au moins un.
    fn cases(&self) -> usize {
        match &self.template {
            Some((t, v)) if t.varies_by_representation() => v.rep_ids.len().max(1),
            _ => 1,
        }
    }

    /// Vrai si le modèle, pour une de ses Representations, donne un nom que la copie se réserve
    /// ([`reserved`]) ; à juger même sous une `BaseURL` refusée, qu'un autre lecteur peut ne pas voir.
    fn names_reserved(&self, work: &mut Work<'_>) -> Result<bool, CopyError> {
        for case in 0..self.cases() {
            work.spend(self.text.len())?;
            let v = self.expand(case, NUMBER, TIME).unwrap_or_default();
            if v.split('/')
                .any(|s| reserved(s) || percent_decode(s).is_some_and(|d| reserved(&d)))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Développement `case` ; `None` : trop long.
    fn expand(&self, case: usize, number: u64, time: u64) -> Option<String> {
        let Some((t, v)) = &self.template else {
            return Some(self.text.to_owned());
        };
        let id = v.rep_ids.get(case).map_or("0", String::as_str);
        let bandwidth = v.bandwidths.get(case).copied().unwrap_or(0);
        t.expand(id, number, bandwidth, time)
    }
}

/// Où mène un niveau de la copie réécrite.
enum Place {
    /// Fichier ou dossier (dernier segment vide) de la copie : `<hôte>/<chemin>`.
    Local(Vec<Seg>),
    /// Reste distant.
    Remote,
    /// Refusé : rien ne s'y résout.
    Refused,
}

/// Un niveau de la chaîne : son URL distante, et où il mène dans la copie.
struct Level {
    url: Url,
    place: Place,
    floor: Floor,
}

/// Sort d'une URI.
enum Fate {
    Keep,
    Rewrite(String),
    Refused(Url),
    /// Relative à une `BaseURL` refusée : ne désigne rien.
    Dead,
}

/// Segments locaux de l'URL d'une `BaseURL` : comme [`rel_segs`], dernier segment vide admis
/// (dossier).
fn base_segs(url: &Url) -> Option<Vec<Seg>> {
    if !url.path().ends_with('/') {
        return rel_segs(url);
    }
    // Le dossier, par un fichier fictif : la requête d'un dossier ne compte pas.
    let mut dir = url.clone();
    dir.set_query(None);
    dir.set_fragment(None);
    if url.path() == "/" {
        return Some(vec![host_seg(url)?, (String::new(), String::new())]);
    }
    let mut segs = rel_segs(&dir.join("x").ok()?)?;
    if segs.len() > MAX_REL_DEPTH {
        return None;
    }
    *segs.last_mut()? = (String::new(), String::new());
    Some(segs)
}

fn same_names(walked: &[String], target: &[Seg]) -> bool {
    walked.len() == target.len() && walked.iter().zip(target).all(|(a, b)| *a == b.0)
}

/// `from` sous la destination : un texte réécrit passe d'un dossier d'hôte à un autre par elle, sans
/// jamais remonter plus haut ([`local_walk`]).
fn under_root(from: &[Seg]) -> Vec<Seg> {
    let mut v = Vec::with_capacity(from.len() + 1);
    v.push((String::new(), String::new()));
    v.extend_from_slice(from);
    v
}

/// Chemin relatif de `from` vers `target`, jamais vide.
fn relative_to(from: &[Seg], target: &[Seg]) -> String {
    let s = relative(from, target);
    if s.is_empty() { "./".to_owned() } else { s }
}

/// `$` doublé : texte littéral d'un modèle.
fn literal(s: &str) -> String {
    s.replace('$', "$$")
}

struct Rewriter<'t, 'p> {
    text: &'t str,
    planned: Option<Planned<'p>>,
    /// Places des `BaseURL` qui sont du plan ou y mènent ; `None` : toutes.
    needed: Option<HashSet<usize>>,
}

impl Rewriter<'_, '_> {
    fn in_plan(&self, url: &Url) -> bool {
        let Some(p) = &self.planned else {
            return true;
        };
        safe_rel(url)
            .and_then(|r| (p.url_of)(&r))
            .is_some_and(|x| same_resource(x, url))
    }

    /// Vrai si le développement `case` de `m`, sous `base`, est une ressource du plan.
    fn case_in_plan(
        &self,
        m: &Model<'_>,
        case: usize,
        base: &Url,
        work: &mut Work<'_>,
    ) -> Result<bool, CopyError> {
        let url = |n, t| m.expand(case, n, t).and_then(|v| join(base, &v));
        let Some(p) = &self.planned else {
            return Ok(true);
        };
        work.spend(m.text.len() + base.as_str().len())?;
        if m.template.is_none() {
            return Ok(url(0, 0).is_some_and(|u| self.in_plan(&u)));
        }
        p.names.developed(
            work,
            m.text.len() + base.as_str().len(),
            &|n, t| {
                let rel = safe_rel(&url(n, t)?)?;
                rel.to_str().map(str::to_owned)
            },
            &|_, n, t| url(n, t).is_some_and(|u| self.in_plan(&u)),
        )
    }

    /// Premier passage : `BaseURL` qui sont une ressource du plan, ou par lesquelles une ressource
    /// du plan se résout.
    fn find_needed(
        &mut self,
        spans: &[UriSpan],
        base: &Url,
        work: &mut Work<'_>,
    ) -> Result<(), CopyError> {
        if self.planned.is_none() {
            return Ok(());
        }
        let mut needed = HashSet::new();
        let root = Some(base.clone());
        let mut chain: Chain<Option<Url>> = Chain(Vec::new());
        let text = self.text;
        let resolve = |up: &Option<Url>, r: &Range<usize>| -> Option<Url> {
            let v = value(text, r, false)?;
            up.as_ref()
                .map_or_else(|| Url::parse(&v).ok(), |b| join(b, &v))
                .filter(web)
        };
        for s in spans {
            if s.remote
                || s.role == SpanRole::Alternate
                || s.base_chain.is_empty() && s.role == SpanRole::Leaf
            {
                continue;
            }
            work.spend(s.range.len())?;
            let at = chain.at(&root, &s.base_chain, work, &mut |up, r| resolve(up, r))?;
            let used = if s.role == SpanRole::Base {
                resolve(at, &s.range).is_some_and(|u| self.in_plan(&u))
            } else {
                let v = value(text, &s.range, s.attribute);
                let m = v.as_ref().and_then(|v| Model::new(v, s.template.as_ref()));
                let mut used = false;
                if let (Some(m), Some(base)) = (m, at) {
                    for case in 0..m.cases() {
                        used = self.case_in_plan(&m, case, base, work)?;
                        if used {
                            break;
                        }
                    }
                }
                used
            };
            if used {
                needed.extend(s.base_chain.iter().map(|r| r.start));
                if s.role == SpanRole::Base {
                    needed.insert(s.range.start);
                }
            }
        }
        self.needed = Some(needed);
        Ok(())
    }

    /// `BaseURL` de valeur `v` sous `up` : son sort, et le niveau qu'elle ouvre. `local` : du plan ou
    /// y mène.
    fn base(&self, up: &Level, v: Option<&str>, local: bool) -> (Fate, Level) {
        let refused = |url: Url| {
            let level = Level {
                url: up.url.clone(),
                place: Place::Refused,
                floor: None,
            };
            (Fate::Refused(url), level)
        };
        let Some(v) = v else {
            return refused(refused_url(""));
        };
        let absolute = Url::parse(v).ok();
        if absolute.is_none() && matches!(up.place, Place::Refused) {
            return refused(refused_url(v));
        }
        let url = match join(&up.url, v) {
            Some(u) if web(&u) => u,
            Some(u) => return refused(u),
            None => return refused(refused_url(v)),
        };
        let relative_path = absolute.is_none() && !v.starts_with('/');
        let from = match &up.place {
            Place::Local(segs) => Some(segs.clone()),
            _ => base_segs(&up.url),
        };
        let mut walked = None;
        if relative_path && let Some(from) = &from {
            match local_walk(from, v) {
                Err(()) => return refused(url),
                Ok(w) => walked = w,
            }
        }
        // Texte relatif gardé ou écrit : simple pour tout lecteur, et sans identifiant.
        let admitted = |v: &str| {
            let floor = under(up.floor, v)?;
            (!names_identifier(v)).then_some(floor)
        };
        if let Place::Local(from) = &up.place
            && local
        {
            let Some(mut target) = base_segs(&url) else {
                return refused(url);
            };
            let dir = target.last().is_none_or(|s| s.0.is_empty());
            if !dir && !self.in_plan(&url) {
                // Fichier hors du plan, qui ne sert que de dossier à d'autres URI.
                if let Some(last) = target.last_mut() {
                    *last = (String::new(), String::new());
                }
            }
            let kept = walked.is_some_and(|w| same_names(&w, &target));
            let text = relative_to(from, &target);
            let choice = if kept && let Some(floor) = admitted(v) {
                Some((Fate::Keep, floor))
            } else {
                admitted(&text).map(|floor| (Fate::Rewrite(text), floor))
            };
            if let Some((fate, floor)) = choice {
                let place = Place::Local(target);
                let floor = Some(floor);
                return (fate, Level { url, place, floor });
            }
            // Aucun chemin relatif sûr : distante, comme ce qui en dépend.
        }
        // Distante : absolue, sauf sous une `BaseURL` déjà distante.
        let (kept, floor) = match &absolute {
            Some(a) => (*a == url && canonical(v), up.floor),
            None => match admitted(v) {
                Some(f) if matches!(up.place, Place::Remote) => (true, Some(f)),
                _ => (false, up.floor),
            },
        };
        let fate = if kept {
            Fate::Keep
        } else {
            Fate::Rewrite(url.to_string())
        };
        let place = Place::Remote;
        (fate, Level { url, place, floor })
    }

    /// Vrai si `c`, écrit à la place de `m` sous `at`, désigne pour chaque Representation la même
    /// ressource, pour tout lecteur : à distance, ou (`local`) son fichier dans la copie.
    fn designates(
        c: &Model<'_>,
        m: &Model<'_>,
        at: &Level,
        local: bool,
        work: &mut Work<'_>,
    ) -> Result<bool, CopyError> {
        if c.template.is_none() && Url::parse(c.text).is_err() && names_identifier(c.text) {
            return Ok(false);
        }
        for case in 0..m.cases().max(c.cases()) {
            work.spend(c.text.len() + m.text.len() + 2 * at.url.as_str().len())?;
            let case = |x: &Model<'_>| x.expand(case.min(x.cases() - 1), NUMBER, TIME);
            let (Some(want), Some(got)) = (case(m).and_then(|v| join(&at.url, &v)), case(c)) else {
                return Ok(false);
            };
            let same = if let Ok(u) = Url::parse(&got) {
                u == want && canonical(&got)
            } else if under(at.floor, &got).is_none() {
                false
            } else {
                match &at.place {
                    Place::Refused => false,
                    Place::Remote => join(&at.url, &got).is_some_and(|u| u == want),
                    Place::Local(from) => {
                        local
                            && !got.starts_with(['/', '\\'])
                            && matches!(
                                (local_walk(&under_root(from), &got), rel_segs(&want)),
                                (Ok(Some(w)), Some(t)) if same_names(&w[1..], &t)
                            )
                    }
                }
            };
            if !same {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Sort de l'URI copiée `m` sous `at`, et si elle est du plan.
    fn leaf(
        &self,
        m: &Model<'_>,
        at: &Level,
        work: &mut Work<'_>,
    ) -> Result<(Fate, bool), CopyError> {
        let absolute = Url::parse(m.text).is_ok();
        if !absolute && matches!(at.place, Place::Refused) {
            return Ok((Fate::Dead, false));
        }
        let refused = |url| Ok((Fate::Refused(url), false));
        let mut planned = false;
        for case in 0..m.cases() {
            work.spend(m.text.len() + at.url.as_str().len())?;
            let Some(v) = m.expand(case, NUMBER, TIME) else {
                return refused(refused_url(m.text));
            };
            let url = match join(&at.url, &v) {
                Some(u) if web(&u) => u,
                Some(u) => return refused(u),
                None => return refused(refused_url(m.text)),
            };
            if let Place::Local(from) = &at.place {
                let climbs = !absolute && !v.starts_with('/') && local_walk(from, &v).is_err();
                if climbs || rel_segs(&url).is_none() && !remote_only(&url) {
                    return refused(url);
                }
                planned = planned || self.case_in_plan(m, case, &at.url, work)?;
            }
        }
        // Adresse absolue : le `$` d'une base est du texte dans un modèle.
        let templated = m.template.is_some();
        let base = if templated {
            Url::parse(&literal(at.url.as_str())).ok()
        } else {
            Some(at.url.clone())
        };
        let remote = base.and_then(|b| b.join(m.text).ok());
        let mut candidates: Vec<String> = Vec::new();
        match &at.place {
            Place::Local(from) if planned => {
                if !absolute {
                    candidates.push(m.text.to_owned());
                }
                if let Some(target) = remote.as_ref().and_then(rel_segs) {
                    let from: Vec<Seg> = if templated {
                        from.iter().map(|(n, w)| (literal(n), literal(w))).collect()
                    } else {
                        from.clone()
                    };
                    candidates.push(relative_to(&from, &target));
                }
            }
            Place::Local(_) if !absolute => {}
            _ => candidates.push(m.text.to_owned()),
        }
        candidates.extend(remote.as_ref().map(Url::to_string));
        for c in candidates {
            if let Some(x) = m.with(&c)
                && Self::designates(&x, m, at, planned, work)?
            {
                let fate = if c == m.text {
                    Fate::Keep
                } else {
                    Fate::Rewrite(c)
                };
                return Ok((fate, planned));
            }
        }
        refused(refused_url(m.text))
    }
}

/// MPD lu avec la base `base` (URL finale) et rangé à l'emplacement de `stored` (URL demandée),
/// réécrit pour la copie ([`super::rewrite_at`]).
pub(super) fn rewrite(
    text: &str,
    base: &Url,
    stored: &Url,
    planned: Option<Planned<'_>>,
    room: &mut u64,
    cancel: &AtomicBool,
) -> Result<Rewritten, CopyError> {
    let spans = spans(text, cancel, stored)?;
    let mut work = Work::new(cancel, stored);
    let mut rw = Rewriter {
        text,
        planned,
        needed: None,
    };
    rw.find_needed(&spans, base, &mut work)?;
    let rel = safe_rel(stored);
    let rel = rel.as_deref().and_then(Path::to_str);
    let top = Level {
        url: base.clone(),
        place: rel_segs(stored).map_or(Place::Refused, Place::Local),
        floor: location(rel, None, stored)?,
    };
    let local = |r: &Range<usize>| rw.needed.as_ref().is_none_or(|n| n.contains(&r.start));
    let step = &mut |up: &Level, r: &Range<usize>| {
        rw.base(up, value(text, r, false).as_deref(), local(r)).1
    };
    let mut chain = Chain(Vec::new());
    let mut out = Output::new(text, room);
    let mut refused = Vec::new();
    for same in spans.chunk_by(|a, b| a.range == b.range) {
        let first = &same[0];
        let raw = &text[first.range.clone()];
        work.spend(raw.len())?;
        let v = value(text, &first.range, first.attribute);
        let fate = match (&v, first.role) {
            (_, role @ (SpanRole::Base | SpanRole::Alternate)) => {
                let up = chain.at(&top, &first.base_chain, &mut work, step)?;
                let local = role == SpanRole::Base && local(&first.range);
                rw.base(up, v.as_deref(), local).0
            }
            (None, _) => Fate::Refused(refused_url(raw)),
            (Some(v), _) if first.remote => remote_fate(v, base, stored),
            (Some(v), _) => match Model::new(v, first.template.as_ref()) {
                None => Fate::Refused(refused_url(v)),
                Some(_) => shared_fate(&rw, v, same, &mut chain, &top, step, &mut work)?,
            },
        };
        // Commentaire ou CDATA : un autre lecteur n'en lirait qu'un morceau. Blanc devant une
        // adresse : il n'y lirait pas une adresse.
        let split = !first.attribute && raw.contains('<');
        let hidden = v.as_deref().is_some_and(|v| Url::parse(v).is_ok())
            && leading_blank(text, &first.range);
        let by = match fate {
            Fate::Keep if split || hidden => v.clone().unwrap_or_default(),
            Fate::Keep => continue,
            Fate::Rewrite(s) => s,
            Fate::Refused(url) => {
                refused.push(url);
                REFUSED_URI.to_owned()
            }
            Fate::Dead => {
                refused.push(refused_url(v.as_deref().unwrap_or(raw)));
                REFUSED_URI.to_owned()
            }
        };
        // Les blancs laissés devant l'URI partent avec elle : rien ne précède le texte écrit.
        let whole = first.range.start - blank_before(text, &first.range)..first.range.end;
        out.replace(&whole, &written(&text[whole.clone()], &by))?;
    }
    Ok(Rewritten {
        text: out.finish()?,
        refused,
    })
}

/// URI qui reste distante : absolue, ou refusée si elle désigne un fichier.
fn remote_fate(v: &str, base: &Url, stored: &Url) -> Fate {
    if ma_dash::reads_as_file(v) {
        return Fate::Refused(Url::parse(v).unwrap_or_else(|_| refused_url(v)));
    }
    match classify(v, base, stored, true) {
        (Class::Rewrite(s), _) if stays_remote(&s) => Fate::Rewrite(s),
        (Class::Keep, url) if Url::parse(v).is_ok_and(|u| u == url) && stays_remote(v) => {
            Fate::Keep
        }
        // Absolue seulement en apparence (`http:x`, « .. », blancs qui cachent une seconde URL).
        (Class::Keep, url) if stays_remote(url.as_str()) => Fate::Rewrite(url.to_string()),
        (_, url) => Fate::Refused(url),
    }
}

type Step<'s> = &'s mut dyn FnMut(&Level, &Range<usize>) -> Level;

/// Sort de la valeur `v`, héritée sous chaque chaîne de `same` : un seul texte pour toutes.
fn shared_fate(
    rw: &Rewriter<'_, '_>,
    v: &str,
    same: &[UriSpan],
    chain: &mut Chain<Level>,
    root: &Level,
    step: Step<'_>,
    work: &mut Work<'_>,
) -> Result<Fate, CopyError> {
    let mut chosen: Option<Fate> = None;
    let mut agreed = true;
    for s in same {
        let Some(m) = Model::new(v, s.template.as_ref()) else {
            return Ok(Fate::Refused(refused_url(v)));
        };
        let at = chain.at(root, &s.base_chain, work, step)?;
        match (rw.leaf(&m, at, work)?.0, &chosen) {
            (Fate::Dead, _) if m.names_reserved(work)? => {
                return Ok(Fate::Refused(refused_url(v)));
            }
            (Fate::Dead, _) | (Fate::Keep, Some(Fate::Keep)) => {}
            (f @ Fate::Refused(_), _) => return Ok(f),
            (f, None) => chosen = Some(f),
            (Fate::Rewrite(a), Some(Fate::Rewrite(b))) if a == *b => {}
            (f, _) => {
                agreed = false;
                // Un texte réécrit a plus de chances de convenir partout que l'original.
                if matches!(f, Fate::Rewrite(_)) && matches!(chosen, Some(Fate::Keep)) {
                    chosen = Some(f);
                }
            }
        }
    }
    let Some(fate) = chosen else {
        return Ok(Fate::Dead);
    };
    if agreed {
        return Ok(fate);
    }
    // Désaccord : le texte retenu, puis l'adresse absolue, s'ils conviennent à chaque chaîne.
    let mut absolute = None;
    if let Some(s) = same.first() {
        let base = &chain.at(root, &s.base_chain, work, step)?.url;
        let base = match s.template {
            Some(_) => Url::parse(&literal(base.as_str())).ok(),
            None => Some(base.clone()),
        };
        absolute = base.and_then(|b| b.join(v).ok()).map(|u| u.to_string());
    }
    let retained = match fate {
        Fate::Rewrite(s) => Some(s),
        _ => Some(v.to_owned()),
    };
    for c in [retained, absolute].into_iter().flatten() {
        let mut fits = true;
        for s in same {
            let (Some(m), Some(x)) = (
                Model::new(v, s.template.as_ref()),
                Model::new(&c, s.template.as_ref()),
            ) else {
                fits = false;
                break;
            };
            let at = chain.at(root, &s.base_chain, work, step)?;
            if Url::parse(v).is_err() && matches!(at.place, Place::Refused) {
                continue;
            }
            let planned = rw.leaf(&m, at, work)?.1;
            if !Rewriter::designates(&x, &m, at, planned, work)? {
                fits = false;
                break;
            }
        }
        if fits {
            return Ok(if c == v { Fate::Keep } else { Fate::Rewrite(c) });
        }
    }
    Ok(Fate::Refused(refused_url(v)))
}

/// Un niveau de la copie écrite : son adresse, et sa profondeur au plus faible.
struct Spot {
    url: Url,
    floor: Floor,
}

/// Contrôle d'un MPD écrit : tout part de son emplacement `file://`.
struct Confiner<'a> {
    text: &'a str,
    allowed: &'a Allowed<'a>,
}

impl Confiner<'_> {
    /// Nom sous la destination du fichier que désigne `url` ; `None` : hors d'elle, ou chemin qui
    /// remonterait (`%2F` décodé).
    fn rel(&self, url: &Url) -> Option<String> {
        let path = url.to_file_path().ok()?;
        let rel = path.strip_prefix(self.allowed.root).ok()?;
        let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
        plain.then(|| rel.to_str().map(str::to_owned)).flatten()
    }

    /// Vrai si `rel` est sous le dossier d'un hôte du plan.
    fn under_a_host(&self, rel: &str) -> bool {
        let host = rel.split('/').next().unwrap_or_default();
        !host.is_empty() && {
            let dir = format!("{host}/");
            self.allowed.names.after(&dir, "").next().is_some()
        }
    }

    /// Niveau qu'ouvre la `BaseURL` `r` sous `up` ; `None` : elle ne peut pas rester (dossier hors de
    /// la destination, fichier hors du plan, texte que des lecteurs liraient différemment).
    fn base(&self, up: Option<&Spot>, r: &Range<usize>) -> Option<Spot> {
        let v = value(self.text, r, false)?;
        if v == REFUSED_URI || self.text[r.clone()].contains('<') {
            return None;
        }
        if Url::parse(&v).is_ok() {
            // Un lecteur peut ne pas la voir : rien ne descend pour ce qui suit.
            let url = Url::parse(&v).ok().filter(|_| canonical(&v))?;
            let floor = up.and_then(|u| u.floor);
            return Some(Spot { url, floor });
        }
        let up = up?;
        let floor = Some(under(up.floor, &v).filter(|_| !names_identifier(&v))?);
        let url = up.url.join(&v).ok()?;
        let ok = if url.scheme() != "file" {
            web(&url)
        } else if url.path().ends_with('/') {
            self.rel(&url).is_some_and(|r| self.under_a_host(&r))
        } else {
            url.to_file_path().is_ok_and(|p| self.allowed.file(&p))
        };
        ok.then_some(Spot { url, floor })
    }

    /// Vrai si l'URI copiée `m`, sous `base`, peut rester : distante, ou ressource du plan ; un
    /// modèle, pour chaque Representation sous le dossier d'un hôte du plan, l'une au moins étant du
    /// plan, aucune ne pouvant désigner un emplacement inutilisable.
    fn leaf(
        &self,
        m: &Model<'_>,
        at: Option<&Spot>,
        work: &mut Work<'_>,
    ) -> Result<bool, CopyError> {
        let base = at.map(|a| &a.url);
        let join = |v: &str| match base {
            Some(b) => b.join(v).ok(),
            None => Url::parse(v).ok(),
        };
        if m.template.is_none() && Url::parse(m.text).is_err() && names_identifier(m.text) {
            return Ok(false);
        }
        let (mut local, mut planned) = (false, false);
        for case in 0..m.cases() {
            work.spend(m.text.len() + base.map_or(0, |b| b.as_str().len()))?;
            let Some(v) = m.expand(case, NUMBER, TIME) else {
                return Ok(false);
            };
            let Some(url) = join(&v) else {
                return Ok(false);
            };
            // Un texte dont les lecteurs s'accordent, et qui reste sous la destination.
            let agreed = if Url::parse(&v).is_ok() {
                canonical(&v)
            } else {
                under(at.and_then(|a| a.floor), &v).is_some()
            };
            if !agreed {
                return Ok(false);
            }
            if url.scheme() != "file" {
                if !web(&url) {
                    return Ok(false);
                }
                continue;
            }
            if m.template.is_none() {
                return Ok(url.to_file_path().is_ok_and(|p| self.allowed.file(&p)));
            }
            local = true;
            if !self.rel(&url).is_some_and(|r| self.under_a_host(&r)) {
                return Ok(false);
            }
            let render = |n, t| self.rel(&join(&m.expand(case, n, t)?)?);
            let any = &|_: &str, _, _| true;
            let size = m.text.len() + url.as_str().len();
            if self.allowed.unusable.developed(work, size, &render, any)? {
                return Ok(false);
            }
            planned = planned || self.allowed.names.developed(work, size, &render, any)?;
        }
        Ok(!local || planned)
    }
}

/// Contrôle final du MPD copié en `base` (`file://`) : chaque URI, résolue à travers sa chaîne de
/// `BaseURL` et développée, reste distante ou désigne une ressource du plan ; les autres reçoivent
/// [`REFUSED_URI`] ([`super::confine`]).
pub(super) fn confine(
    text: &str,
    base: &Url,
    allowed: &Allowed<'_>,
    room: &mut u64,
    cancel: &AtomicBool,
    origin: &Url,
) -> Result<Rewritten, CopyError> {
    let spans = spans(text, cancel, origin)?;
    let mut work = Work::new(cancel, origin);
    let cf = Confiner { text, allowed };
    // Tout le chemin compte, destination comprise.
    let whole = base.to_file_path().unwrap_or_default();
    let rel = whole.strip_prefix(allowed.root).ok().and_then(Path::to_str);
    let floor = location(rel, Some(allowed.root), origin)?;
    let top = Some(Spot {
        url: base.clone(),
        floor,
    });
    let mut chain: Chain<Option<Spot>> = Chain(Vec::new());
    let step = &mut |up: &Option<Spot>, r: &Range<usize>| cf.base(up.as_ref(), r);
    let mut out = Output::new(text, room);
    let mut refused = Vec::new();
    for same in spans.chunk_by(|a, b| a.range == b.range) {
        let first = &same[0];
        let raw = &text[first.range.clone()];
        work.spend(raw.len())?;
        let v = value(text, &first.range, first.attribute);
        if v.as_deref() == Some(REFUSED_URI) {
            continue;
        }
        let hidden = v.as_deref().is_some_and(|v| Url::parse(v).is_ok())
            && leading_blank(text, &first.range);
        let ok = match (&v, first.role) {
            (None, _) => false,
            _ if hidden => false,
            (_, SpanRole::Base) => {
                let up = chain.at(&top, &first.base_chain, &mut work, step)?;
                cf.base(up.as_ref(), &first.range).is_some()
            }
            (_, SpanRole::Alternate) => {
                let up = chain.at(&top, &first.base_chain, &mut work, step)?;
                cf.base(up.as_ref(), &first.range)
                    .is_some_and(|u| u.url.scheme() != "file")
            }
            // Chaque mot : une valeur à blancs cachés peut en porter plusieurs.
            (Some(v), _) if first.remote => {
                (first.attribute || !raw.contains('<'))
                    && v.split_whitespace().chain([v.as_str()]).all(stays_remote)
            }
            (Some(v), _) => {
                // Sous une `BaseURL` refusée, une URI relative ne désigne rien : elle peut rester si
                // une autre Representation s'en sert.
                let absolute = Url::parse(v).is_ok();
                let (mut ok, mut alive) = (true, false);
                for s in same {
                    let at = chain.at(&top, &s.base_chain, &mut work, step)?;
                    if at.is_none() && !absolute {
                        let m = Model::new(v, s.template.as_ref());
                        ok = match m {
                            Some(m) => !m.names_reserved(&mut work)?,
                            None => false,
                        };
                        if ok {
                            continue;
                        }
                        break;
                    }
                    alive = true;
                    ok = match Model::new(v, s.template.as_ref()) {
                        Some(m) => cf.leaf(&m, at.as_ref(), &mut work)?,
                        None => false,
                    };
                    if !ok {
                        break;
                    }
                }
                ok && alive
            }
        };
        if !ok {
            let v = v.as_deref().unwrap_or(raw);
            refused.push(match base.join(v) {
                Ok(u) if first.base_chain.is_empty() => u,
                _ => refused_url(v),
            });
            let whole = first.range.start - blank_before(text, &first.range)..first.range.end;
            out.replace(&whole, &written(&text[whole.clone()], REFUSED_URI))?;
        }
    }
    Ok(Rewritten {
        text: out.finish()?,
        refused,
    })
}

#[cfg_attr(not(test), expect(dead_code))] // employé avec le nouveau plan de copie
mod localize;

#[cfg(test)]
mod tests;
