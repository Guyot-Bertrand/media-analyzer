//! Lecteur DASH ([`DashReader`]) : reconnaissance d'un MPD **par son contenu** (racine `MPD` de
//! l'espace DASH, `ma_dash::is_mpd`, quels que soient l'extension et le type servi), puis lecture
//! du MPD seul dans le modèle OTT commun ([`open_dash_manifest`]) : aucune requête de segment ni
//! de `sidx` à l'ouverture.
//!
//! - **Une seule lecture** : le MPD est lu une fois (corps plafonné à `MAX_TEXT_BYTES`, égal à
//!   `ma_dash::MAX_MPD_BYTES`) ; un MPD `type="dynamic"` n'est jamais relu (`DASH.LIVE.01`).
//! - **Redirection** : `BaseURL` et segments se résolvent contre l'URL finale ([`DashModel::location`]),
//!   l'emplacement montré reste celui qui a été demandé.
//! - **Règle d'origine** (Ruling 11 de M8a) : un MPD lu en HTTP(S) ne désigne que des ressources
//!   HTTP(S) ; une `BaseURL` (ou une redirection) vers `file://` ou un autre schéma est refusée
//!   ([`DashModel::confine`], `REFUSED_SCHEME`).
//! - **Variantes** : les Representations vidéo, dans l'ordre du document, toutes Period
//!   confondues ; **rendus** : les Representations audio ; texte, images : dans le modèle seul.
//! - **Constats** : ceux de la lecture, des contrôles et de l'adressage, traduits en messages de
//!   famille `Dash` (`OttManifest::messages`), situés dans le MPD.

mod model;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::{Message, Param};
use ma_dash::{Finding, MpdType, RepRef};
use ma_hls::RenditionKind;
use ma_io::{NetErrorKind, Source};
use ma_store::Store;

pub use model::{Container, DashModel};

use super::hls::{OttOnly, attach_local_copy, base_url, open_error, read_bytes, report};
use super::manifest::{OttFormat, OttManifest, OttMedia, OttRendition, OttVariant};
use super::{VariantRef, shown_url};
use crate::registry::{FormatKind, FormatReader, Input, Location, MediaFile, OpenError, Resolver};

/// Nom du lecteur DASH ([`FormatReader::name`]) et du format ([`FormatKind::Other`]).
pub const DASH_READER: &str = "dash";

/// Lecteur DASH (voir le module). En M8d, Tâche 6 : le manifeste seul ; l'ouverture d'une
/// Representation vient avec sa ressource virtuelle.
#[derive(Debug, Clone, Default)]
pub struct DashReader;

impl FormatReader for DashReader {
    fn name(&self) -> &'static str {
        DASH_READER
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        ma_dash::is_mpd(head).then_some(FormatKind::Other(DASH_READER))
    }

    fn open(
        &self,
        input: Input,
        kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        if kind != FormatKind::Other(DASH_READER) {
            return Err(OpenError::Unrecognized);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let manifest = read_mpd(
            &input.location,
            Some((&input.source, &input.head)),
            &input.resolver,
            &cancel,
        )?;
        report(&store, manifest.finding_messages());
        Ok(Box::new(OttOnly::new(
            store,
            OttMedia {
                manifest,
                variant: None,
                table: None,
            },
            cancel,
        )))
    }
}

