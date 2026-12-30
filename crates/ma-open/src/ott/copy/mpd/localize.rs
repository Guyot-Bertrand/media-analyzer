//! MPD d'une copie, sans aucun nom du serveur (M8g, `COPY.PLAY.01`) : [`localize`].
//!
//! - **Texte de départ** : le MPD resérialisé ([`ma_dash::plain_mpd`]), sans commentaire, CDATA ni
//!   élément homonyme : tous les lecteurs y voient les mêmes éléments, aux mêmes lignes.
//! - **Règle de sortie** : toute URI est un nom fabriqué, une adresse absolue ou [`REFUSED_URI`]. Une
//!   URI que rien ne réécrit est refusée ; la sortie est relue, et rien d'autre n'y est admis.
//! - **`BaseURL`** : `./` pour le MPD, les Period et les `AdaptationSet` ; dans chaque Representation,
//!   son dossier (`v1/`), son fichier (`v1/media.mp4`), son adresse d'origine si elle n'est pas
//!   choisie, ou le refus. Une ressource rangée dans un autre dossier : `./`, et des noms complets.
//!   Aucune URI ne contient « .. » : VLC colle ses morceaux au lieu de les résoudre, et sortirait de
//!   la copie. Les secondes `BaseURL` d'un niveau copié : `./`.
//! - **Déclaration héritée** : un seul texte, celui de la première Representation copiée qui la lit ;
//!   les autres, s'il ne leur convient pas, reçoivent leurs attributs ou leurs éléments, sur la même
//!   ligne ; une copiée reçoit toujours les siens d'un modèle hérité. Le reste (durées, numéros, timeline) reste hérité.
//! - **Fidélité** : le MPD écrit est relu par le modèle ; une Representation dont les segments n'y
//!   sont pas ceux prévus est refusée, et dite ([`Uncopiable`]), jamais écrite fausse.

use super::super::names::{LocalName, Media, Names};
use super::{
    BudgetCause, CopyError, MAX_URI_BYTES, NUMBER, Output, REFUSED_URI, TIME, Work, cancelled,
    canonical, join, literal, net_error, over, refused_url, stays_remote, web, written,
};
use ma_dash::{
    AddressingKind, DashError, Finding, InfoPlace, Mpd, MpdUri, RepPlace, RepRef, SegmentInfoDecl,
    SegmentIter, SegmentUrl, Segmenter, Template, UrlRange,
};
use ma_io::NetErrorKind;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::hash::{BuildHasher, RandomState};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use url::Url;

/// Nom d'une ressource que la copie ne contient jamais (`@index`, `@bitstreamSwitching`) : aucun
/// fichier ne le porte.
const ABSENT: &str = "absent.bin";
/// Réécritures au plus : chacune refuse les Representations que la précédente a mal écrites.
const MAX_ROUNDS: usize = 4;
/// Travail d'une entrée de liste, en octets : une adresse calculée, résolue puis cherchée.
const ENTRY_WORK: usize = 2 << 10;
/// Octets de textes et d'adresses gardés au plus pendant une réécriture.
const MAX_KEPT_BYTES: u64 = 128 << 20;
/// Octets comptés en plus par texte gardé : sa place dans les listes et leurs empreintes.
const KEPT_ENTRY: usize = 128;
/// Emplacement fictif où la sortie est relue.
const PROBE: &str = "http://copie.invalid/manifest.mpd";

/// Sort d'une Representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum RepFate {
    /// Copiée dans ce dossier ; `media` donne l'extension des segments d'un modèle.
    Local {
        folder: String,
        media: Media,
    },
    /// Laissée en ligne (non choisie).
    Remote,
    Refused,
}

/// Pourquoi une Representation choisie ne se copie pas.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) enum Uncopiable {
    /// Adressage incalculable : le constat du modèle.
    Addressing(Box<Finding>),
    /// Son init est annoncé, mais son adresse ne se calcule pas.
    Init,
    /// L'adresse du segment de ce rang ne se calcule pas.
    Segment(u64),
    /// Son init est rangé dans un autre dossier que son fichier (`SegmentBase`) : aucune adresse
    /// relative sans « .. » ne le désigne.
    InitElsewhere,
    /// Le MPD réécrit ne désignerait pas ses fichiers.
    Unfaithful,
}

/// MPD réécrit par [`localize`]. Sans `Debug` : les adresses peuvent porter des identifiants.
pub(in super::super) struct Localized {
    pub text: String,
    /// Adresses laissées en ligne hors des Representations (`Location`, licences, horloge, `xlink`,
    /// secondes `BaseURL`), chacune une fois, dans l'ordre du texte.
    pub kept: Vec<Url>,
    /// Adresses remplacées par [`REFUSED_URI`].
    pub refused: Vec<Url>,
    /// Representations [`RepFate::Local`] refusées ici.
    pub uncopiable: Vec<(RepRef, Uncopiable)>,
}

/// Réécrit le MPD `text`, de modèle `model` lu en `base` (URL finale), rangé à la racine de la copie.
/// Une Representation absente de `fates` n'est pas choisie. `names` : noms déjà donnés aux ressources
/// des Representations copiées ([`Names::get`]) ; les segments d'un modèle portent ceux de
/// [`super::super::names::Role::Numbered`] et `Timed` dans leur dossier.
///
/// `room` : octets que le MPD réécrit peut prendre, décomptés s'il est rendu ; au-delà,
/// `ManifestBudget`. Relectures et reprises ne le prennent pas : elles ont [`MAX_KEPT_BYTES`].
pub(in super::super) fn localize(
    text: &str,
    model: &Mpd,
    base: &Url,
    fates: &HashMap<RepRef, RepFate>,
    names: &Names,
    room: &mut u64,
    cancel: &AtomicBool,
) -> Result<Localized, CopyError> {
    let stop = &mut || cancel.load(Ordering::Relaxed);
    let text = scanned(ma_dash::plain_mpd(text, stop), base)?;
    let places = scanned(ma_dash::mpd_reps(&text, stop), base)?;
    let uris = scanned(ma_dash::mpd_uris_cancellable(&text, stop), base)?;
    if !same_document(model, &places) {
        return Err(net_error(NetErrorKind::Protocol, base, "MPD lu autrement").into());
    }
    let mut work = Work::new(cancel, base);
    // Un seul pour toutes les reprises : une longue liste n'est jugée qu'une fois.
    let mut sg = Segmenter::cancellable(model, base, cancel);
    let mut bad: Vec<(RepRef, Uncopiable)> = Vec::new();
    for _ in 0..MAX_ROUNDS {
        let mut l = Localizer {
            text: &text,
            model,
            base,
            fates,
            names,
            bad: std::mem::take(&mut bad),
            work: &mut work,
            texts: HashMap::new(),
            rep_bases: HashMap::new(),
            edits: Vec::new(),
            left: MAX_KEPT_BYTES,
            written: Seen::default(),
            kept: Vec::new(),
            refused: Vec::new(),
        };
        l.representations(&places, &mut sg)?;
        l.uris(&places, &uris)?;
        let out = l.finish(*room)?;
        let wrong = unfaithful(&out, base, &mut sg, fates, names, &mut work)?;
        if wrong.is_empty() {
            *room = room.saturating_sub(out.text.len() as u64);
            return Ok(out);
        }
        bad = out.uncopiable;
        bad.extend(wrong.into_iter().map(|r| (r, Uncopiable::Unfaithful)));
    }
    Err(over(BudgetCause::Rewrite, false))
}

