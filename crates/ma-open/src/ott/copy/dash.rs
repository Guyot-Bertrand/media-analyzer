//! Plan de la copie locale d'un MPD (`NET.DL.03`) : [`plan_dash`]. Le MPD est lu une fois ; les
//! segments des Representations choisies sont calculés, jamais demandés ici.
//!
//! - **Bornes** : [`PlanLimits`] (texte, Representations du MPD, segments en tout, taille du plan, dossiers) et
//!   [`ma_dash::MAX_SEGMENTS_PER_REPRESENTATION`] segments par Representation ; au-delà,
//!   `ManifestBudget` : jamais une copie coupée en silence.
//! - **Encodage** : un MPD UTF-16 ou ISO-8859-1 est copié en UTF-8, sa déclaration corrigée avant
//!   toute réécriture et tout contrôle ; ses octets d'origine vont dans `.orig`
//!   ([`CopyPlan::raw`]).
//! - **Direct** : les segments listés, ou ceux de la fenêtre à l'heure de la copie, gardée avec
//!   l'origine ([`CopyPlan::at`]).
//! - **Hors ligne ou non** : le MPD réécrit est relu. Une Representation choisie dont une adresse y
//!   reste distante (requête variable, « & » dans un chemin, segment de chemin vide) est comptée
//!   ([`CopyPlan::online`]) ; un fichier dont l'adresse y est refusée n'est pas téléchargé.

