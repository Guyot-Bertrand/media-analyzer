//! Plan de la copie locale d'un MPD (`NET.DL.03`, `COPY.NAME.01`) : [`plan_dash`]. Le MPD est lu une
//! fois ; les segments des Representations choisies sont calculés, jamais demandés ici.
//!
//! - **Bornes** : [`PlanLimits`] (texte, Representations du MPD, segments en tout, taille du plan,
//!   dossiers) et [`ma_dash::MAX_SEGMENTS_PER_REPRESENTATION`] segments par Representation ; au-delà,
//!   `ManifestBudget` : jamais une copie coupée en silence.
//! - **Noms** : un dossier par modèle développé, à son rang dans le MPD quel que soit le choix ; un
//!   segment de modèle porte son numéro ou son instant, ce que le modèle réécrit désigne.
//! - **Encodage** : un MPD UTF-16 ou ISO-8859-1 est réécrit en UTF-8, sa déclaration corrigée avant
//!   toute réécriture ; ses octets d'origine vont dans `origine/`.
//! - **Direct** : les segments listés, ou ceux de la fenêtre à l'heure de la copie ([`CopyPlan::at`]).
//! - **Representation non copiable** : adressage incalculable, modèle qui n'est pas en `http(s)`, ou que
//!   le MPD réécrit ne désignerait pas ([`uris::localize`]). Rien n'en est copié, et elle est dite
//!   absente avec sa raison. La table garde celles de ses adresses qui se calculent et que rien d'autre
//!   ne demande ([`CopyPlan::uncopiable`]) : aucune, si son adressage est incalculable. Une entrée d'une
//!   liste qui n'est pas en `http(s)` ne coûte qu'elle-même ; irrésoluble, la Representation entière.
//! - **Couche dépendante** (`@dependencyId`) : ses bases sont copiées avec elle ; l'une n'étant pas
//!   copiable, elle ne l'est pas non plus.
//! - **Choix gardé** : la liste des Representations est explicite, « les vidéos » comprises : jointe à un
//!   autre choix ([`TableChoice::union`]), aucune ne se perd.

use super::names::{Group, LocalName, Media, Names, Role};
use super::table::{TableChoice, Why};
use super::{
    BudgetCause, Builder, CopyError, CopyKind, CopyPlan, MAX_URI_BYTES, ManifestKind,
    MissingReason, PlanLimits, Ticker, WATCH, cancelled, estimate, fabricated, mpd as uris,
    net_error, over, probed, refused_url, web,
};
use crate::ott::dash::{DashClock, SystemClock, rep_kind};
use crate::ott::{MpdTime, NET_CONNECTIONS};
use ma_dash::{
    AdaptationSet, AddressingKind, ContentKind, DashError, Mpd, MpdType, RepRef, Representation,
    SegmentIter, Segmenter,
};
use ma_io::NetErrorKind;
use ma_net::{HttpClient, MAX_TEXT_BYTES};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use url::Url;

/// Têtes demandées au plus par un plan, pour des Representations sans type ni extension connus.
const MAX_PROBES: u32 = 16;

/// Réécritures d'un MPD au plus, pour des couches dont la base se révèle non copiable en l'écrivant.
const MAX_LAYER_ROUNDS: u32 = 8;

/// Choix de l'utilisateur pour un MPD.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DashCopyChoice {
    /// Representations à copier ; `None` : toutes les vidéos.
    pub reps: Option<Vec<RepRef>>,
    /// Toutes les Representations audio, en plus.
    pub audio: bool,
    /// Tous les sous-titres.
    pub text: bool,
    /// Toutes les images (vignettes).
    pub images: bool,
}

/// Representation d'un MPD, choisie ou non (fenêtre de choix).
#[derive(Debug, Clone, PartialEq)]
pub struct CopyRep {
    pub rep: RepRef,
    /// `@id` ; vide s'il manque.
    pub id: String,
    pub kind: ContentKind,
    pub bandwidth: Option<u64>,
    pub resolution: Option<(u32, u32)>,
    pub lang: Option<String>,
    /// Durée copiée : celle de la Period, ou des segments listés (direct, durée inconnue) ; 0 si
    /// elle est inconnue.
    pub duration_s: f64,
    pub chosen: bool,
}