/// Clé d'un dossier (G2) : adresses des segments et de l'init de `rep`, identifiant et débit
/// remplacés, `$Number$` et `$Time$` laissés. Deux Representations de même clé ont les mêmes
/// adresses aux mêmes noms ; un modèle à numéro **et** instant, dont le nom ne garde que le numéro,
/// a une clé par Period. Un fichier entier à init séparé a pour clé cet init : l'init et tous ses
/// fichiers partagent un dossier, seule place où ils se désignent sans « .. ». `None` : modèle absent ou invalide. Coût indépendant de la longueur d'une
/// liste ou d'une timeline.
pub(in super::super) fn pattern(model: &Mpd, base: &Url, rep: RepRef) -> Option<String> {
    let decl = Decl::of(model, rep)?;
    let at = ma_dash::resolve_base(model, rep, base);
    let resolved = |t: &Template| {
        decl.absolute(t, &at).or_else(|| {
            let one = t.of_representation(&decl.id, decl.bandwidth)?;
            Some(format!("{at} {one}"))
        })
    };
    let url = |v: Option<&str>| match v {
        Some(v) => join(&at, v.trim()).map_or_else(|| format!("{at} {v}"), String::from),
        None => at.to_string(),
    };
    let init = match (decl.init(), decl.init_template()) {
        (_, Some(raw)) => resolved(&Template::parse(raw).ok()?)?,
        (Some((_, Some(u))), _) => url(u.url.as_deref()),
        _ => String::new(),
    };
    let mut key = match decl.sort() {
        Sort::Base if matches!(decl.init(), Some((_, Some(u))) if u.url.is_some()) => String::new(),
        Sort::Base => at.to_string(),
        Sort::List => url(decl.urls().and_then(|(_, u)| u[0].media.as_deref())),
        Sort::Template => {
            let t = Template::parse(decl.media()?.1).ok()?;
            let mut key = resolved(&t)?;
            if t.uses_number() && t.uses_time() {
                let _ = write!(key, " {}", rep.period);
            }
            key
        }
    };
    let _ = write!(key, "\n{init}");
    Some(key)
}

/// Résultat d'une lecture de `ma-dash`, `None` si elle est annulée.
fn scanned<T>(r: Option<Result<T, DashError>>, on: &Url) -> Result<T, CopyError> {
    match r {
        None => Err(cancelled(on)),
        Some(Ok(v)) => Ok(v),
        Some(Err(DashError::TooLarge { .. })) => Err(over(BudgetCause::Rewrite, false)),
        Some(Err(e)) => Err(net_error(NetErrorKind::Protocol, on, &e.to_string()).into()),
    }
}

/// Erreur si la copie est annulée : ce que [`Segmenter`] vient de rendre peut être incomplet.
fn live(work: &Work<'_>) -> Result<(), CopyError> {
    if work.cancel.load(Ordering::Relaxed) {
        return Err(cancelled(work.on));
    }
    Ok(())
}

/// Vrai si `places` décrit les Representations de `model`, et leurs déclarations.
fn same_document(model: &Mpd, places: &[RepPlace]) -> bool {
    let reps = model.periods.iter().flat_map(|p| &p.adaptation_sets);
    places.len() == reps.map(|a| a.representations.len()).sum::<usize>()
        && places.iter().all(|p| {
            Decl::of(model, p.rep).is_some_and(|d| {
                (0..3).all(|i| {
                    let info = d.infos[i];
                    let urls = info.list.as_ref().map(|l| l.urls.len());
                    p.template[i].is_some() == info.template.is_some()
                        && p.base_info[i].is_some() == info.base.is_some()
                        && p.list[i].as_ref().map(|l| l.urls.len()) == urls
                })
            })
        })
}

/// Une Representation et l'information de segment qu'elle lit, de la Period à elle.
struct Decl<'m> {
    infos: [&'m SegmentInfoDecl; 3],
    /// `@id`, ou son rang.
    id: String,
    bandwidth: u64,
}

/// Sorte de déclaration, dans l'ordre des lecteurs qui en admettent plusieurs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Template,
    List,
    Base,
}

impl Sort {
    fn element(self) -> &'static str {
        match self {
            Sort::Template => "SegmentTemplate",
            Sort::List => "SegmentList",
            Sort::Base => "SegmentBase",
        }
    }

    fn places(self, p: &RepPlace) -> &[Option<Arc<InfoPlace>>; 3] {
        match self {
            Sort::Template => &p.template,
            Sort::List => &p.list,
            Sort::Base => &p.base_info,
        }
    }
}

