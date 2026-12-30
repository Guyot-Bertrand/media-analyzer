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

mod control;
mod copied;
pub(crate) use copied::lacking;
mod events;
mod model;
mod reconstruct;
mod sidx;
mod variant;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::{Message, Param};
use ma_dash::{AdaptationSet, AddressingKind, Finding, MpdType, RepRef, Representation, Segmenter};
use ma_hls::RenditionKind;
use ma_io::{NetErrorKind, Source};
use ma_store::Store;
use url::Url;

pub use control::DashControl;
pub(crate) use events::InbandCheck;
pub use events::{dash_event_frame, presentation_shifts};
pub(crate) use model::rep_kind;
pub use model::{Container, DashModel, DashSegments};
pub use reconstruct::{DashClock, SystemClock, live_window, template_pattern};
pub use sidx::{
    DashIndexes, IndexFindings, IndexState, MAX_SESSION_INDEX_BYTES, MAX_SIDX_BYTES,
    MAX_SIDX_DEPTH, MAX_SIDX_FETCHES, SIDX_SEARCH_BYTES, SidxError, SidxIndex, SidxSegment,
    read_sidx_index,
};
pub(crate) use variant::open_representation;
pub use variant::{MatchRule, indexed_segments, representation_chain};

use super::copy::open::LocalCopy;
use super::hls::{OttOnly, attach_local_copy, base_url, final_url, open_error, read_bytes, report};
use super::manifest::{OttFormat, OttManifest, OttMedia, OttRendition, OttVariant};
use super::{KeyInfo, REFUSED_SCHEME, VariantRef, shown_url};
use crate::registry::{
    FormatKind, FormatReader, Input, Location, MediaFile, OpenError, ReadIf, Resolver,
};

/// URI montrées (1er segment de chaque Representation) gardées entières au plus, en tout
/// (S24) : au-delà, chacune est tronquée à [`SHOWN_URI_TRUNCATED_BYTES`] octets, et un constat
/// d'information `dash-shown-uris-truncated` (racine) les compte.
pub const MAX_SHOWN_URI_BYTES: usize = 4 << 20;

/// Longueur d'une URI montrée tronquée (suivie de « … »).
pub const SHOWN_URI_TRUNCATED_BYTES: usize = 64;

/// Nom du lecteur DASH ([`FormatReader::name`]) et du format ([`FormatKind::Other`]).
pub const DASH_READER: &str = "dash";

/// Lecteur DASH (voir le module) : le manifeste seul. Une Representation s'ouvre par
/// [`crate::Registry::open_variant`] (`open_representation`).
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
/// une Representation vidéo et qu'aucune variante n'est en erreur ; jamais absente de la copie
/// locale : le manifeste doit s'ouvrir.
pub(crate) fn auto_variant(m: &OttManifest) -> Option<VariantRef> {
    let d = m.dash()?;
    if m.first_absent || d.variant_reps.is_empty() || m.variants.iter().any(|v| v.error.is_some()) {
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
    let copy = resolver.local_copy();
    let (bytes, location) = match copy.and_then(|c| c.manifest(loc)) {
        // Copie : le MPD reçu, à son adresse ; jamais le MPD réécrit.
        Some(read) => read.map(|(bytes, _, last)| (bytes, last))?,
        None => read_bytes(loc, &base_url(loc)?, opened, resolver).map_err(open_error)?,
    };
    from_bytes(loc, bytes, location, copy, cancel)
}

/// Reconnaît un MPD au début `head` d'une ressource, pour [`Resolver::read_if`] : `Some(false)` dès
/// que ce ne peut être du XML (HLS, TS, MP4…) ou que les [`crate::PROBE_BYTES`] premiers octets n'ont pas
/// de racine `MPD` ; `None` tant que la racine n'est pas lue. Un XML plus court d'une autre racine reste
/// indécis : `ma_dash::is_mpd` juge ce qui a été lu.
#[must_use]
pub fn sniff_mpd(head: &[u8]) -> Option<bool> {
    if ma_dash::is_mpd(head) {
        return Some(true);
    }
    let wide = head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]);
    let text = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    let first = text.iter().find(|b| !b.is_ascii_whitespace());
    let xml = wide || first.is_none_or(|&b| b == b'<');
    (!xml || head.len() >= crate::PROBE_BYTES).then_some(false)
}