/// Lit le MPD (une requête, annulable) et forme le plan de sa copie : chaque ressource des
/// Representations choisies une fois, `SegmentBase` compris (fichier entier). `xlink` ni résolu ni
/// copié ; segments chiffrés copiés tels quels. `names` : noms déjà donnés, ceux d'une copie à
/// reprendre.
///
/// # Errors
/// `Net` : lecture de `mpd` (`Cancelled` si `cancel` est levé), `Refused` si ce n'est pas une URL
/// `http(s)`, `Protocol` si ce n'est pas un MPD lisible ; `ManifestBudget`.
pub fn plan_dash(
    client: &HttpClient,
    mpd: &Url,
    choice: &DashCopyChoice,
    names: Names,
    cancel: &AtomicBool,
) -> Result<CopyPlan, CopyError> {
    plan_dash_with(client, mpd, choice, names, cancel, &PlanLimits::default())
}

/// [`plan_dash`] sous le budget de lecture `limits` (essais à petites bornes).
///
/// # Errors
/// Celles de [`plan_dash`].
pub fn plan_dash_with(
    client: &HttpClient,
    mpd: &Url,
    choice: &DashCopyChoice,
    names: Names,
    cancel: &AtomicBool,
    limits: &PlanLimits,
) -> Result<CopyPlan, CopyError> {
    let sizes = FileSizes::default();
    plan_dash_sized(client, mpd, choice, names, cancel, limits, &sizes)
}