impl<'m> Decl<'m> {
    fn of(model: &'m Mpd, rep: RepRef) -> Option<Decl<'m>> {
        let p = model.periods.get(rep.period as usize)?;
        let s = p.adaptation_sets.get(rep.set as usize)?;
        let r = s.representations.get(rep.rep as usize)?;
        Some(Decl {
            infos: [&p.segment_info, &s.segment_info, &r.segment_info],
            id: r.id.clone().unwrap_or_else(|| rep.rep.to_string()),
            bandwidth: r.bandwidth.unwrap_or(0),
        })
    }

    /// Sorte effective : celle du niveau le plus bas qui en déclare une.
    fn sort(&self) -> Sort {
        let lowest = self.infos.iter().rev().find_map(|d| {
            let sorts = [
                (d.template.is_some(), Sort::Template),
                (d.list.is_some(), Sort::List),
                (d.base.is_some(), Sort::Base),
            ];
            sorts.into_iter().find(|(is, _)| *is).map(|(_, s)| s)
        });
        lowest.unwrap_or(Sort::Base)
    }

    /// Niveau du plus bas `SegmentTemplate@media`, et son texte.
    fn media(&self) -> Option<(usize, &'m str)> {
        let at = |i: usize| self.infos[i].template.as_ref()?.media.as_deref();
        (0..3).rev().find_map(|i| Some((i, at(i)?)))
    }

    /// Niveau de l'init effectif ; `None` à la place de l'élément : `@initialization` d'un modèle.
    fn init(&self) -> Option<(usize, Option<&'m UrlRange>)> {
        let sort = self.sort();
        (0..3).rev().find_map(|i| {
            let d = self.infos[i];
            let element = match sort {
                Sort::Template => {
                    let t = d.template.as_ref()?;
                    if t.initialization.is_some() {
                        return Some((i, None));
                    }
                    t.init_element.as_ref()
                }
                Sort::List => d.list.as_ref()?.initialization.as_ref(),
                Sort::Base => d.base.as_ref()?.initialization.as_ref(),
            };
            element.map(|e| (i, Some(e)))
        })
    }

    /// Texte de l'init, s'il se lit comme un modèle.
    fn init_template(&self) -> Option<&'m str> {
        if self.sort() != Sort::Template {
            return None;
        }
        match self.init()? {
            (i, None) => self.infos[i].template.as_ref()?.initialization.as_deref(),
            (_, Some(u)) if u.range.is_some() || u.bad_range => None,
            (_, Some(u)) => u.url.as_deref(),
        }
    }

    /// Niveau de la liste effective, et ses entrées.
    fn urls(&self) -> Option<(usize, &'m [SegmentUrl])> {
        let at = |i: usize| self.infos[i].list.as_ref().map(|l| &l.urls[..]);
        (0..3)
            .rev()
            .find_map(|i| Some((i, at(i).filter(|u| !u.is_empty())?)))
    }

    /// Modèle absolu de cette Representation seule, sous `base` ; `None` s'il ne désigne pas les
    /// mêmes adresses, ou ne se lit pas partout comme une adresse `http(s)`.
    fn absolute(&self, t: &Template, base: &Url) -> Option<String> {
        let one = t.of_representation(&self.id, self.bandwidth)?;
        let whole = join(&Url::parse(&literal(base.as_str())).ok()?, &one)?.to_string();
        let got = Template::parse(&whole).ok()?.expand("", NUMBER, 0, TIME)?;
        let want = join(base, &t.expand(&self.id, NUMBER, self.bandwidth, TIME)?)?;
        (canonical(&got) && canonical(&whole) && got == want.as_str()).then_some(whole)
    }
}

/// Texte d'une place : `None`, l'attribut reste absent et la `BaseURL` de la Representation sert.
type Written = Option<String>;

/// Ce qu'une Representation doit lire.
struct Want {
    /// Rien n'est écrit pour elle dans une déclaration partagée.
    refused: bool,
    base: String,
    media: Option<String>,
    /// `None` : pas d'init.
    init: Option<Written>,
    /// Entrées de sa liste.
    urls: Vec<Written>,
    side: Side,
}

/// Texte des ressources que la copie ne prend jamais (`@index`…).
#[derive(Clone)]
enum Side {
    /// Nom fabriqué sans fichier, sauf si l'adresse est celle d'un fichier copié ; `None` :
    /// déclaration partagée, rien n'est cherché.
    Absent(Option<(Arc<Url>, Form)>),
    /// Adresse absolue sous cette base, pour cette Representation.
    Remote(Arc<Url>, RepRef),
    Refused,
}

/// Ce que désignent les textes relatifs d'une Representation.
#[derive(Clone)]
enum Form {
    /// Sa `BaseURL` est ce dossier, ou un fichier de ce dossier.
    Dir(String),
    /// Sa `BaseURL` est `./`.
    Root,
}

impl Form {
    /// `None` : le nom est dans un autre dossier.
    fn text(&self, name: &str) -> Option<String> {
        match self {
            Form::Root => Some(name.to_owned()),
            Form::Dir(d) => {
                let (here, file) = name.split_once('/')?;
                (here == d).then(|| file.to_owned())
            }
        }
    }
}

/// Dossier d'un nom ; vide à la racine.
fn dir(name: &str) -> &str {
    name.split_once('/').map_or("", |(d, _)| d)
}

/// Textes choisis pour une déclaration ; ce qui n'en a pas est refusé.
#[derive(Default)]
struct Texts {
    media: Option<String>,
    init: Option<Written>,
    urls: Option<Vec<Written>>,
    side: Option<Side>,
}

/// Textes écrits, par leur empreinte.
#[derive(Default)]
struct Seen {
    state: RandomState,
    hashes: HashSet<u64>,
}

impl Seen {
    fn add(&mut self, v: &str) {
        self.hashes.insert(self.state.hash_one(v));
    }

    fn has(&self, v: &str) -> bool {
        self.hashes.contains(&self.state.hash_one(v))
    }
}

struct Localizer<'t, 'w, 'c> {
    text: &'t str,
    model: &'t Mpd,
    base: &'t Url,
    fates: &'t HashMap<RepRef, RepFate>,
    names: &'t Names,
    bad: Vec<(RepRef, Uncopiable)>,
    work: &'w mut Work<'c>,
    /// Par place de la déclaration.
    texts: HashMap<usize, Texts>,
    /// `BaseURL` déjà là d'une Representation, par sa place.
    rep_bases: HashMap<usize, String>,
    edits: Vec<(Range<usize>, String)>,
    /// Octets que les textes et adresses gardés peuvent encore prendre.
    left: u64,
    written: Seen,
    kept: Vec<Url>,
    refused: Vec<Url>,
}

/// Éléments et attributs à ajouter à la déclaration propre d'une Representation.
#[derive(Default)]
struct Extra {
    attrs: String,
    /// Avant ses enfants.
    head: String,
    /// Après ses enfants.
    tail: String,
}

