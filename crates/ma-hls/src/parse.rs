//! Lecture tolérante d'une playlist : un seul passage sur les lignes, puis les règles qui
//! demandent toute la playlist (version, durée cible, groupes, coupures).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ma_core::{MsgDef, Param, Severity};
use url::Url;

use crate::attr::{self, Attr};
use crate::messages as msg;
use crate::model::{
    ByteRange, Cue, CueKind, DateRange, Key, KeyMethod, MapRef, MasterPlaylist, MediaPlaylist,
    MediaSegment, Playlist, PlaylistType, Rendition, RenditionKind, Uri, Variant,
};
use crate::{
    Finding, HlsError, MAX_FINDINGS_PER_MESSAGE, MAX_KEY_ATTRIBUTE_BYTES, MAX_PARAM_CHARS,
    MAX_SEGMENTS_PER_PLAYLIST, MAX_URI_BYTES, MAX_VARIANTS_PER_PLAYLIST,
};

/// Balises reconnues mais pas modélisées (RFC 8216 et sa révision) : ni constat ni effet.
const IGNORED_TAGS: [&str; 13] = [
    "EXTM3U",
    "EXT-X-START",
    "EXT-X-ALLOW-CACHE",
    "EXT-X-DEFINE",
    "EXT-X-SESSION-DATA",
    "EXT-X-CONTENT-STEERING",
    "EXT-X-BITRATE",
    "EXT-X-PART",
    "EXT-X-PART-INF",
    "EXT-X-SERVER-CONTROL",
    "EXT-X-PRELOAD-HINT",
    "EXT-X-RENDITION-REPORT",
    "EXT-X-SKIP",
];

/// Attributs de `EXT-X-STREAM-INF` interdits dans `EXT-X-I-FRAME-STREAM-INF`.
const IFRAME_EXCLUDED: [&str; 4] = ["FRAME-RATE", "AUDIO", "SUBTITLES", "CLOSED-CAPTIONS"];

/// Balises propres à une playlist maître.
const MASTER_TAGS: [&str; 6] = [
    "EXT-X-STREAM-INF",
    "EXT-X-I-FRAME-STREAM-INF",
    "EXT-X-MEDIA",
    "EXT-X-SESSION-KEY",
    "EXT-X-SESSION-DATA",
    "EXT-X-CONTENT-STEERING",
];

/// Balises propres à une playlist média.
const MEDIA_TAGS: [&str; 21] = [
    "EXTINF",
    "EXT-X-TARGETDURATION",
    "EXT-X-MEDIA-SEQUENCE",
    "EXT-X-DISCONTINUITY-SEQUENCE",
    "EXT-X-BYTERANGE",
    "EXT-X-DISCONTINUITY",
    "EXT-X-KEY",
    "EXT-X-MAP",
    "EXT-X-PROGRAM-DATE-TIME",
    "EXT-X-DATERANGE",
    "EXT-X-ENDLIST",
    "EXT-X-PLAYLIST-TYPE",
    "EXT-X-I-FRAMES-ONLY",
    "EXT-X-GAP",
    "EXT-X-BITRATE",
    "EXT-X-PART",
    "EXT-X-PART-INF",
    "EXT-X-SKIP",
    "EXT-X-CUE-OUT",
    "EXT-X-CUE-OUT-CONT",
    "EXT-X-CUE-IN",
];

/// Méthode gardée pour un `METHOD` inconnu de plus de [`MAX_KEY_ATTRIBUTE_BYTES`] octets.
const UNKNOWN_METHOD: &str = "unknown";

/// `KEYFORMAT` des DRM reconnus (comparés sans tenir compte de la casse).
const DRMS: [(&str, &str); 3] = [
    ("com.apple.streamingkeydelivery", "FairPlay"),
    ("urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed", "Widevine"),
    ("com.microsoft.playready", "PlayReady"),
];

/// Valeur d'un paramètre texte absent.
const NONE: &str = "none";

/// Paramètre texte tiré du manifeste, tel qu'écrit (identifiants d'URL compris : l'outil sert
/// au diagnostic, décision du porteur du 2026-12-22), tronqué à [`MAX_PARAM_CHARS`] caractères.
fn text(s: &str) -> Param {
    match s.char_indices().nth(MAX_PARAM_CHARS) {
        Some((cut, _)) => Param::Text(format!("{}…", &s[..cut])),
        None => Param::Text(s.to_owned()),
    }
}

/// Constats, plafonnés à [`MAX_FINDINGS_PER_MESSAGE`] par message.
#[derive(Default)]
struct Sink {
    list: Vec<Finding>,
    /// Par message : constats gardés, constats écartés.
    counts: HashMap<&'static str, (usize, u64)>,
}