/// [`plan_dash_with`], sans redemander les tailles de `sizes`, qui reçoit les nouvelles (fenêtre de
/// choix : un plan par case cochée).
///
/// # Errors
/// Celles de [`plan_dash`].
#[allow(clippy::too_many_lines)] // lecture, Representations, puis réécriture
pub fn plan_dash_sized(
    client: &HttpClient,
    mpd: &Url,
    choice: &DashCopyChoice,
    names: Names,
    cancel: &AtomicBool,
    limits: &PlanLimits,
    sizes: &FileSizes,
) -> Result<CopyPlan, CopyError> {
    if !web(mpd) {
        return Err(net_error(NetErrorKind::Refused, mpd, "URL hors http(s)").into());
    }
    let (base, bytes) = client.get_final(mpd, None, MAX_TEXT_BYTES, cancel)?;
    if bytes.len() as u64 > limits.text_bytes {
        return Err(over(BudgetCause::Text, false));
    }
    if !ma_dash::is_mpd(&bytes) {
        return Err(net_error(NetErrorKind::Protocol, mpd, "pas un MPD").into());
    }
    let (text, raw) = utf8(bytes).map_err(|e| unreadable(mpd, &e))?;
    let now = SystemClock.now();
    let model = parsed(&text, &base).map_err(|e| unreadable(mpd, &e))?;
    // Moins de Representations choisies n'y change rien : la fenêtre de choix les montre toutes.
    if all_reps(&model).nth(limits.representations).is_some() {
        return Err(over(BudgetCause::Representations, false));
    }
    let live = model.kind == MpdType::Dynamic;
    let choice = &with_bases(&model, choice);

    let mut b = Builder::new(*limits, names);
    b.live = live;
    // Un budget cumulé peut tenir avec moins de Representations.
    b.master = all_reps(&model).nth(1).is_some();
    b.page(mpd, &base, fabricated("manifest.mpd"), (text, raw))?;
    let served = Segments {
        model: &model,
        base: &base,
        now,
    };
    let mut sg = served.segmenter();
    let mut ticker = Ticker { n: 0, cancel };
    let mut total = 0u64;
    let mut reps = Vec::new();
    let wanted: Option<HashSet<RepRef>> = choice.reps.as_ref().map(|v| v.iter().copied().collect());
    // Fichiers entiers (`SegmentBase`), et leur taille d'après le débit déclaré.
    let mut files: Vec<(Url, u64)> = Vec::new();
    let mut seen: HashSet<Url> = HashSet::new();
    let mut estimate_bytes = 0u64;
    // Dossier de chaque modèle, choisi ou non : un autre choix ne décale rien.
    let mut folders: HashMap<String, String> = HashMap::new();
    let mut fates: HashMap<RepRef, uris::RepFate> = HashMap::new();
    let mut probes = 0u32;
    for (rep, a, r, period) in all_reps(&model) {
        if ticker.tick() {
            return Err(cancelled(mpd));
        }
        let kind = rep_kind(a, r);
        let chosen = is_chosen(choice, wanted.as_ref(), rep, kind);
        let pattern = uris::pattern(&model, &base, rep);
        let folder = folders
            .entry(pattern.unwrap_or_else(|| format!("{rep:?}")))
            .or_insert_with(|| b.names.folder(group(kind), 1))
            .clone();
        let mut duration = period.unwrap_or(0);
        if chosen && let Ok(segs) = served.of(&mut sg, rep) {
            total = total.saturating_add(segs.len());
            if segs.capped() || total > limits.segments {
                return Err(over(BudgetCause::Segments, b.master));
            }
            if live || period.is_none() {
                duration = span(&segs).unwrap_or(duration);
            }
            let media = media(client, r, &segs, &b.names, &mut probes, cancel);
            let bytes = estimate(r.bandwidth.unwrap_or(0), secs(duration));
            let whole = named_all(&mut b, &segs, &folder, media, &mut ticker, mpd)?;
            if !whole {
                fates.insert(rep, uris::RepFate::Refused);
            } else if segs.kind() == AddressingKind::Base {
                let f = segs.base_url();
                // Sans `BaseURL` ni adressage, l'adresse est celle du MPD.
                if *f != base && web(f) && seen.insert(f.clone()) {
                    files.push((f.clone(), bytes));
                }
            } else {
                estimate_bytes = estimate_bytes.saturating_add(bytes);
            }
            let local = uris::RepFate::Local { folder, media };
            fates.entry(rep).or_insert(local);
        } else if chosen {
            // Adressage incalculable : dit à l'ouverture.
            let at = ma_dash::resolve_base(&model, rep, &base);
            b.missing.push(at, MissingReason::Uncopiable);
            fates.insert(rep, uris::RepFate::Refused);
        }
        reps.push(CopyRep {
            rep,
            id: r.id.clone().unwrap_or_default(),
            kind,
            bandwidth: r.bandwidth,
            resolution: r.width.zip(r.height),
            lang: a.lang.clone(),
            duration_s: secs(duration),
            chosen,
        });
    }
    estimate_bytes = lengths(client, &files, sizes, cancel)
        .into_iter()
        .fold(estimate_bytes, u64::saturating_add);
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(mpd));
    }

    let mut room = limits.rewrite_bytes;
    let mut pages = Vec::new();
    for page in std::mem::take(&mut b.pending) {
        let mut rounds = 0..MAX_LAYER_ROUNDS;
        // Une couche refusée après coup est déjà écrite sous ses noms locaux : la page est refaite sans elle.
        let out = loop {
            for rep in orphans(&model, &fates) {
                fates.insert(rep, uris::RepFate::Refused);
                let at = served.witness(&mut sg, rep);
                b.missing.push(at, MissingReason::Uncopiable);
            }
            let mut left = room;
            let mut out = uris::localize(
                &page.text, &model, &base, &fates, &b.names, &mut left, cancel,
            )?;
            for (rep, _) in std::mem::take(&mut out.uncopiable) {
                fates.insert(rep, uris::RepFate::Refused);
                let at = served.witness(&mut sg, rep);
                // Pas « refusée » : l'adresse montrée est valide, c'est la Representation qui ne va pas.
                b.missing.push(at, MissingReason::Uncopiable);
            }
            if orphans(&model, &fates).is_empty() {
                room = left;
                break out;
            }
            if rounds.next().is_none() {
                return Err(over(BudgetCause::Rewrite, false));
            }
        };
        for u in out.refused {
            b.missing.push(u, MissingReason::Refused);
        }
        b.keep_remote(out.kept, &mut HashSet::new());
        let text = offline(&out.text, mpd, &fates, now, limits, cancel)?;
        pages.push(page.rewritten(text));
    }
    let uncopiable = if fates.values().any(|f| *f == uris::RepFate::Refused) {
        only_copied(&mut b, &served, &mut sg, &fates, &mut ticker, mpd)?
    } else {
        Vec::new()
    };
    Ok(CopyPlan {
        format: ManifestKind::Dash,
        absent: b.absents(),
        uncopiable,
        items: b.items,
        pages,
        choice: TableChoice::Dash(explicit(choice, &reps)),
        remote: b.remote,
        estimate_bytes,
        live,
        origin: mpd.clone(),
        missing: b.missing.list,
        missing_more: b.missing.more,
        variants: Vec::new(),
        reps,
        online: 0,
        xlinks: u32::try_from(model.xlinks.len()).unwrap_or(u32::MAX),
        at: live.then_some(now),
    })
}