/// Modèle d'un MPD déjà lu en entier depuis `loc` ([`Resolver::read_if`] et [`sniff_mpd`]) : aucune
/// requête (`DASH.LIVE.01`). Une copie locale ouverte par sa table se lit par
/// [`open_dash_manifest`].
///
/// # Errors
/// Celles de [`open_dash_manifest`] qui ne tiennent pas à la lecture.
pub fn open_dash_manifest_bytes(
    loc: &Location,
    read: ReadIf,
    cancel: &AtomicBool,
) -> Result<Arc<OttManifest>, OpenError> {
    let base = final_url(read.location, &base_url(loc)?).map_err(open_error)?;
    from_bytes(loc, read.bytes, base, None, cancel)
}

/// Octets d'un MPD et son emplacement après redirection, dans le modèle OTT commun.
fn from_bytes(
    loc: &Location,
    bytes: Vec<u8>,
    location: Url,
    copy: Option<&Arc<LocalCopy>>,
    cancel: &AtomicBool,
) -> Result<Arc<OttManifest>, OpenError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(OpenError::Abandoned);
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > ma_dash::MAX_MPD_BYTES {
        return Err(OpenError::Dash(ma_dash::DashError::TooLarge {
            limit: "MAX_MPD_BYTES",
        }));
    }
    // Un seul décodage : le texte gardé pour la vue Manifeste est celui que lit `parse_str`.
    let text: Arc<str> = Arc::from(ma_dash::decode(&bytes).map_err(OpenError::Dash)?.as_ref());
    drop(bytes);
    let (mpd, mut findings) = ma_dash::parse_str(&text, &location).map_err(OpenError::Dash)?;
    if cancel.load(Ordering::SeqCst) {
        return Err(OpenError::Abandoned);
    }
    // Contrôles annulables entre deux Representations.
    let (checked, _) =
        ma_dash::check_cancellable(&mpd, &location, &mut || cancel.load(Ordering::SeqCst))
            .ok_or(OpenError::Abandoned)?;
    findings.extend(checked);
    // Constats des `BaseURL` : une fois par élément porteur, bornés (S21-1).
    findings.extend(
        ma_dash::base_url_findings_cancellable(&mpd, &location, &mut || {
            cancel.load(Ordering::SeqCst)
        })
        .ok_or(OpenError::Abandoned)?,
    );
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
    let summaries = addressing(&model, &mut findings, cancel)?;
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
        copy: None,
        first_absent: false,
    };
    attach_local_copy(&mut manifest, loc, copy, cancel)?;
    if auto_variant(&manifest).is_some()
        && let Some(m) = &manifest.dash
        && let Some(&first) = m.variant_reps.first()
    {
        manifest.first_absent =
            copied::not_copied(&manifest, m, first, cancel).ok_or(OpenError::Abandoned)?;
    }
    Ok(Arc::new(manifest))
}

/// Résumé des segments de chaque Representation. Ses constats d'adressage (segments bornés,
/// adressage incalculable) sont sortis du calcul, dédoublonnés contre ceux des contrôles (même
/// position) et bornés par message (S21-1) ; `cancel` est vu entre deux Representations.
fn addressing(
    model: &DashModel,
    findings: &mut Vec<Finding>,
    cancel: &AtomicBool,
) -> Result<HashMap<RepRef, Summary>, OpenError> {
    // Constats de l'adressage de chaque Representation (segments bornés, adressage
    // incalculable) : sortis du calcul, dédoublonnés contre ceux des contrôles (même position),
    // au plus `MAX_FINDINGS_PER_MESSAGE` par message (S21-1).
    let key = |f: &Finding| (f.def.id, f.pos.line, f.pos.path.0.clone());
    let mut seen: HashSet<_> = findings.iter().map(key).collect();
    let mut capped = Capped::default();
    let mut summaries = HashMap::new();
    let mut shown = ShownBudget::default();
    // Déclarations héritées lues une fois pour toutes les Representations.
    let mut sg = model.segmenter();
    for &r in model
        .variant_reps
        .iter()
        .chain(&model.rendition_reps)
        .chain(&model.other_reps)
    {
        if cancel.load(Ordering::SeqCst) {
            return Err(OpenError::Abandoned);
        }
        let (mut s, found) = summarize(model, &mut sg, r);
        s.uri = shown.take(s.uri);
        for f in found {
            if seen.insert(key(&f)) {
                capped.push(f, findings);
            }
        }
        summaries.insert(r, s);
    }
    drop(seen);
    // `SegmentURL` fautives au-delà de la borne du calcul (Ruling 17) : comptées avec les autres.
    capped.omit(
        ma_dash::messages::DASH_MALFORMED_ATTRIBUTE.id,
        sg.omitted_urls(),
    );
    capped.finish(&model.mpd.pos, findings);
    shown.finish(&model.mpd.pos, findings);
    Ok(summaries)
}