impl Sink {
    fn push(
        &mut self,
        line: u32,
        def: &'static MsgDef,
        severity: Severity,
        params: Vec<(&'static str, Param)>,
    ) {
        debug_assert_eq!(
            params.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            def.params,
            "{}",
            def.id
        );
        let c = self.counts.entry(def.id).or_default();
        if c.0 >= MAX_FINDINGS_PER_MESSAGE {
            c.1 += 1;
            return;
        }
        c.0 += 1;
        self.list.push(Finding {
            line,
            def,
            severity,
            params,
        });
    }

    fn malformed(&mut self, line: u32, tag: &str, attribute: &str, value: &str) {
        self.push(
            line,
            &msg::HLS_MALFORMED_ATTRIBUTE,
            Severity::Error,
            vec![
                ("tag", text(tag)),
                ("attribute", text(attribute)),
                ("value", text(value)),
            ],
        );
    }

    fn missing(&mut self, line: u32, tag: &str, attribute: &str) {
        self.push(
            line,
            &msg::HLS_MISSING_ATTRIBUTE,
            Severity::Error,
            vec![("tag", text(tag)), ("attribute", text(attribute))],
        );
    }

    /// Constats triés par ligne, puis ceux du plafond.
    fn finish(mut self) -> Vec<Finding> {
        self.list.sort_by_key(|f| f.line);
        let mut capped: Vec<(&'static str, u64)> = self
            .counts
            .iter()
            .filter(|(_, c)| c.1 > 0)
            .map(|(id, c)| (*id, c.1))
            .collect();
        capped.sort_unstable();
        for (id, omitted) in capped {
            self.list.push(Finding {
                line: 0,
                def: &msg::HLS_FINDINGS_CAPPED,
                severity: Severity::Info,
                params: vec![
                    ("message", Param::Text(id.to_owned())),
                    ("omitted", Param::UInt(omitted)),
                ],
            });
        }
        self.list
    }
}

/// Attributs d'une balise : lecture typée, chaque valeur fautive signalée à la ligne.
struct Attrs<'a> {
    tag: &'a str,
    line: u32,
    list: Vec<Attr<'a>>,
}

impl<'a> Attrs<'a> {
    fn read(tag: &'a str, line: u32, value: Option<&'a str>, sink: &mut Sink) -> Attrs<'a> {
        let (mut list, errors) = attr::parse_list(value.unwrap_or(""));
        for e in errors {
            sink.malformed(line, tag, e.name, e.value);
        }
        // Nom répété (RFC 8216 §4.2 : au plus une fois) : signalé, la première valeur compte.
        let mut seen = HashSet::new();
        list.retain(|a| {
            let first = seen.insert(a.name);
            if !first {
                sink.malformed(line, tag, a.name, a.value);
            }
            first
        });
        Attrs { tag, line, list }
    }

    fn raw(&self, name: &str) -> Option<&Attr<'a>> {
        self.list.iter().find(|a| a.name == name)
    }

    fn has(&self, name: &str) -> bool {
        self.raw(name).is_some()
    }

    /// Valeur typée : `None` si absente ; fautive (mauvais type, guillemets attendus ou non) :
    /// signalée et `None`.
    fn typed<T>(
        &self,
        name: &str,
        quoted: bool,
        sink: &mut Sink,
        conv: impl FnOnce(&'a str) -> Option<T>,
    ) -> Option<T> {
        let a = self.raw(name)?;
        let v = if a.quoted == quoted {
            conv(a.value)
        } else {
            None
        };
        if v.is_none() {
            let shown = if a.quoted {
                format!("\"{}\"", a.value)
            } else {
                a.value.to_owned()
            };
            sink.malformed(self.line, self.tag, name, &shown);
        }
        v
    }

    fn string(&self, name: &str, sink: &mut Sink) -> Option<&'a str> {
        self.typed(name, true, sink, Some)
    }

    fn int(&self, name: &str, sink: &mut Sink) -> Option<u64> {
        self.typed(name, false, sink, attr::dec_int)
    }

    fn float(&self, name: &str, signed: bool, sink: &mut Sink) -> Option<f64> {
        self.typed(name, false, sink, |v| attr::dec_float(v, signed))
    }

    fn flag(&self, name: &str, sink: &mut Sink) -> bool {
        self.typed(name, false, sink, attr::yes_no).unwrap_or(false)
    }

    fn enumerated(&self, name: &str, sink: &mut Sink) -> Option<&'a str> {
        self.typed(name, false, sink, |v| Some(v).filter(|v| !v.is_empty()))
    }

    fn hex(&self, name: &str, sink: &mut Sink) -> Option<Vec<u8>> {
        self.typed(name, false, sink, attr::hex)
    }
}

/// Variante en attente de sa ligne d'URI.
struct PendingVariant {
    line: u32,
    v: Variant,
}

/// Liste pleine : éléments écartés au-delà de son plafond.
struct Overflow {
    kind: &'static str,
    limit: usize,
    /// Ligne du premier élément écarté.
    line: u32,
    omitted: u64,
}