/// MPD réécrit `text`, réduit aux Representations copiées, et fini ([`ma_dash::offline_mpd`]).
fn offline(
    text: &str,
    on: &Url,
    fates: &HashMap<RepRef, uris::RepFate>,
    now: MpdTime,
    limits: &PlanLimits,
    cancel: &AtomicBool,
) -> Result<String, CopyError> {
    let local = |f: &uris::RepFate| matches!(f, uris::RepFate::Local { .. });
    let kept = fates.iter().filter(|(_, f)| local(f)).map(|(r, _)| *r);
    let kept: HashSet<RepRef> = kept.collect();
    let out = match ma_dash::offline_mpd(text, &kept, now, cancel) {
        None => return Err(cancelled(on)),
        Some(Err(DashError::TooLarge { .. })) => return Err(over(BudgetCause::Rewrite, false)),
        Some(Err(e)) => return Err(unreadable(on, &e)),
        Some(Ok(out)) => out.text,
    };
    if out.len() as u64 > limits.rewrite_bytes {
        return Err(over(BudgetCause::Rewrite, false));
    }
    Ok(out)
}

/// Segments nommés au plus par [`rewrite_any`] : au-delà, les Representations sont retirées.
const ANY_SEGMENTS: u64 = 2_000;

/// [`super::rewrite_any`] pour un MPD : dossiers et noms comme [`plan_dash`], une Representation sur quatre
/// non choisie.
pub(super) fn rewrite_any(text: &str, base: &Url, draw: u8) -> Option<super::AnyRewrite> {
    let model = parsed(text, base).ok()?;
    let cancel = &AtomicBool::new(false);
    let limits = PlanLimits::default();
    let mut b = Builder::new(limits, Names::new());
    let served = Segments {
        model: &model,
        base,
        now: MpdTime { unix_ns: 0 },
    };
    let mut sg = served.segmenter();
    let mut ticker = Ticker { n: 0, cancel };
    let mut folders: HashMap<String, String> = HashMap::new();
    let mut fates = HashMap::new();
    let (mut left, mut rank) = (ANY_SEGMENTS, usize::from(draw));
    for (rep, a, r, _) in all_reps(&model) {
        rank += 1;
        let folder = folders
            .entry(uris::pattern(&model, base, rep).unwrap_or_else(|| format!("{rep:?}")))
            .or_insert_with(|| b.names.folder(group(rep_kind(a, r)), 1))
            .clone();
        if rank.is_multiple_of(4) {
            continue;
        }
        let Ok(segs) = served.of(&mut sg, rep) else {
            fates.insert(rep, uris::RepFate::Refused);
            continue;
        };
        let Some(rest) = left.checked_sub(count(&segs)) else {
            continue;
        };
        left = rest;
        let media = Media::of_mime(r.mime_type.as_deref(), r.codecs.as_deref());
        let whole = named_all(&mut b, &segs, &folder, media, &mut ticker, base).ok()?;
        let local = uris::RepFate::Local { folder, media };
        fates.insert(rep, if whole { local } else { uris::RepFate::Refused });
    }
    let mut room = limits.rewrite_bytes;
    let out = uris::localize(text, &model, base, &fates, &b.names, &mut room, cancel).ok()?;
    for (rep, _) in &out.uncopiable {
        fates.insert(*rep, uris::RepFate::Refused);
    }
    Some(super::AnyRewrite {
        text: offline(&out.text, base, &fates, served.now, &limits, cancel).ok()?,
        names: HashSet::new(),
        kept: out.kept.iter().map(Url::to_string).collect(),
    })
}