/// Lit le MPD de `loc` (une requête, aucune de segment) dans le modèle OTT commun.
///
/// # Errors
/// Celles de l'ouverture du MPD (`NotFound`, `AccessDenied`, `Io`, dont `Net { Refused }` pour
/// une redirection hors HTTP(S)), [`OpenError::Dash`] si `ma_dash::parse` le refuse,
/// `Abandoned` si `cancel` est levé.
pub fn open_dash_manifest(
    loc: &Location,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> Result<Arc<OttManifest>, OpenError> {
    read_mpd(loc, None, resolver, cancel)
}

/// Variante ouverte d'office (`DASH.VAR.04`) : la première, quand chaque Period a exactement
/// une Representation vidéo et qu'aucune variante n'est en erreur.
pub(crate) fn auto_variant(m: &OttManifest) -> Option<VariantRef> {
    let d = m.dash()?;
    if d.variant_reps.is_empty() || m.variants.iter().any(|v| v.error.is_some()) {
        return None;
    }
    let one_each = (0..d.mpd.periods.len()).all(|pi| {
        d.variant_reps
            .iter()
            .filter(|r| r.period as usize == pi)
            .count()
            == 1
    });
    one_each.then_some(VariantRef::Variant(0))
}

fn read_mpd(
    loc: &Location,
    opened: Option<(&Source, &[u8])>,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> Result<Arc<OttManifest>, OpenError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(OpenError::Abandoned);
    }
    let requested = base_url(loc)?;
    let (bytes, location) = read_bytes(loc, &requested, opened, resolver).map_err(open_error)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(OpenError::Abandoned);
    }
    let text: Arc<str> = Arc::from(ma_dash::decode(&bytes).map_err(OpenError::Dash)?.as_ref());
    let (mpd, mut findings) = ma_dash::parse(&bytes, &location).map_err(OpenError::Dash)?;
    drop(bytes);
    findings.extend(ma_dash::check(&mpd, &location));
    let live = mpd.kind == MpdType::Dynamic;
    let encrypted = mpd.periods.iter().any(|p| {
        p.adaptation_sets.iter().any(|a| {
            !a.content_protection.is_empty()
                || a.representations
                    .iter()
                    .any(|r| !r.content_protection.is_empty())
        })
    });
    let model = DashModel::new(mpd, location, Arc::clone(&text));
    // Constats de l'adressage (`BaseURL` de rechange ou irrésoluble, segments bornés…) :
    // dédoublonnés par position, ceux des niveaux communs revenant pour chaque Representation.
    let key = |f: &Finding| (f.def.id, f.pos.line, f.pos.path.0.clone());
    let mut seen: HashSet<_> = findings.iter().map(key).collect();
    let mut summaries = HashMap::new();
    for &r in model
        .variant_reps
        .iter()
        .chain(&model.rendition_reps)
        .chain(&model.other_reps)
    {
        let s = summarize(&model, r);
        for f in &s.findings {
            if seen.insert(key(f)) {
                findings.push(f.clone());
            }
        }
        summaries.insert(r, s);
    }
    let variants: Vec<OttVariant> = model
        .variant_reps
        .iter()
        .enumerate()
        .map(|(i, &r)| {
            variant(
                &model,
                u32::try_from(i).unwrap_or(u32::MAX),
                r,
                &summaries[&r],
                live,
            )
        })
        .collect();
    let renditions: Vec<OttRendition> = model
        .rendition_reps
        .iter()
        .enumerate()
        .map(|(i, &r)| {
            rendition(
                &model,
                u32::try_from(i).unwrap_or(u32::MAX),
                r,
                &summaries[&r],
            )
        })
        .collect();
    let messages = findings.iter().map(|f| locate(&model, f)).collect();
    let (nv, nr) = (variants.len(), renditions.len());
    let mut manifest = OttManifest {
        location: loc.clone(),
        format: OttFormat::Dash,
        live,
        encrypted,
        variants,
        renditions,
        findings: Vec::new(),
        finding_playlists: Vec::new(),
        messages,
        dash: Some(Arc::new(model)),
        variant_playlists: vec![None; nv],
        rendition_playlists: vec![None; nr],
        media_only: false,
        budget_skipped: 0,
        independent_segments: false,
        variant_audio: vec![None; nv],
        texts: HashMap::from([("master".to_owned(), text)]),
        local_copy: None,
        originals: HashMap::new(),
        copy_root: None,
    };
    attach_local_copy(&mut manifest, loc, cancel)?;
    Ok(Arc::new(manifest))
}