/// Fonction soumise à une version minimale (RFC 8216 §7) : première ligne d'emploi.
struct Need {
    feature: &'static str,
    min: u8,
    line: u32,
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // états indépendants de la lecture, pas un automate
struct Reader<'a> {
    sink: Sink,
    header: u32,
    version: Option<u8>,
    independent_segments: bool,
    first_master: Option<u32>,
    first_media: Option<u32>,
    needs: Vec<Need>,
    /// Ligne du premier `EXT-X-MAP` (seuil de version fixé à la fin : I-frames ou non).
    map_line: Option<u32>,
    iframes_only: bool,
    encrypted_seen: HashSet<(String, Option<String>)>,
    // Maître.
    variants: Vec<Variant>,
    iframe_variants: Vec<Variant>,
    renditions: Vec<Rendition>,
    session_keys: Vec<Key>,
    pending_variant: Option<PendingVariant>,
    // Média.
    target_duration: Option<u32>,
    media_sequence: u64,
    discontinuity_sequence: u64,
    playlist_type: Option<PlaylistType>,
    endlist: bool,
    segments: Vec<MediaSegment>,
    /// `EXTINF` telle qu'écrite, par segment (constat de durée cible).
    extinf_raw: Vec<&'a str>,
    dateranges: Vec<DateRange>,
    cues: Vec<Cue>,
    open_cue_out: Option<u32>,
    pending_extinf: Option<(u32, f64, &'a str)>,
    pending_range: Option<(u64, Option<u64>, &'a str, u32)>,
    pending_discontinuity: bool,
    /// `EXT-X-GAP` du segment suivant (sa ligne).
    pending_gap: Option<u32>,
    /// Ligne du 1er segment déclaré absent, et leur nombre.
    gaps: Option<(u32, u64)>,
    /// Rang du prochain segment, segments écartés compris.
    rank: u64,
    pending_pdt: Option<String>,
    /// Clé et section d'initialisation en vigueur, partagées par les segments (une copie par
    /// balise, pas par segment).
    current_key: Option<Arc<Key>>,
    current_map: Option<Arc<MapRef>>,
    last_range_end: Option<(Url, u64)>,
    overflow: Vec<Overflow>,
}

fn line_no(index: usize) -> u32 {
    u32::try_from(index + 1).unwrap_or(u32::MAX)
}

/// Lit une playlist HLS. `base` : son emplacement (fichier ou URL), contre lequel les URI sont
/// résolues (RFC 3986). Lecture tolérante : CRLF, BOM, espaces, lignes vides, commentaires et
/// balises inconnues ne l'arrêtent pas ; les fautes deviennent des [`Finding`], triés par ligne.
///
/// # Errors
/// [`HlsError::NotHls`] si la première ligne non vide n'est pas `#EXTM3U`.
pub fn parse(text: &str, base: &Url) -> Result<(Playlist, Vec<Finding>), HlsError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text
        .split('\n')
        .enumerate()
        .map(|(i, l)| (line_no(i), l.trim()));
    let header = loop {
        match lines.next() {
            Some((_, "")) => {}
            Some((n, "#EXTM3U")) => break n,
            None | Some(_) => return Err(HlsError::NotHls),
        }
    };
    let base = &Arc::new(base.clone());
    let mut r = Reader {
        header,
        ..Reader::default()
    };
    for (n, line) in lines {
        if line.is_empty() {
            continue;
        }
        if let Some(tag) = line.strip_prefix('#') {
            if tag.starts_with("EXT") {
                let (name, value) = match tag.split_once(':') {
                    Some((name, value)) => (name, Some(value)),
                    None => (tag, None),
                };
                r.tag(n, name, value, base);
            }
            // Autre ligne commençant par `#` : commentaire.
        } else {
            r.uri_line(n, line, base);
        }
    }
    Ok(r.finish())
}

impl<'a> Reader<'a> {
    /// URI vérifiée et gardée telle qu'écrite ([`Reader::check`]).
    fn resolve(&mut self, line: u32, uri: &str, base: &Arc<Url>) -> Option<Uri> {
        self.check(line, uri, base).map(|_| Uri::new(uri, base))
    }

    /// Balise de coupure de la ligne `n` ; au plus [`MAX_SEGMENTS_PER_PLAYLIST`] (comme les
    /// `EXT-X-DATERANGE`), au-delà `hls-too-many-entries` (`cues`).
    fn push_cue(&mut self, n: u32, kind: CueKind) {
        if !self.full("cues", self.cues.len(), MAX_SEGMENTS_PER_PLAYLIST, n) {
            let segment = self.segment_index();
            self.cues.push(Cue {
                line: n,
                kind,
                segment,
            });
        }
    }

    /// Liste pleine (`len` ≥ `limit`) : l'élément de la ligne `line` est écarté et compté.
    fn full(&mut self, kind: &'static str, len: usize, limit: usize, line: u32) -> bool {
        if len < limit {
            return false;
        }
        match self.overflow.iter_mut().find(|o| o.kind == kind) {
            Some(o) => o.omitted += 1,
            None => self.overflow.push(Overflow {
                kind,
                limit,
                line,
                omitted: 1,
            }),
        }
        true
    }

    /// URI résolue contre `base` ; illisible ou de plus de [`MAX_URI_BYTES`] octets (avant ou
    /// après résolution) : signalée, `None`. Le résultat n'est pas gardé dans le modèle.
    fn check(&mut self, line: u32, uri: &str, base: &Url) -> Option<Url> {
        let resolved = (uri.len() <= MAX_URI_BYTES)
            .then(|| base.join(uri).ok())
            .flatten()
            .filter(|u| u.as_str().len() <= MAX_URI_BYTES);
        if resolved.is_some() {
            resolved
        } else {
            self.sink.push(
                line,
                &msg::HLS_INVALID_URI,
                Severity::Error,
                vec![("value", text(uri))],
            );
            None
        }
    }