/// Representations citées par le `@dependencyId` de chacune, dans sa Period.
fn dependencies(model: &Mpd) -> HashMap<RepRef, Vec<RepRef>> {
    let mut out = HashMap::new();
    if all_reps(model).all(|(_, _, r, _)| r.dependency_ids.is_empty()) {
        return out;
    }
    let mut ids: HashMap<(u32, &str), RepRef> = HashMap::new();
    for (rep, _, r, _) in all_reps(model) {
        if let Some(id) = &r.id {
            ids.entry((rep.period, id)).or_insert(rep);
        }
    }
    for (rep, _, r, _) in all_reps(model) {
        let on = r.dependency_ids.iter();
        let on = on.filter_map(|id| ids.get(&(rep.period, id.as_str())));
        let on: Vec<RepRef> = on.copied().filter(|on| *on != rep).collect();
        if !on.is_empty() {
            out.insert(rep, on);
        }
    }
    out
}

/// `choice`, plus les Representations dont dépend une couche choisie : seule, elle ne se décode pas.
fn with_bases(model: &Mpd, choice: &DashCopyChoice) -> DashCopyChoice {
    let on = dependencies(model);
    if on.is_empty() {
        return choice.clone();
    }
    let wanted: Option<HashSet<RepRef>> = choice.reps.as_ref().map(|v| v.iter().copied().collect());
    let (mut chosen, mut named) = (HashSet::new(), Vec::new());
    for (rep, a, r, _) in all_reps(model) {
        let kind = rep_kind(a, r);
        if is_chosen(choice, wanted.as_ref(), rep, kind) {
            chosen.insert(rep);
        }
        let video = wanted.is_none() && kind == ContentKind::Video;
        if video || wanted.as_ref().is_some_and(|w| w.contains(&rep)) {
            named.push(rep);
        }
    }
    let before = named.len();
    let mut left: Vec<RepRef> = chosen.iter().copied().collect();
    while let Some(rep) = left.pop() {
        for base in on.get(&rep).into_iter().flatten() {
            if chosen.insert(*base) {
                named.push(*base);
                left.push(*base);
            }
        }
    }
    if named.len() == before {
        return choice.clone();
    }
    named.sort_unstable();
    DashCopyChoice {
        reps: Some(named),
        ..choice.clone()
    }
}

/// Couches copiées dont une base ne l'est pas, de proche en proche.
fn orphans(model: &Mpd, fates: &HashMap<RepRef, uris::RepFate>) -> Vec<RepRef> {
    let local = |r: &RepRef| matches!(fates.get(r), Some(uris::RepFate::Local { .. }));
    let mut layers: HashMap<RepRef, Vec<RepRef>> = HashMap::new();
    for (rep, on) in dependencies(model) {
        for base in on {
            layers.entry(base).or_default().push(rep);
        }
    }
    let mut left: Vec<RepRef> = layers.keys().copied().filter(|r| !local(r)).collect();
    let mut out: HashSet<RepRef> = HashSet::new();
    while let Some(base) = left.pop() {
        for layer in layers.get(&base).into_iter().flatten() {
            if local(layer) && out.insert(*layer) {
                left.push(*layer);
            }
        }
    }
    let mut out: Vec<RepRef> = out.into_iter().collect();
    out.sort_unstable();
    out
}

/// `choice`, sa liste écrite en entier : `None` y vaut les vidéos de `reps`.
fn explicit(choice: &DashCopyChoice, reps: &[CopyRep]) -> DashCopyChoice {
    let videos = reps.iter().filter(|r| r.kind == ContentKind::Video);
    let videos = || videos.map(|r| r.rep).collect();
    DashCopyChoice {
        reps: Some(choice.reps.clone().unwrap_or_else(videos)),
        ..choice.clone()
    }
}