/// Borne totale des URI montrées ([`MAX_SHOWN_URI_BYTES`], S24) : une base de près de 16 Kio
/// héritée par chaque Representation ne doit pas multiplier la mémoire gardée.
#[derive(Default)]
struct ShownBudget {
    used: usize,
    truncated: u64,
}

impl ShownBudget {
    /// `uri` entière tant que la borne n'est pas atteinte, tronquée ensuite (« … »).
    fn take(&mut self, uri: String) -> String {
        if self.used.saturating_add(uri.len()) <= MAX_SHOWN_URI_BYTES {
            self.used += uri.len();
            return uri;
        }
        if uri.len() <= SHOWN_URI_TRUNCATED_BYTES {
            return uri;
        }
        self.truncated += 1;
        let mut end = SHOWN_URI_TRUNCATED_BYTES;
        while !uri.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &uri[..end])
    }

    /// Un `dash-shown-uris-truncated` (situé sur la racine `root`) si une URI a été tronquée.
    fn finish(self, root: &ma_dash::Pos, out: &mut Vec<Finding>) {
        if self.truncated == 0 {
            return;
        }
        let def = &ma_dash::messages::DASH_SHOWN_URIS_TRUNCATED;
        out.push(Finding {
            pos: ma_dash::Pos {
                line: root.line,
                end_line: root.end_line,
                start: root.start,
                path: ma_dash::ElementPath("MPD".to_owned()),
            },
            def,
            severity: ma_core::Severity::Info,
            sub_family: ma_dash::messages::sub_family(def),
            params: vec![
                ("truncated", Param::UInt(self.truncated)),
                (
                    "limit",
                    Param::UInt(u64::try_from(MAX_SHOWN_URI_BYTES).unwrap_or(u64::MAX)),
                ),
            ],
        });
    }
}

/// Borne par message des constats d'adressage (comme `ma_dash` le fait pour les siens).
#[derive(Default)]
struct Capped {
    counts: HashMap<&'static str, usize>,
    /// Constats écartés, par message.
    omitted: HashMap<&'static str, u64>,
}

impl Capped {
    fn push(&mut self, f: Finding, out: &mut Vec<Finding>) {
        if self.admit(f.def.id) {
            out.push(f);
        }
    }

    /// Compte un constat `id` ; `false` s'il est à écarter.
    fn admit(&mut self, id: &'static str) -> bool {
        let n = self.counts.entry(id).or_insert(0);
        *n += 1;
        let kept = *n <= ma_dash::MAX_FINDINGS_PER_MESSAGE;
        if !kept {
            *self.omitted.entry(id).or_insert(0) += 1;
        }
        kept
    }

    /// `n` constats `id` déjà écartés à la source.
    fn omit(&mut self, id: &'static str, n: u64) {
        if n > 0 {
            *self.omitted.entry(id).or_insert(0) += n;
        }
    }

    /// Un `dash-findings-capped` (situé sur la racine `root`) par message borné.
    fn finish(self, root: &ma_dash::Pos, out: &mut Vec<Finding>) {
        let mut over: Vec<_> = self.omitted.into_iter().collect();
        over.sort_unstable();
        for (id, n) in over {
            let def = &ma_dash::messages::DASH_FINDINGS_CAPPED;
            out.push(Finding {
                pos: ma_dash::Pos {
                    line: root.line,
                    end_line: root.end_line,
                    start: root.start,
                    path: ma_dash::ElementPath("MPD".to_owned()),
                },
                def,
                severity: ma_core::Severity::Info,
                sub_family: ma_dash::messages::sub_family(def),
                params: vec![
                    ("message", Param::Text(id.to_owned())),
                    ("omitted", Param::UInt(n)),
                ],
            });
        }
    }
}

/// Message d'un constat, situé dans le MPD, et dans sa variante ou son rendu quand le chemin
/// désigne une Representation.
fn locate(model: &DashModel, f: &Finding) -> Message {
    match model.rep_of_path(&f.pos.path.0) {
        Some(r) => situate(model, r, f),
        None => f.to_message(),
    }
}

/// Message d'un constat de la Representation `r`, dans sa variante ou son rendu même si le constat
/// est situé sur une déclaration héritée.
fn situate(model: &DashModel, r: RepRef, f: &Finding) -> Message {
    let m = f.to_message();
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
    /// Adressage incalculable (`Protocol`), ou 1er segment ou init refusés par la règle
    /// d'origine (`Refused`) : la Representation ne s'ouvre pas.
    error: Option<NetErrorKind>,
}

#[allow(clippy::cast_precision_loss)] // durées en secondes, pour l'affichage
fn secs(ns: u64) -> f64 {
    ns as f64 / 1e9
}