    fn need(&mut self, feature: &'static str, min: u8, line: u32) {
        if !self.needs.iter().any(|n| n.feature == feature) {
            self.needs.push(Need { feature, min, line });
        }
    }

    fn segment_index(&self) -> u32 {
        u32::try_from(self.segments.len()).unwrap_or(u32::MAX)
    }

    #[allow(clippy::too_many_lines)]
    fn tag(&mut self, n: u32, name: &'a str, value: Option<&'a str>, base: &Arc<Url>) {
        if MASTER_TAGS.contains(&name) {
            self.first_master.get_or_insert(n);
        }
        if MEDIA_TAGS.contains(&name) {
            self.first_media.get_or_insert(n);
        }
        let v = value.unwrap_or("").trim();
        match name {
            "EXT-X-VERSION" => match attr::dec_int(v).and_then(|x| u8::try_from(x).ok()) {
                Some(x) => self.version = Some(x),
                None => self.sink.malformed(n, name, "VERSION", v),
            },
            "EXT-X-INDEPENDENT-SEGMENTS" => self.independent_segments = true,
            "EXT-X-STREAM-INF" => self.stream_inf(n, name, value, base),
            "EXT-X-I-FRAME-STREAM-INF" => self.iframe_stream_inf(n, name, value, base),
            "EXT-X-MEDIA" => self.media(n, name, value, base),
            "EXT-X-SESSION-KEY" => {
                if let Some(k) = self.key(n, name, value, base)
                    && !self.full(
                        "session-keys",
                        self.session_keys.len(),
                        MAX_VARIANTS_PER_PLAYLIST,
                        n,
                    )
                {
                    self.session_keys.push(k);
                }
            }
            "EXT-X-TARGETDURATION" => match attr::dec_int(v).and_then(|x| u32::try_from(x).ok()) {
                Some(x) => self.target_duration = Some(x),
                None => self.sink.malformed(n, name, "TARGETDURATION", v),
            },
            "EXT-X-MEDIA-SEQUENCE" => match attr::dec_int(v) {
                Some(x) => self.media_sequence = x,
                None => self.sink.malformed(n, name, "MEDIA-SEQUENCE", v),
            },
            "EXT-X-DISCONTINUITY-SEQUENCE" => match attr::dec_int(v) {
                Some(x) => self.discontinuity_sequence = x,
                None => self.sink.malformed(n, name, "DISCONTINUITY-SEQUENCE", v),
            },
            "EXT-X-PLAYLIST-TYPE" => match v {
                "VOD" => self.playlist_type = Some(PlaylistType::Vod),
                "EVENT" => self.playlist_type = Some(PlaylistType::Event),
                _ => self.sink.malformed(n, name, "PLAYLIST-TYPE", v),
            },
            "EXT-X-ENDLIST" => self.endlist = true,
            "EXT-X-I-FRAMES-ONLY" => {
                self.iframes_only = true;
                self.need("EXT-X-I-FRAMES-ONLY", 4, n);
            }
            "EXTINF" => {
                let raw = v.split_once(',').map_or(v, |(d, _)| d).trim();
                if raw.contains('.') {
                    self.need("EXTINF", 3, n);
                }
                let d = attr::dec_float(raw, false).unwrap_or_else(|| {
                    self.sink.malformed(n, name, "duration", raw);
                    0.0
                });
                self.pending_extinf = Some((n, d, raw));
            }
            "EXT-X-BYTERANGE" => {
                self.need("EXT-X-BYTERANGE", 4, n);
                match attr::byterange(v) {
                    Some((len, off)) => self.pending_range = Some((len, off, v, n)),
                    None => self.sink.malformed(n, name, "BYTERANGE", v),
                }
            }
            "EXT-X-DISCONTINUITY" => self.pending_discontinuity = true,
            // Révision de la RFC 8216 (§4.4.4.7) : vaut pour le segment suivant seulement.
            "EXT-X-GAP" => self.pending_gap = Some(n),
            "EXT-X-PROGRAM-DATE-TIME" => {
                if attr::date_seconds(v).is_none() {
                    self.sink.malformed(n, name, "PROGRAM-DATE-TIME", v);
                }
                self.pending_pdt = Some(v.to_owned());
            }
            "EXT-X-KEY" => {
                let k = self.key(n, name, value, base);
                // Clé illisible (sans METHOD) : signalée, la clé précédente reste en vigueur.
                if let Some(k) = k {
                    self.current_key = (k.method != KeyMethod::None).then(|| Arc::new(k));
                }
            }
            "EXT-X-MAP" => self.map(n, name, value, base),
            "EXT-X-DATERANGE" => self.daterange(n, name, value),
            "EXT-X-CUE-OUT" => {
                let duration = if v.is_empty() {
                    None
                } else if let Some(d) = attr::dec_float(v, false) {
                    Some(d)
                } else {
                    Attrs::read(name, n, value, &mut self.sink).float(
                        "DURATION",
                        false,
                        &mut self.sink,
                    )
                };
                if let Some(open) = self.open_cue_out.replace(n) {
                    self.cue_unmatched(open, "cue", NONE);
                }
                self.push_cue(n, CueKind::Out { duration });
            }
            "EXT-X-CUE-OUT-CONT" => self.push_cue(n, CueKind::OutCont),
            "EXT-X-CUE-IN" => {
                self.open_cue_out = None;
                self.push_cue(n, CueKind::In);
            }
            _ if IGNORED_TAGS.contains(&name) => {}
            _ => self.sink.push(
                n,
                &msg::HLS_UNKNOWN_TAG,
                Severity::Info,
                vec![("tag", text(name))],
            ),
        }
    }