/// Une ressource d'une Representation copiée : désignée par sa `BaseURL` seule, ou par un texte ; son
/// nom complet, `None` si elle est refusée.
struct Target<'n> {
    implicit: bool,
    name: Option<&'n str>,
}

/// Donne `v` à la place `slot` si elle n'a pas de texte ; vrai si elle a celui-là.
fn offer<T: PartialEq + Clone>(slot: &mut Option<T>, v: &T) -> bool {
    slot.get_or_insert_with(|| v.clone()) == v
}

/// Rangs essayés d'une Representation de `n` segments.
fn sampled(n: u64) -> impl Iterator<Item = u64> {
    [0, 1, n / 2, n.saturating_sub(1)]
        .into_iter()
        .filter(move |k| *k < n)
}

/// Fin du nom de l'élément dont le `<` est en `tag`.
fn after_name(text: &str, tag: usize) -> usize {
    let rest = &text[tag..];
    let n = rest.find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'));
    tag + n.unwrap_or(rest.len())
}

/// ` name="v"`, échappé.
fn attribute(name: &str, v: &str) -> String {
    format!(" {name}=\"{}\"", written("", v))
}

fn refused_want(decl: &Decl<'_>) -> Want {
    let refused = || REFUSED_URI.to_owned();
    Want {
        refused: true,
        base: refused(),
        media: Some(refused()),
        init: decl.init().map(|_| Some(refused())),
        urls: Vec::new(),
        side: Side::Refused,
    }
}

impl<'t> Localizer<'t, '_, '_> {
    /// Textes et insertions de chaque Representation. Les copiées d'abord : une déclaration partagée
    /// prend le texte de la première qui la lit.
    fn representations(
        &mut self,
        places: &[RepPlace],
        sg: &mut Segmenter<'t>,
    ) -> Result<(), CopyError> {
        let known: HashSet<RepRef> = self.bad.iter().map(|(r, _)| *r).collect();
        let mut left = Vec::new();
        for p in places {
            self.work.spend(0)?;
            match self.fates.get(&p.rep).unwrap_or(&RepFate::Remote) {
                RepFate::Local { folder, media } if !known.contains(&p.rep) => {
                    let decl = self.decl(p.rep)?;
                    let told = self.refused.len();
                    let segs = sg.segments(p.rep);
                    live(self.work)?;
                    let want = match segs {
                        Ok(segs) => self.local(&decl, &segs, folder, *media)?,
                        Err(why) => Err(Uncopiable::Addressing(Box::new(why))),
                    };
                    match want {
                        Ok(want) => self.place(p, &decl, want)?,
                        Err(why) => {
                            // Dite une fois, avec sa raison.
                            self.refused.truncate(told);
                            self.bad.push((p.rep, why));
                            left.push((true, p));
                        }
                    }
                }
                RepFate::Remote => left.push((false, p)),
                RepFate::Local { .. } | RepFate::Refused => left.push((true, p)),
            }
        }
        // Les refusées en dernier : elles n'imposent aucun texte.
        left.sort_by_key(|(refused, _)| *refused);
        for (refused, p) in left {
            self.work.spend(0)?;
            let decl = self.decl(p.rep)?;
            let segs = (!refused).then(|| sg.segments(p.rep).ok()).flatten();
            live(self.work)?;
            let want = match segs {
                Some(segs) => self.remote(p.rep, &decl, &segs)?,
                None => refused_want(&decl),
            };
            self.place(p, &decl, want)?;
        }
        Ok(())
    }