/// Résumé des segments d'une Representation et constats de leur calcul (sortis, sans copie).
fn summarize(model: &DashModel, sg: &mut Segmenter<'_>, rep: RepRef) -> (Summary, Vec<Finding>) {
    let refused = |u: &Url| (u.scheme() == REFUSED_SCHEME).then_some(NetErrorKind::Refused);
    match model.segments_in(sg, rep) {
        Ok(it) => {
            let count = it.len();
            let first = it.get(0);
            // `SegmentURL` fautif (Ruling 17) : déjà signalé, sa ligne manquera ; la
            // Representation ne reste en erreur que s'il est seul.
            let invalid = first.as_ref().is_some_and(|s| s.invalid);
            // Des segments sans 1er URI calculable (URL jointe trop longue) ne s'ouvrent pas.
            let unreachable = count > 0 && first.is_none() && it.kind() != AddressingKind::Base;
            let uri = first
                .as_ref()
                .map_or_else(|| model.base_url(rep), |s| s.uri.clone());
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
            // État d'après les vraies URI (1er segment et init), jamais la base seule.
            let error = refused(&uri)
                .or_else(|| (invalid && count == 1).then_some(NetErrorKind::Protocol))
                .or_else(|| {
                    // Init refusé, ou de plage inutilisable : aucun segment lisible.
                    let (u, _) = it.init()?;
                    let bad = u.scheme() == ma_dash::INVALID_SCHEME;
                    refused(&u).or_else(|| bad.then_some(NetErrorKind::Protocol))
                })
                .or_else(|| unreachable.then_some(NetErrorKind::Protocol));
            let summary = Summary {
                uri: shown_url(&uri),
                segments: u32::try_from(count).unwrap_or(u32::MAX),
                duration,
                min,
                max,
                error,
            };
            let anchor = it.anchor();
            let mut found = it.take_findings();
            // Jamais sans constat : `ma_dash` refuse déjà toute adresse dont la jonction échoue
            // (modèle, `SegmentList`) ; ce repli reste signalé s'il se produisait.
            if unreachable {
                found.push(Finding {
                    pos: anchor,
                    def: &ma_dash::messages::DASH_MALFORMED_ATTRIBUTE,
                    severity: ma_core::Severity::Error,
                    sub_family: ma_dash::messages::sub_family(
                        &ma_dash::messages::DASH_MALFORMED_ATTRIBUTE,
                    ),
                    params: vec![
                        ("attribute", Param::Text("media".to_owned())),
                        ("value", Param::Text(String::new())),
                        ("reason", Param::Text("syntax".to_owned())),
                    ],
                });
            }
            (summary, found)
        }
        Err(f) => {
            // Adressage incalculable : seule la base est connue.
            let base = model.base_url(rep);
            (
                Summary {
                    uri: shown_url(&base),
                    segments: 0,
                    duration: 0.0,
                    min: 0.0,
                    max: 0.0,
                    error: refused(&base).or(Some(NetErrorKind::Protocol)),
                },
                vec![f],
            )
        }
    }
}

/// Texte d'un `ContentProtection` gardé dans une variante au plus, en caractères.
const MAX_PROTECTION_CHARS: usize = 64;

/// Chiffrement déclaré d'une Representation (`ContentProtection` de la Representation, sinon de
/// son `AdaptationSet`), dans la forme commune [`KeyInfo`] : `method` = schéma de protection
/// commune (`cenc`, `cbcs`…, sinon l'URI du premier schéma déclaré), `keyformat` = `urn:uuid:` du
/// premier système DRM. MPD : ni URI de clé, ni vecteur ; `default_KID` n'a pas de place dans
/// cette forme (constat `dash-protected`).
fn encryption(a: &AdaptationSet, r: &Representation) -> Option<KeyInfo> {
    let all = || r.content_protection.iter().chain(&a.content_protection);
    let first = all().next()?;
    let method = all()
        .find(|c| {
            c.scheme
                .trim()
                .eq_ignore_ascii_case("urn:mpeg:dash:mp4protection:2011")
        })
        .and_then(|c| c.value.as_deref())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| first.scheme.trim());
    let keyformat = all()
        .find_map(|c| c.system_id)
        .map(|id| format!("urn:uuid:{}", ma_dash::hex_uuid(&id)));
    Some(KeyInfo {
        method: method.chars().take(MAX_PROTECTION_CHARS).collect(),
        uri: None,
        iv: None,
        keyformat,
    })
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
        encryption: encryption(model.set(r), rep),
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
        error: None,
    }
}