    fn cue_unmatched(&mut self, line: u32, kind: &str, id: &str) {
        self.sink.push(
            line,
            &msg::HLS_CUE_UNMATCHED,
            Severity::Warning,
            vec![("kind", text(kind)), ("id", text(id))],
        );
    }

    /// Attributs communs aux deux balises de variante.
    fn variant_attrs(a: &Attrs<'_>, sink: &mut Sink, uri: Uri) -> Variant {
        if !a.has("BANDWIDTH") {
            sink.missing(a.line, a.tag, "BANDWIDTH");
        }
        let owned = |s: Option<&str>| s.map(str::to_owned);
        let closed_captions = match a.raw("CLOSED-CAPTIONS") {
            Some(c) if !c.quoted && c.value == "NONE" => Some("NONE".to_owned()),
            _ => owned(a.string("CLOSED-CAPTIONS", sink)),
        };
        Variant {
            line: a.line,
            uri,
            bandwidth: a.int("BANDWIDTH", sink),
            average_bandwidth: a.int("AVERAGE-BANDWIDTH", sink),
            codecs: owned(a.string("CODECS", sink)),
            resolution: a.typed("RESOLUTION", false, sink, attr::resolution),
            frame_rate: a.float("FRAME-RATE", false, sink),
            audio: owned(a.string("AUDIO", sink)),
            video: owned(a.string("VIDEO", sink)),
            subtitles: owned(a.string("SUBTITLES", sink)),
            closed_captions,
        }
    }

    fn close_pending_variant(&mut self) {
        if let Some(p) = self.pending_variant.take() {
            self.sink.missing(p.line, "EXT-X-STREAM-INF", "URI");
        }
    }

    fn stream_inf(&mut self, n: u32, name: &str, value: Option<&str>, base: &Arc<Url>) {
        self.close_pending_variant();
        let a = Attrs::read(name, n, value, &mut self.sink);
        // URI provisoire, remplacée par la ligne qui suit.
        let v = Self::variant_attrs(&a, &mut self.sink, Uri::new("", base));
        self.pending_variant = Some(PendingVariant { line: n, v });
    }

    fn iframe_stream_inf(&mut self, n: u32, name: &str, value: Option<&str>, base: &Arc<Url>) {
        let mut a = Attrs::read(name, n, value, &mut self.sink);
        // Attributs de EXT-X-STREAM-INF exclus ici (RFC 8216 §4.3.4.3) : signalés, écartés.
        let sink = &mut self.sink;
        a.list.retain(|x| {
            let allowed = !IFRAME_EXCLUDED.contains(&x.name);
            if !allowed {
                sink.malformed(n, name, x.name, x.value);
            }
            allowed
        });
        let Some(uri) = a.string("URI", &mut self.sink) else {
            if !a.has("URI") {
                self.sink.missing(n, name, "URI");
            }
            return;
        };
        let Some(uri) = self.resolve(n, uri, base) else {
            return;
        };
        let v = Self::variant_attrs(&a, &mut self.sink, uri);
        if !self.full(
            "iframe-variants",
            self.iframe_variants.len(),
            MAX_VARIANTS_PER_PLAYLIST,
            n,
        ) {
            self.iframe_variants.push(v);
        }
    }

    fn media(&mut self, n: u32, name: &str, value: Option<&str>, base: &Arc<Url>) {
        let a = Attrs::read(name, n, value, &mut self.sink);
        let kind = match a.enumerated("TYPE", &mut self.sink) {
            Some("AUDIO") => RenditionKind::Audio,
            Some("VIDEO") => RenditionKind::Video,
            Some("SUBTITLES") => RenditionKind::Subtitles,
            Some("CLOSED-CAPTIONS") => RenditionKind::ClosedCaptions,
            Some(other) => {
                self.sink.malformed(n, name, "TYPE", other);
                return;
            }
            None => {
                if !a.has("TYPE") {
                    self.sink.missing(n, name, "TYPE");
                }
                return;
            }
        };
        let required = |attr: &str, sink: &mut Sink| {
            let s = a.string(attr, sink);
            if !a.has(attr) {
                sink.missing(n, name, attr);
            }
            s.unwrap_or("").to_owned()
        };
        let group_id = required("GROUP-ID", &mut self.sink);
        let rendition_name = required("NAME", &mut self.sink);
        let uri = match a.string("URI", &mut self.sink) {
            Some(u) => self.resolve(n, u, base),
            None => None,
        };
        if self.full(
            "renditions",
            self.renditions.len(),
            MAX_VARIANTS_PER_PLAYLIST,
            n,
        ) {
            return;
        }
        self.renditions.push(Rendition {
            line: n,
            kind,
            group_id,
            name: rendition_name,
            language: a.string("LANGUAGE", &mut self.sink).map(str::to_owned),
            default: a.flag("DEFAULT", &mut self.sink),
            autoselect: a.flag("AUTOSELECT", &mut self.sink),
            uri,
        });
    }