/// Message d'un constat, situé dans le MPD, et dans sa variante ou son rendu quand le chemin
/// désigne une Representation.
fn locate(model: &DashModel, f: &Finding) -> Message {
    let m = f.to_message();
    let Some(r) = model.rep_of_path(&f.pos.path.0) else {
        return m;
    };
    if let Some(n) = model.variant_of(r) {
        m.param("variant", Param::UInt(u64::from(n)))
    } else if let Some(n) = model.rendition_of(r) {
        m.param("rendition", Param::UInt(u64::from(n)))
    } else {
        m
    }
}

/// Résumé des segments d'une Representation, calculé sans requête.
struct Summary {
    /// URI de son 1er segment (ou du fichier `SegmentBase`), règle d'origine appliquée, montrée.
    uri: String,
    segments: u32,
    /// Durée couverte, plus court et plus long segment (premier et dernier), en secondes.
    duration: f64,
    min: f64,
    max: f64,
    /// Adressage incalculable : la Representation ne s'ouvre pas.
    error: Option<NetErrorKind>,
    findings: Vec<Finding>,
}

#[allow(clippy::cast_precision_loss)] // durées en secondes, pour l'affichage
fn secs(ns: u64) -> f64 {
    ns as f64 / 1e9
}

fn summarize(model: &DashModel, rep: RepRef) -> Summary {
    match model.segments(rep) {
        Ok(it) => {
            let count = it.len();
            let first = it.get(0);
            let uri = first
                .as_ref()
                .map_or_else(|| model.base_url(rep), |s| model.confine(s.uri.clone()));
            let last = count.checked_sub(1).and_then(|l| it.get(l));
            let (duration, min, max) = match (first, last) {
                (Some(first), Some(last)) => {
                    let end = last.start.0.saturating_add(last.duration.0);
                    let (d0, d1) = (secs(first.duration.0), secs(last.duration.0));
                    (
                        secs(end.saturating_sub(first.start.0)),
                        d0.min(d1),
                        d0.max(d1),
                    )
                }
                _ => (0.0, 0.0, 0.0),
            };
            Summary {
                uri: shown_url(&uri),
                segments: u32::try_from(count).unwrap_or(u32::MAX),
                duration,
                min,
                max,
                error: None,
                findings: it.findings().to_vec(),
            }
        }
        Err(f) => Summary {
            uri: shown_url(&model.base_url(rep)),
            segments: 0,
            duration: 0.0,
            min: 0.0,
            max: 0.0,
            error: Some(NetErrorKind::Protocol),
            findings: vec![f],
        },
    }
}

fn variant(model: &DashModel, id: u32, r: RepRef, s: &Summary, live: bool) -> OttVariant {
    let rep = model.rep(r);
    OttVariant {
        id,
        uri: s.uri.clone(),
        bandwidth: rep.bandwidth,
        average_bandwidth: None,
        codecs: rep.codecs.clone(),
        resolution: rep.width.zip(rep.height),
        frame_rate: rep
            .frame_rate
            .filter(|(_, d)| *d != 0)
            .map(|(n, d)| f64::from(n) / f64::from(d)),
        segments: s.segments,
        duration: s.duration,
        listed: s.segments,
        listed_duration: s.duration,
        min_duration: s.min,
        max_duration: s.max,
        encryption: None,
        live,
        error: s.error.clone(),
    }
}

fn rendition(model: &DashModel, id: u32, r: RepRef, s: &Summary) -> OttRendition {
    let a = model.set(r);
    let rep = model.rep(r);
    OttRendition {
        id,
        kind: RenditionKind::Audio,
        group_id: a.id.map_or_else(|| r.set.to_string(), |n| n.to_string()),
        name: rep.id.clone().unwrap_or_else(|| r.rep.to_string()),
        language: a.lang.clone(),
        default: false,
        autoselect: false,
        uri: Some(s.uri.clone()),
    }
}