fn group(kind: ContentKind) -> Group {
    match kind {
        ContentKind::Video => Group::Video,
        ContentKind::Audio => Group::Audio,
        ContentKind::Text => Group::Text,
        ContentKind::Image => Group::Image,
        ContentKind::Other => Group::Other,
    }
}

/// Type des segments de `r` : celui du MPD, sinon celui de `names`, sinon l'extension de leur adresse,
/// sinon leur tête.
fn media(
    client: &HttpClient,
    r: &Representation,
    segs: &SegmentIter,
    names: &Names,
    probes: &mut u32,
    cancel: &AtomicBool,
) -> Media {
    let whole = segs.kind() == AddressingKind::Base;
    let found = match Media::of_mime(r.mime_type.as_deref(), r.codecs.as_deref()) {
        Media::Other => {
            let first = resource(segs, 1).map(|r| r.url).filter(web);
            first.and_then(|u| {
                // Déjà nommé par la copie à reprendre : une sonde manquée ne le renomme pas.
                let known = names.get(&u).and_then(Media::of_name);
                known.or_else(|| Media::of_url(&u)).or_else(|| {
                    *probes += 1;
                    let ask = *probes <= MAX_PROBES;
                    ask.then(|| probed(client, &(u, 0), cancel)).flatten()
                })
            })
        }
        known => Some(known),
    };
    match found.unwrap_or(Media::Other) {
        // Un fichier entier n'est pas un segment.
        Media::Segment if whole => Media::Mp4,
        m => m,
    }
}

/// Nomme chaque ressource de `segs` et l'ajoute au plan ; refusée, elle est comptée absente. Faux si le
/// modèle réécrit ne pourrait pas toutes les désigner.
fn named_all(
    b: &mut Builder,
    segs: &SegmentIter,
    folder: &str,
    media: Media,
    ticker: &mut Ticker<'_>,
    on: &Url,
) -> Result<bool, CopyError> {
    let template = !matches!(segs.kind(), AddressingKind::Base | AddressingKind::List);
    let mut whole = true;
    for k in 0..count(segs) {
        if ticker.tick() {
            return Err(cancelled(on));
        }
        // Une adresse qui ne se calcule pas est dite par la réécriture.
        let Some(r) = resource(segs, k) else { continue };
        let long = r.url.as_str().len() > MAX_URI_BYTES;
        let url = if long {
            refused_url(r.url.as_str())
        } else {
            r.url
        };
        let segment = r.kind == CopyKind::Segment;
        match b.names.name(folder, r.role, media, &url) {
            None => {
                b.missing.push(url, MissingReason::NameCollision);
                whole = false;
            }
            Some(name) if web(&url) => b.push(url, name, r.kind, r.ranged)?,
            Some(name) => {
                b.missing.push(url.clone(), MissingReason::Refused);
                b.absent(url, name, Why::Net(NetErrorKind::Refused))?;
                whole &= !(template && segment);
            }
        }
    }
    Ok(whole)
}

/// Retire du plan ce que seules des Representations non copiables demandaient, et en rend les adresses.
fn only_copied(
    b: &mut Builder,
    served: &Segments<'_>,
    sg: &mut Segmenter<'_>,
    fates: &HashMap<RepRef, uris::RepFate>,
    ticker: &mut Ticker<'_>,
    on: &Url,
) -> Result<Vec<Url>, CopyError> {
    let mut used: HashSet<LocalName> = HashSet::new();
    for (rep, fate) in fates {
        let uris::RepFate::Local { folder, media } = fate else {
            continue;
        };
        let Ok(segs) = served.of(sg, *rep) else {
            continue;
        };
        for k in 0..count(&segs) {
            if ticker.tick() {
                return Err(cancelled(on));
            }
            // Le nom déjà donné.
            let name =
                resource(&segs, k).and_then(|r| b.names.name(folder, r.role, *media, &r.url));
            used.extend(name);
        }
    }
    let (kept, dropped): (Vec<_>, Vec<_>) = std::mem::take(&mut b.items)
        .into_iter()
        .partition(|i| used.contains(&i.name));
    b.items = kept;
    b.at.retain(|name, _| used.contains(name));
    Ok(dropped.into_iter().map(|i| i.url).collect())
}