    fn key(&mut self, n: u32, name: &str, value: Option<&str>, base: &Arc<Url>) -> Option<Key> {
        let a = Attrs::read(name, n, value, &mut self.sink);
        let Some(method_text) = a.enumerated("METHOD", &mut self.sink) else {
            if !a.has("METHOD") {
                self.sink.missing(n, name, "METHOD");
            }
            return None;
        };
        // Valeurs libres bornées (une clé est copiée dans le modèle et dans les tables des
        // variantes). Au-delà : constat, attribut ignoré, mais la clé reste en vigueur avec sa
        // méthode (jamais `NONE`), comme une URI trop longue : les segments restent chiffrés.
        let mut over = [false; 3];
        for (k, attr) in ["METHOD", "KEYFORMAT", "KEYFORMATVERSIONS"]
            .into_iter()
            .enumerate()
        {
            let v = if attr == "METHOD" {
                Some(method_text)
            } else {
                a.string(attr, &mut Sink::default())
            };
            if let Some(v) = v.filter(|v| v.len() > MAX_KEY_ATTRIBUTE_BYTES) {
                self.sink.malformed(n, name, attr, v);
                over[k] = true;
            }
        }
        // `METHOD` inconnu trop long : méthode inconnue de valeur fixe (jamais déchiffrée).
        let method_text = if over[0] { UNKNOWN_METHOD } else { method_text };
        let method = match method_text {
            "NONE" => KeyMethod::None,
            "AES-128" => KeyMethod::Aes128,
            "SAMPLE-AES" => KeyMethod::SampleAes,
            other => KeyMethod::Other(other.to_owned()),
        };
        let uri_text = a.string("URI", &mut self.sink);
        if method != KeyMethod::None && !a.has("URI") {
            self.sink.missing(n, name, "URI");
        }
        let resolved = uri_text.and_then(|u| self.check(n, u, base));
        let uri = uri_text
            .filter(|_| resolved.is_some())
            .map(|u| Uri::new(u, base));
        if name == "EXT-X-KEY" {
            if a.has("IV") {
                self.need("IV", 2, n);
            }
            if a.has("KEYFORMAT") || a.has("KEYFORMATVERSIONS") {
                self.need("KEYFORMAT", 5, n);
            }
        }
        let keyformat = a
            .string("KEYFORMAT", &mut self.sink)
            .filter(|_| !over[1])
            .map(str::to_owned);
        let iv = a.typed("IV", false, &mut self.sink, attr::iv);
        if method != KeyMethod::None
            && self
                .encrypted_seen
                .insert((method_text.to_owned(), keyformat.clone()))
        {
            let drm = keyformat.as_deref().and_then(|kf| {
                DRMS.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(kf))
                    .map(|(_, d)| *d)
            });
            // URI résolue, identifiants que la base lui transmet compris (URL saisie avec
            // `user:pass@`, clé relative) : montrée telle quelle.
            let shown_uri = resolved
                .as_ref()
                .map_or_else(|| uri_text.unwrap_or(NONE).to_owned(), Url::to_string);
            let params = vec![
                ("method", text(method_text)),
                ("key_uri", text(&shown_uri)),
                ("keyformat", text(keyformat.as_deref().unwrap_or(NONE))),
                ("drm", text(drm.unwrap_or(NONE))),
            ];
            self.sink
                .push(n, &msg::HLS_ENCRYPTED, Severity::Warning, params);
        }
        Some(Key {
            line: n,
            method,
            uri,
            iv,
            keyformat,
        })
    }

    fn map(&mut self, n: u32, name: &str, value: Option<&str>, base: &Arc<Url>) {
        self.map_line.get_or_insert(n);
        let a = Attrs::read(name, n, value, &mut self.sink);
        let byterange = a
            .typed("BYTERANGE", true, &mut self.sink, attr::byterange)
            .map(|(len, off)| ByteRange {
                len,
                offset: off.unwrap_or(0),
            });
        let Some(uri) = a.string("URI", &mut self.sink) else {
            if !a.has("URI") {
                self.sink.missing(n, name, "URI");
            }
            self.current_map = None;
            return;
        };
        self.current_map = self
            .resolve(n, uri, base)
            .map(|uri| Arc::new(MapRef { uri, byterange }));
    }