    fn decl(&self, rep: RepRef) -> Result<Decl<'t>, CopyError> {
        Decl::of(self.model, rep)
            .ok_or_else(|| net_error(NetErrorKind::Protocol, self.base, "MPD lu autrement").into())
    }

    /// Compte un texte ou une adresse de `n` octets, gardé jusqu'à la fin de la réécriture.
    fn keep(&mut self, n: usize) -> Result<(), CopyError> {
        self.left = self
            .left
            .checked_sub((n + KEPT_ENTRY) as u64)
            .ok_or_else(|| over(BudgetCause::Rewrite, false))?;
        Ok(())
    }

    /// Dit `url` refusée ; trop longue, son début seul.
    fn refuse(&mut self, url: Url) -> Result<(), CopyError> {
        let url = if url.as_str().len() > MAX_URI_BYTES {
            refused_url(url.as_str())
        } else {
            url
        };
        self.keep(url.as_str().len())?;
        self.refused.push(url);
        Ok(())
    }

    /// Nom complet de l'adresse `url`.
    fn named(&self, url: &Url) -> Option<&'t str> {
        let name = self.names.get(url).filter(|_| web(url));
        name.map(LocalName::as_str)
    }

    /// Nom complet de l'adresse `url` ; à défaut, elle est refusée et dite.
    fn target(&mut self, implicit: bool, url: Url) -> Result<Target<'t>, CopyError> {
        self.work.spend(ENTRY_WORK + url.as_str().len())?;
        let name = self.named(&url);
        if name.is_none() {
            self.refuse(url)?;
        }
        Ok(Target { implicit, name })
    }

    /// Entrées de la liste d'une Representation copiée.
    fn entries(
        &mut self,
        decl: &Decl<'t>,
        segs: &SegmentIter,
    ) -> Result<Result<Vec<Target<'t>>, Uncopiable>, CopyError> {
        let mut out = Vec::new();
        for (k, u) in (0u64..).zip(decl.urls().map_or(&[][..], |(_, u)| u)) {
            let implicit = u.media.is_none();
            if k >= segs.len() {
                // Hors de la timeline : aucun lecteur n'y va.
                out.push(Target {
                    implicit,
                    name: None,
                });
                continue;
            }
            match segs.get(k) {
                Some(s) if !s.invalid => out.push(self.target(implicit, s.uri)?),
                _ => return Ok(Err(Uncopiable::Segment(k))),
            }
        }
        Ok(Ok(out))
    }

    /// Ce que désigne `SegmentTemplate@media` d'une Representation copiée dans `folder`.
    fn template(
        &mut self,
        decl: &Decl<'t>,
        segs: &SegmentIter,
        folder: &str,
        media: Media,
    ) -> Result<Result<Option<Cow<'t, str>>, Uncopiable>, CopyError> {
        if let Some(k) = sampled(segs.len()).find(|k| segs.get(*k).is_none()) {
            return Ok(Err(Uncopiable::Segment(k)));
        }
        let variable = if segs.uses_number() {
            Some("$Number%05d$")
        } else {
            segs.uses_time().then_some("$Time$")
        };
        if let Some(v) = variable {
            let v = format!("{folder}/seg-{v}.{}", media.ext());
            return Ok(Ok(Some(v.into())));
        }
        let one = decl.media().and_then(|(_, raw)| {
            let one = Template::parse(raw)
                .ok()?
                .expand(&decl.id, 0, decl.bandwidth, 0)?;
            segs.base_url().join(one.trim()).ok()
        });
        let Some(one) = one else {
            return Ok(Err(Uncopiable::Segment(0)));
        };
        Ok(Ok(self.target(false, one)?.name.map(Cow::Borrowed)))
    }

    /// Textes d'une Representation copiée dans `folder`, ou ce qui empêche de la copier.
    fn local(
        &mut self,
        decl: &Decl<'t>,
        segs: &SegmentIter,
        folder: &str,
        media: Media,
    ) -> Result<Result<Want, Uncopiable>, CopyError> {
        let sort = decl.sort();
        let mut init = None;
        if let Some((_, element)) = decl.init() {
            let url = segs.init().map(|(u, _)| u);
            let Some(url) = url.filter(|u| u.scheme() != ma_dash::INVALID_SCHEME) else {
                return Ok(Err(Uncopiable::Init));
            };
            init = Some(self.target(element.is_some_and(|u| u.url.is_none()), url)?);
        }
        let mut urls = Vec::new();
        let mut template = None;
        match sort {
            Sort::Base => {}
            Sort::List => match self.entries(decl, segs)? {
                Ok(all) => urls = all,
                Err(why) => return Ok(Err(why)),
            },
            Sort::Template => match self.template(decl, segs, folder, media)? {
                Ok(text) => template = Some(text),
                Err(why) => return Ok(Err(why)),
            },
        }
        let implicit = init.iter().chain(&urls).any(|t| t.implicit);
        let explicit = init.iter().chain(&urls).any(|t| !t.implicit) || template.is_some();
        // Une liste ou un init hérité se lit aussi sans la `BaseURL` de la Representation (VLC) : ses
        // noms sont alors complets. Un modèle est, lui, redit dans la Representation.
        let inherited = sort == Sort::List
            && [decl.urls().map(|(i, _)| i), decl.init().map(|(i, _)| i)]
                .into_iter()
                .flatten()
                .any(|i| i < 2);
        let named = init.iter().chain(&urls).filter_map(|t| t.name);
        let named = named.chain(template.iter().flatten().map(|t| &**t));
        let (base, form) = if sort == Sort::Base || (implicit && !explicit) {
            let file = segs.base_url();
            if let Some(f) = self.named(file) {
                // Un nom relatif au fichier : il n'atteint que son dossier.
                let away = |t: &Target<'_>| !t.implicit && t.name.is_some_and(|n| dir(n) != dir(f));
                if init.iter().any(away) {
                    return Ok(Err(Uncopiable::InitElsewhere));
                }
                (f.to_owned(), Form::Dir(dir(f).to_owned()))
            } else {
                self.refuse(file.clone())?;
                (REFUSED_URI.to_owned(), Form::Root)
            }
        } else if !implicit && !inherited && named.into_iter().all(|n| dir(n) == folder) {
            (format!("{folder}/"), Form::Dir(folder.to_owned()))
        } else {
            ("./".to_owned(), Form::Root)
        };
        let by_base = base != "./";
        let refused = || REFUSED_URI.to_owned();
        let text = |t: &Target<'_>| -> Written {
            if t.implicit && by_base {
                return None;
            }
            Some(t.name.and_then(|n| form.text(n)).unwrap_or_else(refused))
        };
        let init = init.as_ref().map(text);
        let media = template.map(|t| t.and_then(|n| form.text(&n)).unwrap_or_else(refused));
        let mut texts = Vec::with_capacity(urls.len());
        for t in &urls {
            let v = text(t);
            self.keep(v.as_ref().map_or(0, String::len))?;
            self.work.spend(0)?;
            texts.push(v);
        }
        self.keep(segs.base_url().as_str().len())?;
        Ok(Ok(Want {
            refused: false,
            base,
            media,
            init,
            urls: texts,
            side: Side::Absent(Some((Arc::new(segs.base_url().clone()), form))),
        }))
    }

    /// Adresse absolue de `url` ; à défaut (`None` : `raw` ne se résout pas), refusée et dite.
    fn absolute(&mut self, url: Option<Url>, raw: &str) -> Result<String, CopyError> {
        let ok = |u: &Url| u.as_str().len() <= MAX_URI_BYTES && canonical(u.as_str());
        match url {
            Some(u) if ok(&u) => {
                self.keep(u.as_str().len())?;
                Ok(u.into())
            }
            other => {
                self.refuse(other.unwrap_or_else(|| refused_url(raw)))?;
                Ok(REFUSED_URI.to_owned())
            }
        }
    }

    /// Modèle absolu de `raw` ; à défaut, refusé et dit.
    fn absolute_template(
        &mut self,
        decl: &Decl<'t>,
        raw: &str,
        base: &Url,
    ) -> Result<String, CopyError> {
        self.work.spend(ENTRY_WORK + base.as_str().len())?;
        let v = Template::parse(raw)
            .ok()
            .and_then(|t| decl.absolute(&t, base));
        if let Some(v) = v {
            self.keep(v.len())?;
            return Ok(v);
        }
        self.refuse(refused_url(raw))?;
        Ok(REFUSED_URI.to_owned())
    }

    /// Textes d'une Representation laissée en ligne : ses adresses d'origine.
    fn remote(
        &mut self,
        rep: RepRef,
        decl: &Decl<'t>,
        segs: &SegmentIter,
    ) -> Result<Want, CopyError> {
        let at = segs.base_url();
        let sort = decl.sort();
        let media = match decl.media() {
            Some((_, raw)) if sort == Sort::Template => {
                Some(self.absolute_template(decl, raw, at)?)
            }
            _ => None,
        };
        let init = match (decl.init(), decl.init_template()) {
            (None, _) => None,
            (_, Some(raw)) => Some(Some(self.absolute_template(decl, raw, at)?)),
            // Sans adresse, c'est le fichier de la `BaseURL` : dite, elle cache celle d'un init hérité.
            (Some((_, u)), _) => {
                let raw = u.and_then(|u| u.url.as_deref()).unwrap_or("init");
                Some(Some(self.absolute(segs.init().map(|(u, _)| u), raw)?))
            }
        };
        let mut urls = Vec::new();
        if sort == Sort::List {
            for (k, u) in (0u64..).zip(decl.urls().map_or(&[][..], |(_, u)| u)) {
                self.work.spend(ENTRY_WORK + at.as_str().len())?;
                urls.push(match &u.media {
                    None => {
                        self.keep(0)?;
                        None
                    }
                    // Hors de la timeline : rien n'est attendu.
                    Some(_) if k >= segs.len() => {
                        self.keep(REFUSED_URI.len())?;
                        Some(REFUSED_URI.to_owned())
                    }
                    Some(raw) => {
                        let s = segs.get(k).filter(|s| !s.invalid);
                        Some(self.absolute(s.map(|s| s.uri), raw)?)
                    }
                });
            }
        }
        self.keep(at.as_str().len())?;
        Ok(Want {
            refused: false,
            base: self.absolute(Some(at.clone()), "")?,
            media,
            init,
            urls,
            side: Side::Remote(Arc::new(at.clone()), rep),
        })
    }

    fn edit(&mut self, range: Range<usize>, by: String) -> Result<(), CopyError> {
        self.work.spend(by.len())?;
        self.keep(by.len())?;
        self.edits.push((range, by));
        Ok(())
    }

    /// Écrit `want` à la place de la Representation `p` : dans les déclarations qu'elle lit, sinon chez
    /// elle.
    fn place(&mut self, p: &RepPlace, decl: &Decl<'t>, want: Want) -> Result<(), CopyError> {
        let sort = decl.sort();
        let levels = sort.places(p);
        for (i, info) in levels.iter().enumerate() {
            let Some(info) = info else { continue };
            let side = &mut self.texts.entry(info.open.start).or_default().side;
            match &want.side {
                s if i == 2 => *side = Some(s.clone()),
                Side::Absent(_) => {
                    side.get_or_insert(Side::Absent(None));
                }
                _ => *side = Some(Side::Refused),
            }
        }
        // Copiée : son modèle est lu chez elle, jamais au niveau hérité sans sa `BaseURL` (VLC).
        let own = sort == Sort::Template && matches!(want.side, Side::Absent(_));
        let mut extra = Extra::default();
        let source = |i: usize| levels[i].as_ref();
        let prefix = source(2).map_or(&*p.prefix, |own| {
            &own.name[..own.name.len() - sort.element().len()]
        });
        if sort == Sort::Template
            && let Some((i, _)) = decl.media()
            && let (Some(info), Some(v)) = (source(i), &want.media)
        {
            let slot = &mut self.texts.entry(info.open.start).or_default().media;
            if !offer(slot, v) || (own && i < 2) {
                extra.attrs += &attribute("media", v);
                self.written.add(v);
            }
        }
        if let Some((i, element)) = decl.init()
            && let (Some(info), Some(v)) = (source(i), &want.init)
        {
            self.init(info, element, v, prefix, (sort, own && i < 2), &mut extra)?;
        }
        if sort == Sort::List
            && let Some((i, urls)) = decl.urls()
            && let Some(info) = source(i)
        {
            self.urls(info, urls, (want.refused, want.urls), prefix, &mut extra)?;
        }
        self.representation(p, sort, source(2), extra, &want.base)
    }

    /// Init `v` de la déclaration `info` de cette sorte, ou de la Representation seule ; vrai avec la
    /// sorte : redit chez elle dans tous les cas.
    fn init(
        &mut self,
        info: &InfoPlace,
        element: Option<&UrlRange>,
        v: &Written,
        prefix: &str,
        (sort, own): (Sort, bool),
        extra: &mut Extra,
    ) -> Result<(), CopyError> {
        let slot = &mut self.texts.entry(info.open.start).or_default().init;
        let new = slot.is_none();
        if offer(slot, v) {
            if new
                && let (Some(v), Some(tag)) = (v, info.init)
                && element.is_some_and(|u| u.url.is_none())
            {
                self.written.add(v);
                let at = after_name(self.text, tag);
                self.edit(at..at, attribute("sourceURL", v))?;
            }
            if !own {
                return Ok(());
            }
        }
        if let Some(v) = v {
            self.written.add(v);
        }
        let range = element.and_then(|u| u.range);
        match v {
            Some(v) if sort == Sort::Template && range.is_none() => {
                extra.attrs += &attribute("initialization", v);
            }
            _ => {
                let _ = write!(extra.head, "<{prefix}Initialization");
                if let Some(v) = v {
                    extra.head += &attribute("sourceURL", v);
                }
                if let Some(r) = range {
                    let _ = write!(extra.head, " range=\"{}-{}\"", r.start, r.end_incl);
                }
                extra.head += "/>";
            }
        }
        Ok(())
    }

    /// Entrées `want` de la liste `info`, ou de la Representation seule : la liste entière y est
    /// redite, ou une seule entrée refusée.
    fn urls(
        &mut self,
        info: &InfoPlace,
        urls: &[SegmentUrl],
        (refused, want): (bool, Vec<Written>),
        prefix: &str,
        extra: &mut Extra,
    ) -> Result<(), CopyError> {
        let slot = &mut self.texts.entry(info.open.start).or_default().urls;
        if refused {
            if slot.is_some() {
                let _ = write!(extra.tail, "<{prefix}SegmentURL");
                extra.tail += &attribute("media", REFUSED_URI);
                extra.tail += "/>";
            }
            return Ok(());
        }
        let Some(shared) = slot else {
            for ((u, v), &tag) in urls.iter().zip(&want).zip(&info.urls) {
                if let (None, Some(v)) = (&u.media, v) {
                    self.written.add(v);
                    let at = after_name(self.text, tag);
                    self.edit(at..at, attribute("media", v))?;
                }
            }
            self.texts.entry(info.open.start).or_default().urls = Some(want);
            return Ok(());
        };
        if *shared == want {
            return Ok(());
        }
        let before = extra.tail.len();
        for (u, v) in urls.iter().zip(&want) {
            let _ = write!(extra.tail, "<{prefix}SegmentURL");
            if let Some(v) = v {
                self.written.add(v);
                extra.tail += &attribute("media", v);
            }
            if let Some(r) = u.media_range {
                let _ = write!(extra.tail, " mediaRange=\"{}-{}\"", r.start, r.end_incl);
            }
            extra.tail += "/>";
            self.work.spend(0)?;
        }
        self.keep(extra.tail.len() - before)
    }

    /// `BaseURL` et ajouts de la Representation `p`, dont `own` est la déclaration propre.
    fn representation(
        &mut self,
        p: &RepPlace,
        sort: Sort,
        own: Option<&Arc<InfoPlace>>,
        extra: Extra,
        base: &str,
    ) -> Result<(), CopyError> {
        let Extra { attrs, head, tail } = extra;
        let children = head.len() + tail.len() > 0;
        let mut info = String::new();
        if let Some(own) = own {
            if !attrs.is_empty() {
                self.edit(own.attrs..own.attrs, attrs)?;
            }
            if own.self_closing && children {
                let by = format!(">{head}{tail}</{}>", own.name);
                self.edit(own.open.end - 2..own.open.end, by)?;
            } else if children {
                self.edit(own.open.end..own.open.end, head)?;
                self.edit(own.close..own.close, tail)?;
            }
        } else if children || !attrs.is_empty() {
            let name = format!("{}{}", p.prefix, sort.element());
            info = if children {
                format!("<{name}{attrs}>{head}{tail}</{name}>")
            } else {
                format!("<{name}{attrs}/>")
            };
        }
        self.written.add(base);
        let element = if let Some(r) = &p.base {
            self.rep_bases.insert(r.start, base.to_owned());
            String::new()
        } else {
            let base = written("", base);
            format!("<{0}BaseURL>{base}</{0}BaseURL>", p.prefix)
        };
        if p.self_closing {
            let by = format!(">{element}{info}</{}Representation>", p.prefix);
            return self.edit(p.open.end - 2..p.open.end, by);
        }
        if !element.is_empty() {
            self.edit(p.insert..p.insert, element)?;
        }
        if !info.is_empty() {
            self.edit(p.tail..p.tail, info)?;
        }
        Ok(())
    }

    /// Texte de chaque URI déjà là.
    fn uris(&mut self, places: &[RepPlace], uris: &[MpdUri]) -> Result<(), CopyError> {
        let mut infos: HashMap<usize, &InfoPlace> = HashMap::new();
        for p in places {
            for i in p
                .template
                .iter()
                .chain(&p.list)
                .chain(&p.base_info)
                .flatten()
            {
                infos.insert(i.open.start, i);
            }
        }
        let mut infos: Vec<&InfoPlace> = infos.into_values().collect();
        infos.sort_unstable_by_key(|i| i.open.start);
        let mut seen: HashSet<Url> = HashSet::new();
        // Representations copiées avant chaque rang.
        let bad: HashSet<RepRef> = self.bad.iter().map(|(r, _)| *r).collect();
        let mut copied = vec![0usize];
        for p in places {
            let is = matches!(self.fates.get(&p.rep), Some(RepFate::Local { .. }));
            copied.push(copied[copied.len() - 1] + usize::from(is && !bad.contains(&p.rep)));
        }
        let copied = |r: &Range<usize>| copied.get(r.end) != copied.get(r.start);
        for same in uris.chunk_by(|a, b| a.range == b.range) {
            let u = &same[0];
            self.work.spend(u.range.len())?;
            let v = ma_dash::uri_value(&self.text[u.range.clone()], u.attr.is_some());
            let v = v.unwrap_or_default();
            let v = v.trim();
            let by = if u.alternate && copied(&u.under) {
                // Un lecteur peut la préférer à la première : elle reste dans la copie.
                "./".to_owned()
            } else if u.remote || u.alternate {
                match self.online(u, v) {
                    Ok(url) => {
                        let text = url.to_string();
                        let mut address = url.clone();
                        address.set_fragment(None);
                        if seen.insert(address) {
                            self.keep(2 * text.len())?;
                            self.kept.push(url);
                        }
                        text
                    }
                    Err(url) => {
                        self.refuse(url)?;
                        REFUSED_URI.to_owned()
                    }
                }
            } else if u.element == "BaseURL" {
                let own = self.rep_bases.get(&u.range.start);
                own.map_or("./", String::as_str).to_owned()
            } else if u.element == "InitializationSet" {
                let at = join(&self.chain(&u.base_chain), v);
                let name = at.and_then(|u| self.named(&u));
                name.unwrap_or(ABSENT).to_owned()
            } else {
                let i = infos.partition_point(|i| i.open.start <= u.tag);
                let info = i.checked_sub(1).map(|i| infos[i]);
                self.declared(info.filter(|i| u.tag < i.end), u, v)?
            };
            self.written.add(&by);
            self.edit(u.range.clone(), written("", &by))?;
        }
        Ok(())
    }

    /// Texte de l'URI `u`, de valeur `v`, dans la déclaration `info` (`None` : le modèle ne la lit pas).
    fn declared(
        &mut self,
        info: Option<&InfoPlace>,
        u: &MpdUri,
        v: &str,
    ) -> Result<String, CopyError> {
        let refused = || REFUSED_URI.to_owned();
        let Some((info, texts)) = info.and_then(|i| Some((i, self.texts.get(&i.open.start)?)))
        else {
            return Ok(refused());
        };
        let init = || texts.init.clone().flatten();
        let text = match (u.element, u.attr) {
            ("SegmentTemplate", Some("media")) if u.tag == info.open.start => texts.media.clone(),
            ("SegmentTemplate", Some("initialization")) if u.tag == info.open.start => init(),
            ("Initialization", _) if info.init == Some(u.tag) => init(),
            ("Initialization", _) | (_, Some("media" | "initialization")) => {
                let k = info.urls.binary_search(&u.tag).ok();
                k.and_then(|k| texts.urls.as_ref()?.get(k)?.clone())
            }
            _ => match texts.side.clone() {
                None | Some(Side::Refused) => None,
                Some(Side::Absent(at)) => {
                    let file = at
                        .filter(|_| !u.template)
                        .and_then(|(base, form)| form.text(self.named(&join(&base, v)?)?));
                    Some(file.unwrap_or_else(|| ABSENT.to_owned()))
                }
                Some(Side::Remote(base, rep)) if u.template => {
                    let decl = self.decl(rep)?;
                    Some(self.absolute_template(&decl, v, &base)?)
                }
                Some(Side::Remote(base, _)) => {
                    self.work.spend(ENTRY_WORK + base.as_str().len())?;
                    Some(self.absolute(join(&base, v), v)?)
                }
            },
        };
        Ok(text.unwrap_or_else(refused))
    }

    /// Adresse d'une URI qui reste en ligne ; erreur : celle qui est refusée.
    fn online(&self, u: &MpdUri, v: &str) -> Result<Url, Url> {
        if ma_dash::reads_as_file(v) {
            return Err(Url::parse(v).unwrap_or_else(|_| refused_url(v)));
        }
        let at = join(&self.chain(&u.base_chain), v).ok_or_else(|| refused_url(v))?;
        let ok = if u.remote {
            stays_remote(at.as_str())
        } else {
            canonical(at.as_str())
        };
        if ok { Ok(at) } else { Err(at) }
    }

    /// Base au bout de la chaîne de `BaseURL` `chain` du texte d'origine.
    fn chain(&self, chain: &[Range<usize>]) -> Url {
        let mut at = self.base.clone();
        for r in chain {
            let v = ma_dash::uri_value(&self.text[r.clone()], false);
            if let Some(u) = v.and_then(|v| join(&at, v.trim())) {
                at = u;
            }
        }
        at
    }

    /// Écrit le MPD, puis le relit : seuls les textes écrits ici y restent.
    fn finish(mut self, room: u64) -> Result<Localized, CopyError> {
        // Stable : deux insertions au même endroit gardent leur ordre.
        self.edits.sort_by_key(|(r, _)| r.start);
        // Chaque passage a toute la place : seul le dernier texte est gardé.
        let mut left = room;
        let mut out = Output::new(self.text, &mut left);
        for (range, by) in &self.edits {
            self.work.spend(0)?;
            out.replace(range, by)?;
        }
        let mut text = out.finish()?.unwrap_or_else(|| self.text.to_owned());
        self.edits = Vec::new();
        let stop = &mut || self.work.cancel.load(Ordering::Relaxed);
        let uris = scanned(ma_dash::mpd_uris_cancellable(&text, stop), self.base)?;
        self.written.add(REFUSED_URI);
        let mut left = room;
        let mut out = Output::new(&text, &mut left);
        for same in uris.chunk_by(|a, b| a.range == b.range) {
            let r = &same[0].range;
            self.work.spend(r.len())?;
            let v = ma_dash::uri_value(&text[r.clone()], same[0].attr.is_some());
            if !v.as_deref().is_some_and(|v| self.written.has(v)) {
                self.refuse(refused_url(v.as_deref().unwrap_or(&text[r.clone()])))?;
                out.replace(r, REFUSED_URI)?;
            }
        }
        if let Some(changed) = out.finish()? {
            text = changed;
        }
        Ok(Localized {
            text,
            kept: self.kept,
            refused: self.refused,
            uncopiable: self.bad,
        })
    }
}