fn unreadable(mpd: &Url, e: &DashError) -> CopyError {
    net_error(NetErrorKind::Protocol, mpd, &e.to_string()).into()
}

/// MPD reçu, en UTF-8 : tel quel, ou décodé, sa déclaration corrigée, avec ses octets d'origine.
fn utf8(bytes: Vec<u8>) -> Result<(String, Option<Vec<u8>>), DashError> {
    if let Cow::Owned(text) = ma_dash::decode(&bytes)?
        && text.as_bytes() != bytes
    {
        return Ok((ma_dash::declare_utf8(&text), Some(bytes)));
    }
    let text = String::from_utf8(bytes).map_err(|_| DashError::Encoding)?;
    Ok((text, None))
}

/// Modèle de `text` (BOM admis) lu en `base`.
fn parsed(text: &str, base: &Url) -> Result<Mpd, DashError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    ma_dash::parse_str(text, base).map(|(m, _)| m)
}

/// Representations dans l'ordre du document, avec la durée de leur Period (nanosecondes).
fn all_reps(
    m: &Mpd,
) -> impl Iterator<Item = (RepRef, &AdaptationSet, &Representation, Option<u64>)> {
    (0u32..).zip(&m.periods).flat_map(|(period, p)| {
        let lasts = p.resolved_duration.map(|d| d.0);
        (0u32..).zip(&p.adaptation_sets).flat_map(move |(set, a)| {
            let reps = (0u32..).zip(&a.representations);
            reps.map(move |(rep, r)| (RepRef { period, set, rep }, a, r, lasts))
        })
    })
}

/// `named` : les Representations nommées par `choice`.
fn is_chosen(
    choice: &DashCopyChoice,
    named: Option<&HashSet<RepRef>>,
    rep: RepRef,
    kind: ContentKind,
) -> bool {
    let named = named.map(|v| v.contains(&rep));
    named == Some(true)
        || match kind {
            ContentKind::Video => named.is_none(),
            ContentKind::Audio => choice.audio,
            ContentKind::Text => choice.text,
            ContentKind::Image => choice.images,
            ContentKind::Other => false,
        }
}

#[allow(clippy::cast_precision_loss)] // secondes d'une estimation
fn secs(ns: u64) -> f64 {
    ns as f64 / 1e9
}

/// Durée des segments listés, en nanosecondes ; `None` : aucun.
fn span(segs: &SegmentIter) -> Option<u64> {
    let (first, last) = (segs.get(0)?, segs.get(segs.len().checked_sub(1)?)?);
    let end = last.start.0.saturating_add(last.duration.0);
    Some(end.saturating_sub(first.start.0))
}

/// Un MPD et son emplacement, à l'heure de la copie.
struct Segments<'a> {
    model: &'a Mpd,
    base: &'a Url,
    now: MpdTime,
}

impl<'a> Segments<'a> {
    fn segmenter(&self) -> Segmenter<'a> {
        Segmenter::new(self.model, self.base)
    }

    /// Segments de `rep` : tous, ou ceux de la fenêtre d'un direct ([`ma_dash::live_segments`]). `Err` :
    /// adressage incalculable.
    fn of(&self, sg: &mut Segmenter<'_>, rep: RepRef) -> Result<SegmentIter, ()> {
        let segs = sg.segments(rep).map_err(|_| ())?;
        Ok(ma_dash::live_segments(self.model, rep, segs, self.now).0)
    }

    /// Adresse qui désigne `rep` à l'utilisateur : celle de son premier segment, à défaut sa base.
    fn witness(&self, sg: &mut Segmenter<'_>, rep: RepRef) -> Url {
        let first = self.of(sg, rep).ok().and_then(|s| resource(&s, 1));
        let first = first.map(|r| r.url).filter(web);
        first.unwrap_or_else(|| ma_dash::resolve_base(self.model, rep, self.base))
    }
}

/// Ressource d'une Representation.
struct Resource {
    url: Url,
    kind: CopyKind,
    role: Role,
    ranged: bool,
}