    fn daterange(&mut self, n: u32, name: &str, value: Option<&str>) {
        let a = Attrs::read(name, n, value, &mut self.sink);
        let s = &mut self.sink;
        let id = a.string("ID", s);
        let start = a.string("START-DATE", s);
        let end = a.string("END-DATE", s);
        let duration = a.float("DURATION", true, s);
        let mut start_s = None;
        for (attr_name, d) in [("START-DATE", start), ("END-DATE", end)] {
            if let Some(d) = d {
                let secs = attr::date_seconds(d);
                if secs.is_none() {
                    s.malformed(n, name, attr_name, d);
                }
                if attr_name == "START-DATE" {
                    start_s = secs;
                } else if let (Some(st), Some(en)) = (start_s, secs)
                    && en < st
                {
                    Self::daterange_invalid(s, n, id, "end-before-start");
                }
            }
        }
        if !a.has("ID") {
            Self::daterange_invalid(s, n, id, "missing-id");
        }
        if !a.has("START-DATE") {
            Self::daterange_invalid(s, n, id, "missing-start-date");
        }
        if duration.is_some_and(|d| d < 0.0) {
            Self::daterange_invalid(s, n, id, "negative-duration");
        }
        let planned_duration = a.float("PLANNED-DURATION", true, s);
        if planned_duration.is_some_and(|d| d < 0.0) {
            Self::daterange_invalid(s, n, id, "negative-planned-duration");
        }
        let d = DateRange {
            line: n,
            id: id.unwrap_or("").to_owned(),
            class: a.string("CLASS", s).map(str::to_owned),
            start_date: start.unwrap_or("").to_owned(),
            end_date: end.map(str::to_owned),
            duration,
            planned_duration,
            scte35_out: a.hex("SCTE35-OUT", s),
            scte35_in: a.hex("SCTE35-IN", s),
            scte35_cmd: a.hex("SCTE35-CMD", s),
            end_on_next: a.flag("END-ON-NEXT", s),
            segment: self.segment_index(),
        };
        if !self.full(
            "dateranges",
            self.dateranges.len(),
            MAX_SEGMENTS_PER_PLAYLIST,
            n,
        ) {
            self.dateranges.push(d);
        }
    }

    fn daterange_invalid(sink: &mut Sink, line: u32, id: Option<&str>, reason: &str) {
        sink.push(
            line,
            &msg::HLS_DATERANGE_INVALID,
            Severity::Error,
            vec![("id", text(id.unwrap_or(NONE))), ("reason", text(reason))],
        );
    }

    /// Ligne d'URI : termine la variante en attente, sinon un segment.
    fn uri_line(&mut self, n: u32, line: &'a str, base: &Arc<Url>) {
        if let Some(mut p) = self.pending_variant.take() {
            let len = self.variants.len();
            if self.full("variants", len, MAX_VARIANTS_PER_PLAYLIST, p.line) {
                return;
            }
            if let Some(uri) = self.resolve(n, line, base) {
                p.v.uri = uri;
                self.variants.push(p.v);
            }
            return;
        }
        let extinf = self.pending_extinf.take();
        let range = self.pending_range.take();
        let gap = self.pending_gap.take();
        let pdt = self.pending_pdt.take();
        let seg_line = extinf.map_or(n, |e| e.0);
        let len = self.segments.len();
        if self.full("segments", len, MAX_SEGMENTS_PER_PLAYLIST, seg_line) {
            return;
        }
        // Rang dans la playlist ; `finish` y ajoute `EXT-X-MEDIA-SEQUENCE`. Un segment écarté (URI
        // illisible) garde son numéro, et sa discontinuité passe au suivant.
        let seq = self.rank;
        self.rank += 1;
        let Some(resolved) = self.check(n, line, base) else {
            return;
        };
        let discontinuity = std::mem::take(&mut self.pending_discontinuity);
        if let Some(line) = gap {
            self.gaps.get_or_insert((line, 0)).1 += 1;
        }
        let (seg_line, duration, raw) = extinf.unwrap_or_else(|| {
            self.sink.missing(n, "EXTINF", "duration");
            (n, 0.0, "")
        });
        let byterange = range.map(|(len, off, raw_range, range_line)| {
            // Offset implicite : à la suite de la plage du segment précédent, même ressource.
            let implicit = match &self.last_range_end {
                Some((prev, end)) if *prev == resolved => Some(*end),
                _ => None,
            };
            let offset = off.or(implicit).unwrap_or_else(|| {
                self.sink
                    .malformed(range_line, "EXT-X-BYTERANGE", "BYTERANGE", raw_range);
                0
            });
            ByteRange { len, offset }
        });
        self.last_range_end = byterange.map(|r| (resolved, r.offset.saturating_add(r.len)));
        self.segments.push(MediaSegment {
            line: seg_line,
            seq,
            uri: Uri::new(line, base),
            duration,
            byterange,
            discontinuity,
            gap: gap.is_some(),
            map: self.current_map.clone(),
            key: self.current_key.clone(),
            program_date_time: pdt,
        });
        self.extinf_raw.push(raw);
    }

    fn finish(mut self) -> (Playlist, Vec<Finding>) {
        self.close_pending_variant();
        for o in std::mem::take(&mut self.overflow) {
            self.sink.push(
                o.line,
                &msg::HLS_TOO_MANY_ENTRIES,
                Severity::Warning,
                vec![
                    ("kind", text(o.kind)),
                    (
                        "limit",
                        Param::UInt(u64::try_from(o.limit).unwrap_or(u64::MAX)),
                    ),
                    ("omitted", Param::UInt(o.omitted)),
                ],
            );
        }
        let is_master = self.first_master.is_some();
        if let (Some(a), Some(b)) = (self.first_master, self.first_media) {
            self.sink
                .push(a.max(b), &msg::HLS_MIXED_PLAYLIST, Severity::Error, vec![]);
        }
        let playlist = if is_master {
            self.check_groups();
            Playlist::Master(MasterPlaylist {
                version: self.version,
                variants: std::mem::take(&mut self.variants),
                iframe_variants: std::mem::take(&mut self.iframe_variants),
                renditions: std::mem::take(&mut self.renditions),
                session_keys: std::mem::take(&mut self.session_keys),
                independent_segments: self.independent_segments,
            })
        } else {
            self.check_media();
            Playlist::Media(self.media_playlist())
        };
        (playlist, self.sink.finish())
    }