use super::{
    BudgetCause, Builder, CopyError, CopyItem, CopyKind, CopyPlan, ManifestKind, MissingReason,
    PlanLimits, Ticker, WATCH, cancelled, estimate, mpd as uris, net_error, over, refused_url,
    remote_only, safe_rel, web,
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
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use url::Url;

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

/// Dossier fictif sous lequel le MPD réécrit est relu.
const PROBE_ROOT: &str = "/media-analyzer-copy";

/// Lit le MPD (une requête, annulable) et forme le plan de sa copie : chaque ressource des
/// Representations choisies une fois, `SegmentBase` compris (fichier entier). `xlink` ni résolu ni
/// copié ; segments chiffrés copiés tels quels.
///
/// # Errors
/// `Net` : lecture de `mpd` (`Cancelled` si `cancel` est levé), `Refused` si ce n'est pas une URL
/// `http(s)` sûre, `Protocol` si ce n'est pas un MPD lisible ; `ManifestBudget` ; `Location`, avant
/// toute requête, si des lecteurs liraient son dossier autrement.
pub fn plan_dash(
    client: &HttpClient,
    mpd: &Url,
    choice: &DashCopyChoice,
    cancel: &AtomicBool,
) -> Result<CopyPlan, CopyError> {
    plan_dash_with(client, mpd, choice, cancel, &PlanLimits::default())
}

/// [`plan_dash`] sous le budget de lecture `limits` (essais à petites bornes).
///
/// # Errors
/// Celles de [`plan_dash`].
pub fn plan_dash_with(
    client: &HttpClient,
    mpd: &Url,
    choice: &DashCopyChoice,
    cancel: &AtomicBool,
    limits: &PlanLimits,
) -> Result<CopyPlan, CopyError> {
    plan_dash_sized(client, mpd, choice, cancel, limits, &FileSizes::default())
}

/// [`plan_dash_with`], sans redemander les tailles de `sizes`, qui reçoit les nouvelles (fenêtre de
/// choix : un plan par case cochée).
///
/// # Errors
/// Celles de [`plan_dash`].
#[allow(clippy::too_many_lines)] // lecture, Representations, puis relecture
pub fn plan_dash_sized(
    client: &HttpClient,
    mpd: &Url,
    choice: &DashCopyChoice,
    cancel: &AtomicBool,
    limits: &PlanLimits,
    sizes: &FileSizes,
) -> Result<CopyPlan, CopyError> {
    let Some(manifest) = safe_rel(mpd) else {
        return Err(net_error(NetErrorKind::Refused, mpd, "URL hors http(s)").into());
    };
    // Dossiers venus de l'adresse seule ; avec la destination : `check_plan_location`.
    uris::check_location(&manifest, None, mpd)?;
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

    let mut b = Builder::new(*limits);
    b.format = ManifestKind::Dash;
    b.live = live;
    // Un budget cumulé peut tenir avec moins de Representations.
    b.master = all_reps(&model).nth(1).is_some();
    b.playlist(mpd, &base, (text, raw))?;
    let served = Segments {
        model: &model,
        base: &base,
        now,
    };
    let mut sg = served.segmenter();
    let mut ticker = Ticker { n: 0, cancel };
    let mut total = 0u64;
    let mut reps = Vec::new();
    let named: Option<HashSet<RepRef>> = choice.reps.as_ref().map(|v| v.iter().copied().collect());
    // Fichiers entiers (`SegmentBase`), et leur taille d'après le débit déclaré.
    let mut files: Vec<(Url, u64)> = Vec::new();
    let mut seen: HashSet<Url> = HashSet::new();
    let mut estimate_bytes = 0u64;
    for (rep, a, r, period) in all_reps(&model) {
        if ticker.tick() {
            return Err(cancelled(mpd));
        }
        let kind = rep_kind(a, r);
        let chosen = is_chosen(choice, named.as_ref(), rep, kind);
        let mut duration = period.unwrap_or(0);
        if chosen && let Ok(segs) = served.of(&mut sg, rep) {
            total = total.saturating_add(segs.len());
            if segs.capped() || total > limits.segments {
                return Err(over(BudgetCause::Segments, b.master));
            }
            if live || period.is_none() {
                duration = span(&segs).unwrap_or(duration);
            }
            let bytes = estimate(r.bandwidth.unwrap_or(0), secs(duration));
            let mut copied = false;
            for k in 0..count(&segs) {
                if ticker.tick() {
                    return Err(cancelled(mpd));
                }
                if let Some(r) = resource(&segs, k) {
                    let segment = matches!(r.kind, CopyKind::Segment);
                    copied |= add(&mut b, r)? && segment;
                }
            }
            // Ce qui reste sur le serveur, ou est refusé, ne prend pas de place.
            if copied && segs.kind() == AddressingKind::Base {
                let f = segs.base_url();
                // Sans `BaseURL` ni adressage, l'adresse est celle du MPD.
                if *f != base && web(f) && seen.insert(f.clone()) {
                    files.push((f.clone(), bytes));
                }
            } else if copied {
                estimate_bytes = estimate_bytes.saturating_add(bytes);
            }
        } else if chosen {
            // Adressage incalculable : dit à l'ouverture.
            let at = ma_dash::resolve_base(&model, rep, &base);
            b.missing(at, MissingReason::Refused);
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

    let rewrites = b.finish(cancel)?;
    let copied: Vec<RepRef> = reps.iter().filter(|r| r.chosen).map(|r| r.rep).collect();
    let mut kept = Kept::default();
    if let Some((_, text, _)) = rewrites.first() {
        kept = reread(text, &manifest, &served, &copied, cancel, mpd)?;
    }
    let mut items = std::mem::take(&mut b.items);
    items.retain(|i| {
        let refused = i.kind != CopyKind::Manifest && kept.refused.contains(&i.rel);
        if refused {
            b.missing(i.url.clone(), MissingReason::Refused);
        }
        !refused
    });
    Ok(CopyPlan {
        format: ManifestKind::Dash,
        items,
        rewrites,
        estimate_bytes,
        live,
        manifest,
        origin: mpd.clone(),
        missing: b.missing.list,
        missing_more: b.missing.more,
        variants: Vec::new(),
        reps,
        online: kept.online,
        xlinks: u32::try_from(model.xlinks.len()).unwrap_or(u32::MAX),
        raw: b.raw,
        at: live.then_some(now),
        replace: false,
    })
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

    /// Segments de `rep` : tous, ou ceux de la fenêtre d'un direct à `@duration`. `Err` :
    /// adressage incalculable.
    fn of(&self, sg: &mut Segmenter<'_>, rep: RepRef) -> Result<SegmentIter, ()> {
        let segs = sg.segments(rep).map_err(|_| ())?;
        Ok(match ma_dash::live_window(self.model, rep, self.now) {
            Some(w) if segs.kind() == AddressingKind::TemplateNumber => segs.window(&w.numbers),
            _ => segs,
        })
    }
}

/// Ressource d'une Representation.
struct Resource {
    url: Url,
    kind: CopyKind,
    ranged: bool,
}

/// Rangs de [`resource`] : l'init, puis le fichier entier ou chaque segment.
fn count(segs: &SegmentIter) -> u64 {
    let whole = segs.kind() == AddressingKind::Base;
    1 + if whole { 1 } else { segs.len() }
}

/// Ressource de rang `k` ; `None` : pas d'init. Une adresse qui ne se calcule pas a le schéma de
/// [`super::REFUSED_URI`] ou de [`ma_dash::INVALID_SCHEME`].
fn resource(segs: &SegmentIter, k: u64) -> Option<Resource> {
    let whole = segs.kind() == AddressingKind::Base;
    let Some(rank) = k.checked_sub(1) else {
        return segs.init().map(|(url, range)| Resource {
            url,
            kind: CopyKind::Init,
            ranged: whole || range.is_some(),
        });
    };
    let (url, ranged) = if whole {
        (segs.base_url().clone(), true)
    } else {
        segs.get(rank)
            .map_or_else(|| (refused_url(""), false), |s| (s.uri, s.range.is_some()))
    };
    Some(Resource {
        url,
        kind: CopyKind::Segment,
        ranged,
    })
}

/// Ajoute `r` au plan ; refusée : comptée absente ; à segment de chemin vide : laissée distante.
/// Rend vrai si elle a un nom local.
fn add(b: &mut Builder, r: Resource) -> Result<bool, CopyError> {
    let Resource { url, kind, ranged } = r;
    let Some(rel) = safe_rel(&url) else {
        if !remote_only(&url) {
            b.missing(url, MissingReason::Refused);
        }
        return Ok(false);
    };
    if !b.taken(&url, &rel, ranged) {
        b.push(CopyItem {
            url,
            rel,
            expected_len: None,
            kind,
            ranged,
        })?;
    }
    Ok(true)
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

/// Ce que désigne le MPD réécrit.
#[derive(Default)]
struct Kept {
    /// Representations choisies dont une adresse reste distante.
    online: u32,
    /// Noms locaux de ressources dont l'adresse est refusée partout.
    refused: HashSet<PathBuf>,
}

/// Relit le MPD réécrit `text`, rangé en `manifest`, et compare chaque ressource des Representations
/// `copied` à celle du MPD reçu (`served`).
fn reread(
    text: &str,
    manifest: &Path,
    served: &Segments<'_>,
    copied: &[RepRef],
    cancel: &AtomicBool,
    on: &Url,
) -> Result<Kept, CopyError> {
    let at = Path::new(PROBE_ROOT).join(manifest);
    let base = Url::from_file_path(at).map_err(|()| cancelled(on))?;
    let model = parsed(text, &base).map_err(|e| unreadable(on, &e))?;
    let written = Segments {
        model: &model,
        base: &base,
        now: served.now,
    };
    let (mut old, mut new) = (served.segmenter(), written.segmenter());
    let mut ticker = Ticker { n: 0, cancel };
    let mut kept = Kept::default();
    let mut local: HashSet<PathBuf> = HashSet::new();
    for &rep in copied {
        let Ok(segs) = served.of(&mut old, rep) else {
            continue;
        };
        let now = written.of(&mut new, rep).ok();
        let mut remote = false;
        for k in 0..count(&segs) {
            if ticker.tick() {
                return Err(cancelled(on));
            }
            let Some(was) = resource(&segs, k) else {
                continue;
            };
            let is = now.as_ref().and_then(|s| resource(s, k)).map(|r| r.url);
            if is.as_ref().is_some_and(web) {
                remote = true;
            } else if let Some(rel) = safe_rel(&was.url) {
                if is.is_some_and(|u| u.scheme() == "file") {
                    local.insert(rel);
                } else {
                    kept.refused.insert(rel);
                }
            }
        }
        kept.online += u32::from(remote);
    }
    kept.refused.retain(|r| !local.contains(r));
    Ok(kept)
}