/// Rangs de [`resource`] : l'init, puis le fichier entier ou chaque segment.
fn count(segs: &SegmentIter) -> u64 {
    let whole = segs.kind() == AddressingKind::Base;
    1 + if whole { 1 } else { segs.len() }
}

/// Ressource de rang `k` ; `None` : pas d'init, ou adresse incalculable. Une entrée de liste illisible a
/// le schéma [`ma_dash::INVALID_SCHEME`].
fn resource(segs: &SegmentIter, k: u64) -> Option<Resource> {
    let whole = segs.kind() == AddressingKind::Base;
    let Some(rank) = k.checked_sub(1) else {
        return segs.init().map(|(url, range)| Resource {
            url,
            kind: CopyKind::Init,
            role: Role::Init,
            ranged: whole || range.is_some(),
        });
    };
    let (url, role, ranged) = if whole {
        (segs.base_url().clone(), Role::Whole, true)
    } else {
        let s = segs.get(rank)?;
        let template = segs.kind() != AddressingKind::List;
        let role = match (s.number, s.time) {
            (Some(n), _) if template && segs.uses_number() => Role::Numbered(n),
            (_, Some(t)) if template && segs.uses_time() => Role::Timed(t),
            _ if template || s.uri == *segs.base_url() => Role::Whole,
            _ => Role::Segment,
        };
        (s.uri, role, s.range.is_some())
    };
    Some(Resource {
        url,
        kind: CopyKind::Segment,
        role,
        ranged,
    })
}

/// Tailles déjà demandées par `HEAD` ([`plan_dash_sized`]) ; `None` : le serveur a répondu sans en
/// donner. Une panne ou un délai n'y est pas : la taille est redemandée au plan suivant.
#[derive(Debug, Default)]
pub struct FileSizes(Mutex<HashMap<Url, Option<u64>>>);

impl FileSizes {
    fn lock(&self) -> MutexGuard<'_, HashMap<Url, Option<u64>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Durée de toutes les demandes de taille d'un plan, au plus.
const SIZES_TIMEOUT: Duration = Duration::from_secs(3);

/// Taille de chaque fichier d'après `sizes`, ou `HEAD`, [`NET_CONNECTIONS`] à la fois ; à défaut,
/// l'estimation donnée. Le premier serveur injoignable, ou [`SIZES_TIMEOUT`], met fin aux demandes :
/// une estimation ne fait jamais échouer le plan.
fn lengths(
    client: &HttpClient,
    files: &[(Url, u64)],
    sizes: &FileSizes,
    cancel: &AtomicBool,
) -> Vec<u64> {
    let asked: Vec<&Url> = {
        let known = sizes.lock();
        let urls = files.iter().map(|(u, _)| u);
        urls.filter(|u| !known.contains_key(*u)).collect()
    };
    let workers = NET_CONNECTIONS.min(asked.len());
    let (next, left) = (AtomicUsize::new(0), AtomicUsize::new(workers));
    // `stop` : plus de nouvelle demande ; `halt` : celles en cours aussi.
    let (stop, halt) = (AtomicBool::new(false), AtomicBool::new(false));
    let deadline = Instant::now() + SIZES_TIMEOUT;
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                while !stop.load(Ordering::SeqCst) && !halt.load(Ordering::SeqCst) {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(url) = asked.get(i) else { break };
                    let len = match client.head(url, &halt) {
                        Ok(m) => m.len,
                        Err(e) if matches!(e.kind, NetErrorKind::Status(_)) => None,
                        Err(_) => {
                            stop.store(true, Ordering::SeqCst);
                            break;
                        }
                    };
                    sizes.lock().insert((*url).clone(), len);
                }
                left.fetch_sub(1, Ordering::SeqCst);
            });
        }
        while left.load(Ordering::SeqCst) > 0 {
            if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
                halt.store(true, Ordering::SeqCst);
                break;
            }
            std::thread::sleep(WATCH);
        }
    });
    let known = sizes.lock();
    let size =
        |(url, estimate): &(Url, u64)| known.get(url).copied().flatten().unwrap_or(*estimate);
    files.iter().map(size).collect()
}