/// Representations copiées dont `out`, relu par le modèle, ne désigne pas les fichiers prévus : init,
/// premiers, milieu et dernier segments, leur nombre et leurs instants.
fn unfaithful(
    out: &Localized,
    base: &Url,
    old: &mut Segmenter<'_>,
    fates: &HashMap<RepRef, RepFate>,
    names: &Names,
    work: &mut Work<'_>,
) -> Result<Vec<RepRef>, CopyError> {
    let probe = Url::parse(PROBE).map_err(|_| cancelled(base))?;
    let stop = &mut || work.cancel.load(Ordering::Relaxed);
    let new = ma_dash::parse_str_cancellable(&out.text, &probe, stop);
    let (new, _) = scanned(new, base)?;
    let bad: HashSet<RepRef> = out.uncopiable.iter().map(|(r, _)| *r).collect();
    let mut new = Segmenter::cancellable(&new, &probe, work.cancel);
    let mut wrong = Vec::new();
    for (&rep, fate) in fates {
        work.spend(0)?;
        let RepFate::Local { folder, media } = fate else {
            continue;
        };
        if bad.contains(&rep) {
            continue;
        }
        let (was, is) = (old.segments(rep), new.segments(rep));
        live(work)?;
        let Ok(was) = was else { continue };
        let same = is.is_ok_and(|is| {
            // Une adresse sans nom est refusée : rien à comparer.
            let designates = |was: &Url, is: &Url| match names.get(was).filter(|_| web(was)) {
                Some(n) => probe.join(n.as_str()).is_ok_and(|u| u == *is),
                None => is.scheme() != probe.scheme(),
            };
            let init = match (was.init(), is.init()) {
                (Some((a, r)), Some((b, s))) => {
                    designates(&a, &b) && (r == s || b.scheme() != probe.scheme())
                }
                (None, None) => true,
                // Init trop long pour être calculé : refusé.
                (None, Some((b, _))) => b.scheme() != probe.scheme(),
                (Some(_), None) => false,
            };
            if was.kind() == AddressingKind::Base {
                return init
                    && is.kind() == was.kind()
                    && designates(was.base_url(), is.base_url());
            }
            let segment = |k: u64| match (was.get(k), is.get(k)) {
                (Some(a), Some(b)) => {
                    let value = if was.uses_number() {
                        a.number.map(|n| format!("{n:05}"))
                    } else {
                        a.time.filter(|_| was.uses_time()).map(|t| t.to_string())
                    };
                    let at = match value {
                        Some(v) => {
                            let name = format!("{folder}/seg-{v}.{}", media.ext());
                            !names.taken(&name, &a.uri)
                                && probe.join(&name).is_ok_and(|u| u == b.uri)
                        }
                        None => designates(&a.uri, &b.uri),
                    };
                    at && (a.start, a.duration, a.time) == (b.start, b.duration, b.time)
                }
                // Adresse incalculable : refusée.
                (None, b) => b.is_none_or(|b| b.uri.scheme() != probe.scheme()),
                (Some(_), None) => false,
            };
            let n = was.len();
            init && is.kind() == was.kind() && is.len() == n && sampled(n).all(segment)
        });
        if !same {
            wrong.push(rep);
        }
    }
    wrong.sort_unstable();
    Ok(wrong)
}