    fn check_groups(&mut self) {
        let defined: HashSet<(RenditionKind, &str)> = self
            .renditions
            .iter()
            .map(|r| (r.kind, r.group_id.as_str()))
            .collect();
        for v in self.variants.iter().chain(&self.iframe_variants) {
            for (attr_name, kind, group) in [
                ("AUDIO", RenditionKind::Audio, &v.audio),
                ("VIDEO", RenditionKind::Video, &v.video),
                ("SUBTITLES", RenditionKind::Subtitles, &v.subtitles),
                (
                    "CLOSED-CAPTIONS",
                    RenditionKind::ClosedCaptions,
                    &v.closed_captions,
                ),
            ] {
                let Some(g) = group.as_deref() else { continue };
                if kind == RenditionKind::ClosedCaptions && g == "NONE" {
                    continue;
                }
                if !defined.contains(&(kind, g)) {
                    self.sink.push(
                        v.line,
                        &msg::HLS_GROUP_MISSING,
                        Severity::Error,
                        vec![("attribute", text(attr_name)), ("group", text(g))],
                    );
                }
            }
        }
    }

    fn check_media(&mut self) {
        // Version (RFC 8216 §7 ; sans EXT-X-VERSION, la version 1).
        if let Some(line) = self.map_line {
            let min = if self.iframes_only { 5 } else { 6 };
            self.need("EXT-X-MAP", min, line);
        }
        let version = self.version.unwrap_or(1);
        for need in &self.needs {
            if need.min > version {
                self.sink.push(
                    need.line,
                    &msg::HLS_VERSION_TOO_LOW,
                    Severity::Error,
                    vec![
                        ("feature", text(need.feature)),
                        ("required", Param::UInt(u64::from(need.min))),
                        ("version", Param::UInt(u64::from(version))),
                    ],
                );
            }
        }
        // Durée cible.
        match self.target_duration {
            None => self
                .sink
                .missing(self.header, "EXTM3U", "EXT-X-TARGETDURATION"),
            Some(target) => {
                for (s, raw) in self.segments.iter().zip(&self.extinf_raw) {
                    if s.duration.round() > f64::from(target) {
                        self.sink.push(
                            s.line,
                            &msg::HLS_EXTINF_OVER_TARGET,
                            Severity::Error,
                            vec![
                                ("duration", text(raw)),
                                ("target", Param::UInt(u64::from(target))),
                            ],
                        );
                    }
                }
            }
        }
        if let Some((line, count)) = self.gaps {
            self.sink.push(
                line,
                &msg::HLS_GAP_SEGMENTS,
                Severity::Info,
                vec![("count", Param::UInt(count))],
            );
        }
        // Coupures sans retour. Sans `EXT-X-ENDLIST`, une coupure ouverte est peut-être en cours :
        // son retour n'est pas encore publié.
        if let Some(open) = self.open_cue_out.take().filter(|_| self.endlist) {
            self.cue_unmatched(open, "cue", NONE);
        }
        let ins: HashSet<&str> = self
            .dateranges
            .iter()
            .filter(|d| d.scte35_in.is_some())
            .map(|d| d.id.as_str())
            .collect();
        let mut reported = HashSet::new();
        let mut unmatched = Vec::new();
        for d in &self.dateranges {
            if self.endlist
                && d.scte35_out.is_some()
                && !d.id.is_empty()
                && !ins.contains(d.id.as_str())
                && reported.insert(d.id.as_str())
            {
                unmatched.push((d.line, d.id.clone()));
            }
        }
        for (line, id) in unmatched {
            self.cue_unmatched(line, "scte35", &id);
        }
        // Direct.
        let live = !self.endlist || self.playlist_type == Some(PlaylistType::Event);
        if live {
            self.sink.push(
                self.header,
                &msg::HLS_LIVE_PLAYLIST,
                Severity::Warning,
                vec![],
            );
        }
    }

    fn media_playlist(&mut self) -> MediaPlaylist {
        let mut segments = std::mem::take(&mut self.segments);
        for s in &mut segments {
            s.seq = self.media_sequence.saturating_add(s.seq);
        }
        MediaPlaylist {
            version: self.version,
            target_duration: self.target_duration,
            media_sequence: self.media_sequence,
            discontinuity_sequence: self.discontinuity_sequence,
            playlist_type: self.playlist_type,
            endlist: self.endlist,
            independent_segments: self.independent_segments,
            iframes_only: self.iframes_only,
            segments,
            dateranges: std::mem::take(&mut self.dateranges),
            cues: std::mem::take(&mut self.cues),
        }
    }
}
