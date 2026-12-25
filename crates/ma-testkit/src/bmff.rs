//! Écrivain et réécrivain ISO BMFF (MP4, MOV, fMP4) de test : corpus construits et fichiers
//! fautifs des tests MP4, réutilisable tel quel par l'injecteur de défauts de M8c
//! (`MP4.DECL.06`). Le module ne dépend pas de `ma-bmff` : ce qu'il écrit est vérifié par ses
//! propres tests et par `ffprobe`.
//!
//! # API (stable)
//!
//! - [`BoxBuf`] : une boîte à la main (en-tête compact, `largesize`, taille nulle « jusqu'à la
//!   fin », taille annoncée fausse), corps écrit en gros-boutiste, boîtes filles par
//!   [`BoxBuf::child`].
//! - [`build`] : un fichier entier décrit par un [`Mp4Spec`] : `ftyp` (absent pour un MOV sans
//!   `ftyp`), `moov` (`mvhd`, `pssh`, `trak` › `tkhd`, `edts`/`elst`, `mdia` › `mdhd`, `hdlr`,
//!   `minf` › `vmhd`/`smhd`/`nmhd`, `dinf`, `stbl` › `stsd`, `stts`, `ctts`, `stss`, `stsc`,
//!   `stsz`|`stz2`, `stco`|`co64` ; `mvex` › `trex` en fragmenté), puis `mdat` ou les fragments.
//! - [`es_samples`] : un flux élémentaire Annex B (ou MPEG-2) en échantillons et enregistrement de
//!   configuration (`avcC`, `hvcC`).
//! - [`emsg_box`], [`pssh_box`] : une boîte seule, telle que [`build`] l'écrit, à insérer.
//! - Réécriture : [`top_level`], [`find_boxes`], [`insert_top`], [`patch_u32`], [`set_track_id`]
//!   (et `mvhd.next_track_ID`, lu par [`next_track_id`], corrigé par [`fix_next_track_id`]),
//!   [`shift_tfdt`], [`append_to_moov`], [`set_compatible_brand`]. Seules les boîtes conteneurs
//!   connues sont parcourues ; les tailles sont relues dans les octets à chaque appel.
//!
//! # Conventions de [`build`]
//!
//! - `SampleSpec::entry` est le `sample_description_index` (à partir de 1), écrit tel quel.
//! - Non fragmenté : les échantillons d'une piste forment des morceaux (`chunk`) de
//!   [`CHUNK_SAMPLES`] échantillons au plus, coupés à chaque changement d'entrée ; les morceaux
//!   des pistes sont entrelacés tour à tour (morceau 1 de chaque piste, puis morceau 2…), dans un
//!   seul `mdat`. Les `emsg` d'un fichier non fragmenté sont écrits juste avant le `mdat`
//!   (`before_fragment` ignoré).
//! - Fragmenté : le fragment `k` d'une piste porte ses échantillons `k·n` à `(k+1)·n − 1`
//!   (`n = samples_per_fragment`). Sans `one_track_per_fragment`, un `moof` par rang `k` (un
//!   `traf` par piste qui a ce fragment) et un `mdat` (données des pistes dans l'ordre des
//!   `traf`) ; avec, une paire `moof`/`mdat` par piste et par rang, rang par rang. Chaque paire
//!   (numérotée à partir de 0, c'est le rang `before_fragment` des `emsg`) est précédée, dans cet
//!   ordre, du `styp` (si demandé), d'un `sidx` (si demandé ; une seule référence, qui couvre les
//!   `emsg`, le `moof` et le `mdat` qui le suivent) et de ses `emsg`. `tfhd` porte toujours
//!   `default-base-is-moof` ; `trun` porte toujours `data_offset`. `mfhd.sequence_number` = rang
//!   + 1. `tfdt` (version 1) = somme des durées des échantillons précédents de la piste.
//! - [`DefaultsIn`] : avec `Tfhd`, chaque `traf` doit avoir des échantillons de même durée et de
//!   même taille (sinon panique) ; avec `Trex`, toute la piste. Les drapeaux par défaut sont ceux
//!   du 2e échantillon (du `traf` ou de la piste) ; un 1er échantillon différent passe par
//!   `first_sample_flags`, d'autres écarts par des drapeaux par échantillon dans le `trun`.
//! - Drapeaux d'échantillon : synchrone `0x0200_0000`, sinon `0x0101_0000`.
//!
//! # Réécriture et offsets
//!
//! [`insert_top`] et [`append_to_moov`] gardent le fichier cohérent : les entrées de `stco`/`co64`
//! et les `data_offset` des `trun` qui désignent des octets placés après le point d'insertion
//! sont décalés d'autant, ainsi que les `base_data_offset` explicites des `tfhd` (sortie de
//! `FFmpeg` sans `default_base_moof`) qui sont après lui ; un `trun` est relu par rapport à sa base
//! (explicite, sinon le début du `moof`). Les `sidx` ne sont pas mis à jour. Cas construits ainsi
//! (F9) : « `emsg` après le `moof` » = [`insert_top`] juste après le `moof` visé ; « init à
//! échantillons » = [`Layout::MoovFirst`] puis `mvex` ajouté par [`append_to_moov`].

use ma_core::Codec;

/// Code de quatre caractères (type de boîte, marque, format d'entrée).
pub type FourCc = [u8; 4];

/// Échantillons au plus par morceau (`chunk`) d'un fichier non fragmenté.
pub const CHUNK_SAMPLES: usize = 8;

/// Forme de l'en-tête d'une [`BoxBuf`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Header {
    Compact,
    Large,
    ToEnd,
}

/// Boîte en construction : type, forme d'en-tête, corps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxBuf {
    kind: FourCc,
    header: Header,
    size_override: Option<u64>,
    body: Vec<u8>,
}

impl BoxBuf {
    /// Boîte de type `kind`, corps vide, en-tête compact (taille sur 32 bits).
    #[must_use]
    pub fn new(kind: FourCc) -> BoxBuf {
        BoxBuf {
            kind,
            header: Header::Compact,
            size_override: None,
            body: Vec::new(),
        }
    }

    /// `FullBox` : `version` et `flags` (24 bits) en tête du corps.
    #[must_use]
    pub fn full(kind: FourCc, version: u8, flags: u32) -> BoxBuf {
        let mut b = BoxBuf::new(kind);
        b.u8(version);
        b.body.extend_from_slice(&flags.to_be_bytes()[1..]);
        b
    }

    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.body.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn i16(&mut self, v: i16) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.bytes(&v.to_be_bytes())
    }
    pub fn fourcc(&mut self, v: FourCc) -> &mut Self {
        self.bytes(&v)
    }
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.body.extend_from_slice(v);
        self
    }
    pub fn zeros(&mut self, n: usize) -> &mut Self {
        self.body.resize(self.body.len() + n, 0);
        self
    }

    /// Ajoute `b`, terminée, au corps.
    pub fn child(&mut self, b: BoxBuf) -> &mut Self {
        let bytes = b.finish();
        self.bytes(&bytes)
    }

    /// En-tête `largesize` : `size` = 1, taille sur 64 bits.
    #[must_use]
    pub fn large(mut self) -> BoxBuf {
        self.header = Header::Large;
        self
    }

    /// `size` = 0 : la boîte s'étend jusqu'à la fin du fichier (ou de son parent).
    #[must_use]
    pub fn to_end(mut self) -> BoxBuf {
        self.header = Header::ToEnd;
        self
    }

    /// Taille annoncée `size` au lieu de la vraie (défauts) ; dans le champ 64 bits avec
    /// [`Self::large`], à la place du 0 avec [`Self::to_end`].
    #[must_use]
    pub fn size_override(mut self, size: u64) -> BoxBuf {
        self.size_override = Some(size);
        self
    }

    /// Octets de la boîte, en-tête compris.
    ///
    /// # Panics
    /// En-tête compact et taille (vraie ou annoncée) au-delà de 32 bits.
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        let hdr = if self.header == Header::Large { 16 } else { 8 };
        let real = u64_of(hdr + self.body.len());
        let mut out = Vec::with_capacity(hdr + self.body.len());
        match self.header {
            Header::Compact => {
                let size = u32::try_from(self.size_override.unwrap_or(real))
                    .expect("taille au-delà de 32 bits : utiliser BoxBuf::large");
                out.extend(size.to_be_bytes());
                out.extend(self.kind);
            }
            Header::Large => {
                out.extend(1u32.to_be_bytes());
                out.extend(self.kind);
                out.extend(self.size_override.unwrap_or(real).to_be_bytes());
            }
            Header::ToEnd => {
                let size = u32::try_from(self.size_override.unwrap_or(0))
                    .expect("taille annoncée au-delà de 32 bits");
                out.extend(size.to_be_bytes());
                out.extend(self.kind);
            }
        }
        out.extend(self.body);
        out
    }
}

/// Entrée de `stsd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SampleEntrySpec {
    /// `avc1` et son `avcC` (corps de la boîte : `config`).
    Avc {
        config: Vec<u8>,
        width: u16,
        height: u16,
    },
    /// `hvc1` et son `hvcC`.
    Hvc {
        config: Vec<u8>,
        width: u16,
        height: u16,
    },
    /// `mp4v` et un `esds` MPEG-2 vidéo (`objectTypeIndication` 0x61).
    Mpeg2 { width: u16, height: u16 },
    /// `mp4a` ; `esds` = corps de la boîte `esds` après version et drapeaux (voir [`aac_esds`]).
    /// `qt_version` 1 ou 2 (MOV) : description de son `QuickTime` de cette version, `esds` dans
    /// une boîte `wave` (`frma`, `mp4a`, `esds`, terminateur) ; à n'utiliser qu'avec un `ftyp`
    /// `qt  ` ou sans `ftyp` : l'`AudioSampleEntryV1` d'ISO n'a pas les 16 octets de `QuickTime`,
    /// et un lecteur ISO lirait l'entrée de travers. `rate` au-delà de 65 535 Hz : version 2
    /// seulement (panique sinon).
    Mp4a {
        esds: Vec<u8>,
        rate: u32,
        channels: u16,
        qt_version: u8,
    },
    /// `ac-3` (2 voies, 48 kHz) et son `dac3`.
    Ac3 { dac3: [u8; 3] },
    /// `evte` (piste d'événements `emib`/`emeb`).
    Evte,
    /// Entrée quelconque : `fourcc` et corps tels quels (après l'en-tête de 8 octets).
    Raw { fourcc: FourCc, body: Vec<u8> },
    /// Entrée chiffrée : `encv` (`enca` pour `Mp4a` et `Ac3`), `sinf` › `frma`, `schm`, `schi` ›
    /// `tenc`. `cbcs` : `tenc` version 1, motif 1:9, IV constant de 16 octets nuls ; sinon
    /// version 0, IV par échantillon de 8 octets.
    Encrypted {
        inner: Box<SampleEntrySpec>,
        scheme: FourCc,
        kid: [u8; 16],
    },
    /// Entrée `inner` suivie des boîtes filles `extra` (octets de boîtes entières, voir
    /// [`pasp_box`], [`colr_nclx_box`], [`btrt_box`]), ajoutées à la fin de l'entrée.
    With {
        inner: Box<SampleEntrySpec>,
        extra: Vec<Vec<u8>>,
    },
}

/// Échantillon : octets, durée, décalage de composition, synchrone, `sample_description_index`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleSpec {
    pub data: Vec<u8>,
    pub duration: u32,
    pub cts: i32,
    pub sync: bool,
    pub entry: u32,
}

/// Entrée de `elst` ; `duration` en timescale du film, `media_time` en timescale de la piste
/// (−1 : entrée vide), `rate` en 16.16.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSpec {
    pub duration: u64,
    pub media_time: i64,
    pub rate: i32,
}

/// Piste ; `length_size` est documentaire (il est dans la configuration des entrées).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSpec {
    pub track_id: u32,
    pub handler: FourCc,
    pub timescale: u32,
    pub language: [u8; 3],
    pub entries: Vec<SampleEntrySpec>,
    pub samples: Vec<SampleSpec>,
    pub edits: Vec<EditSpec>,
    pub length_size: u8,
}

/// Disposition du fichier (voir le module).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layout {
    MoovFirst,
    MoovLast,
    Fragmented {
        samples_per_fragment: u32,
        sidx: bool,
        styp: Option<Vec<FourCc>>,
        tfdt: bool,
        one_track_per_fragment: bool,
        defaults_in: DefaultsIn,
    },
}

/// Où l'écrivain pose durées, tailles et drapeaux des échantillons d'un fragment (F9) : dans
/// chaque `trun` (défaut), en défauts du `tfhd` (`trun` sans ces champs), ou seulement dans le
/// `trex` (`tfhd` et `trun` sans ces champs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DefaultsIn {
    #[default]
    Trun,
    Tfhd,
    Trex,
}

/// Boîte `emsg` (version 0 ou 1), écrite avant la paire `moof`/`mdat` de rang `before_fragment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmsgSpec {
    pub version: u8,
    pub scheme: String,
    pub value: String,
    pub timescale: u32,
    /// `presentation_time` (version 1) ou `presentation_time_delta` (version 0, tronqué à 32 bits).
    pub time: u64,
    pub duration: u32,
    pub id: u32,
    pub data: Vec<u8>,
    pub before_fragment: u32,
}

/// Boîte `pssh` dans le `moov` (version 1 si `kids` n'est pas vide).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsshSpec {
    pub system: [u8; 16],
    pub kids: Vec<[u8; 16]>,
}

/// Fichier entier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mp4Spec {
    /// `(major_brand, compatible_brands)` ; `None` : MOV sans `ftyp`.
    pub ftyp: Option<(FourCc, Vec<FourCc>)>,
    pub movie_timescale: u32,
    pub tracks: Vec<TrackSpec>,
    pub layout: Layout,
    pub co64: bool,
    pub stz2: bool,
    pub emsg: Vec<EmsgSpec>,
    pub pssh: Vec<PsshSpec>,
}

// ---------------------------------------------------------------------------------------------
// Écriture
// ---------------------------------------------------------------------------------------------

const SYNC_FLAGS: u32 = 0x0200_0000;
const NON_SYNC_FLAGS: u32 = 0x0101_0000;
const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

fn u32_of(n: usize) -> u32 {
    u32::try_from(n).expect("valeur au-delà de 32 bits")
}

fn u64_of(n: usize) -> u64 {
    u64::try_from(n).expect("usize sur 64 bits au plus")
}

fn sample_flags(s: &SampleSpec) -> u32 {
    if s.sync { SYNC_FLAGS } else { NON_SYNC_FLAGS }
}

fn media_duration(samples: &[SampleSpec]) -> u64 {
    samples.iter().map(|s| u64::from(s.duration)).sum()
}

fn rescale(v: u64, to: u32, from: u32) -> u64 {
    if from == 0 {
        return 0;
    }
    u64::try_from(u128::from(v) * u128::from(to) / u128::from(from)).unwrap_or(u64::MAX)
}

/// Durée d'une piste en timescale du film : somme des éditions, sinon durée des échantillons
/// (0 en fragmenté).
fn track_duration(spec: &Mp4Spec, t: &TrackSpec, fragmented: bool) -> u64 {
    if !t.edits.is_empty() {
        return t.edits.iter().map(|e| e.duration).sum();
    }
    if fragmented {
        0
    } else {
        rescale(
            media_duration(&t.samples),
            spec.movie_timescale,
            t.timescale,
        )
    }
}

/// Suites de valeurs égales : `(nombre, valeur)`.
fn runs<T: PartialEq + Copy>(values: impl IntoIterator<Item = T>) -> Vec<(u32, T)> {
    let mut out: Vec<(u32, T)> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some((n, last)) if *last == v => *n += 1,
            _ => out.push((1, v)),
        }
    }
    out
}

fn visual_size(e: &SampleEntrySpec) -> Option<(u16, u16)> {
    match e {
        SampleEntrySpec::Avc { width, height, .. }
        | SampleEntrySpec::Hvc { width, height, .. }
        | SampleEntrySpec::Mpeg2 { width, height } => Some((*width, *height)),
        SampleEntrySpec::Encrypted { inner, .. } | SampleEntrySpec::With { inner, .. } => {
            visual_size(inner)
        }
        _ => None,
    }
}

fn ftyp_like(kind: FourCc, major: FourCc, brands: &[FourCc]) -> Vec<u8> {
    let mut b = BoxBuf::new(kind);
    b.fourcc(major).u32(0);
    for brand in brands {
        b.fourcc(*brand);
    }
    b.finish()
}

/// Longueur d'un descripteur MPEG-4 (forme à quatre octets au-delà de 127).
fn push_descriptor(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
    out.push(tag);
    let len = u32_of(body.len());
    if len < 0x80 {
        out.push(u8::try_from(len).unwrap_or(0));
    } else {
        for shift in [21, 14, 7] {
            out.push(0x80 | u8::try_from((len >> shift) & 0x7F).unwrap_or(0));
        }
        out.push(u8::try_from(len & 0x7F).unwrap_or(0));
    }
    out.extend_from_slice(body);
}

/// `ES_Descriptor` : `DecoderConfigDescriptor` (`oti`, `stream` = `streamType << 2 | 1`), son
/// `DecoderSpecificInfo` s'il y en a un, puis `SLConfigDescriptor`.
fn es_descriptor(oti: u8, stream: u8, dsi: Option<&[u8]>) -> Vec<u8> {
    let mut dcd = vec![oti, stream];
    dcd.extend([0u8; 11]);
    if let Some(d) = dsi {
        push_descriptor(&mut dcd, 5, d);
    }
    let mut es = vec![0, 0, 0];
    push_descriptor(&mut es, 4, &dcd);
    push_descriptor(&mut es, 6, &[2]);
    let mut out = Vec::new();
    push_descriptor(&mut out, 3, &es);
    out
}

/// Corps d'`esds` AAC : `ES_Descriptor` › `DecoderConfigDescriptor` (0x40, audio) ›
/// `DecoderSpecificInfo` = `asc` (`AudioSpecificConfig`), puis `SLConfigDescriptor`.
#[must_use]
pub fn aac_esds(asc: &[u8]) -> Vec<u8> {
    es_descriptor(0x40, 0x15, Some(asc))
}

fn esds_box(body: &[u8]) -> BoxBuf {
    let mut b = BoxBuf::full(*b"esds", 0, 0);
    b.bytes(body);
    b
}

fn visual_entry(kind: FourCc, width: u16, height: u16) -> BoxBuf {
    let mut b = BoxBuf::new(kind);
    b.zeros(6).u16(1).zeros(16).u16(width).u16(height);
    b.u32(0x0048_0000).u32(0x0048_0000).u32(0).u16(1).zeros(32);
    b.u16(0x0018).i16(-1);
    b
}

fn audio_entry(kind: FourCc, version: u8, channels: u16, rate: u32) -> BoxBuf {
    let mut b = BoxBuf::new(kind);
    b.zeros(6).u16(1).u16(u16::from(version)).u16(0).u32(0);
    if version == 2 {
        b.u16(3).u16(16).i16(-2).u16(0).u32(0x0001_0000);
        b.u32(72)
            .u64(f64::from(rate).to_bits())
            .u32(u32::from(channels));
        b.u32(0x7F00_0000).u32(0).u32(0).u32(0).u32(1024);
    } else {
        let rate16 = u16::try_from(rate).unwrap_or_else(|_| {
            panic!("fréquence {rate} Hz au-delà de 16 bits : qt_version 2 (MOV) seulement")
        });
        b.u16(channels).u16(16).u16(0).u16(0);
        b.u32(u32::from(rate16) << 16);
        if version == 1 {
            b.u32(1024).u32(0).u32(0).u32(2);
        }
    }
    b
}

fn sample_entry(e: &SampleEntrySpec) -> BoxBuf {
    match e {
        SampleEntrySpec::Avc {
            config,
            width,
            height,
        } => {
            let mut b = visual_entry(*b"avc1", *width, *height);
            let mut c = BoxBuf::new(*b"avcC");
            c.bytes(config);
            b.child(c);
            b
        }
        SampleEntrySpec::Hvc {
            config,
            width,
            height,
        } => {
            let mut b = visual_entry(*b"hvc1", *width, *height);
            let mut c = BoxBuf::new(*b"hvcC");
            c.bytes(config);
            b.child(c);
            b
        }
        SampleEntrySpec::Mpeg2 { width, height } => {
            let mut b = visual_entry(*b"mp4v", *width, *height);
            b.child(esds_box(&es_descriptor(0x61, 0x11, None)));
            b
        }
        SampleEntrySpec::Mp4a {
            esds,
            rate,
            channels,
            qt_version,
        } => {
            let mut b = audio_entry(*b"mp4a", *qt_version, *channels, *rate);
            if *qt_version == 0 {
                b.child(esds_box(esds));
            } else {
                let mut wave = BoxBuf::new(*b"wave");
                let mut frma = BoxBuf::new(*b"frma");
                frma.fourcc(*b"mp4a");
                let mut inner = BoxBuf::new(*b"mp4a");
                inner.u32(0);
                wave.child(frma).child(inner).child(esds_box(esds)).zeros(8);
                b.child(wave);
            }
            b
        }
        SampleEntrySpec::Ac3 { dac3 } => {
            let mut b = audio_entry(*b"ac-3", 0, 2, 48_000);
            let mut d = BoxBuf::new(*b"dac3");
            d.bytes(dac3);
            b.child(d);
            b
        }
        SampleEntrySpec::Evte => {
            let mut b = BoxBuf::new(*b"evte");
            b.zeros(6).u16(1);
            b
        }
        SampleEntrySpec::Raw { fourcc, body } => {
            let mut b = BoxBuf::new(*fourcc);
            b.bytes(body);
            b
        }
        SampleEntrySpec::Encrypted { inner, scheme, kid } => {
            let mut b = sample_entry(inner);
            let original = b.kind;
            let audio = is_audio(inner);
            b.kind = if audio { *b"enca" } else { *b"encv" };
            let mut frma = BoxBuf::new(*b"frma");
            frma.fourcc(original);
            let mut scheme_box = BoxBuf::full(*b"schm", 0, 0);
            scheme_box.fourcc(*scheme).u32(0x0001_0000);
            let tenc = if scheme == b"cbcs" {
                let mut t = BoxBuf::full(*b"tenc", 1, 0);
                t.u8(0).u8(0x19).u8(1).u8(0).bytes(kid).u8(16).zeros(16);
                t
            } else {
                let mut t = BoxBuf::full(*b"tenc", 0, 0);
                t.u8(0).u8(0).u8(1).u8(8).bytes(kid);
                t
            };
            let mut info = BoxBuf::new(*b"schi");
            info.child(tenc);
            let mut sinf = BoxBuf::new(*b"sinf");
            sinf.child(frma).child(scheme_box).child(info);
            b.child(sinf);
            b
        }
        SampleEntrySpec::With { inner, extra } => {
            let mut b = sample_entry(inner);
            for x in extra {
                b.bytes(x);
            }
            b
        }
    }
}

fn is_audio(e: &SampleEntrySpec) -> bool {
    match e {
        SampleEntrySpec::Mp4a { .. } | SampleEntrySpec::Ac3 { .. } => true,
        SampleEntrySpec::With { inner, .. } => is_audio(inner),
        _ => false,
    }
}

/// Boîte `pasp` (`hSpacing`, `vSpacing`), pour [`SampleEntrySpec::With`].
#[must_use]
pub fn pasp_box(h: u32, v: u32) -> Vec<u8> {
    let mut b = BoxBuf::new(*b"pasp");
    b.u32(h).u32(v);
    b.finish()
}

/// Boîte `colr` de type `nclx` (ISO/IEC 14496-12 §12.1.5), pour [`SampleEntrySpec::With`].
#[must_use]
pub fn colr_nclx_box(primaries: u16, transfer: u16, matrix: u16, full_range: bool) -> Vec<u8> {
    let mut b = BoxBuf::new(*b"colr");
    b.fourcc(*b"nclx")
        .u16(primaries)
        .u16(transfer)
        .u16(matrix)
        .u8(u8::from(full_range) << 7);
    b.finish()
}

/// Boîte `btrt` (`bufferSizeDB`, `maxBitrate`, `avgBitrate`), pour [`SampleEntrySpec::With`].
#[must_use]
pub fn btrt_box(buffer_size: u32, max_bitrate: u32, avg_bitrate: u32) -> Vec<u8> {
    let mut b = BoxBuf::new(*b"btrt");
    b.u32(buffer_size).u32(max_bitrate).u32(avg_bitrate);
    b.finish()
}

/// Morceau d'un fichier non fragmenté : `(nombre d'échantillons, entrée, offset)`.
type ChunkRow = (usize, u32, u64);

fn mvhd(spec: &Mp4Spec, fragmented: bool) -> BoxBuf {
    let dur = spec
        .tracks
        .iter()
        .map(|t| track_duration(spec, t, fragmented))
        .max()
        .unwrap_or(0);
    let next_id = spec
        .tracks
        .iter()
        .map(|t| t.track_id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let mut b;
    if let Ok(d) = u32::try_from(dur) {
        b = BoxBuf::full(*b"mvhd", 0, 0);
        b.u32(0).u32(0).u32(spec.movie_timescale).u32(d);
    } else {
        b = BoxBuf::full(*b"mvhd", 1, 0);
        b.u64(0).u64(0).u32(spec.movie_timescale).u64(dur);
    }
    b.u32(0x0001_0000).u16(0x0100).zeros(10);
    for m in MATRIX {
        b.u32(m);
    }
    b.zeros(24).u32(next_id);
    b
}

fn tkhd(spec: &Mp4Spec, t: &TrackSpec, fragmented: bool) -> BoxBuf {
    let dur = track_duration(spec, t, fragmented);
    let mut b;
    if let Ok(d) = u32::try_from(dur) {
        b = BoxBuf::full(*b"tkhd", 0, 3);
        b.u32(0).u32(0).u32(t.track_id).u32(0).u32(d);
    } else {
        b = BoxBuf::full(*b"tkhd", 1, 3);
        b.u64(0).u64(0).u32(t.track_id).u32(0).u64(dur);
    }
    let volume = if &t.handler == b"soun" { 0x0100 } else { 0 };
    b.zeros(8).u16(0).u16(0).u16(volume).u16(0);
    for m in MATRIX {
        b.u32(m);
    }
    let (w, h) = t.entries.iter().find_map(visual_size).unwrap_or((0, 0));
    b.u32(u32::from(w) << 16).u32(u32::from(h) << 16);
    b
}

fn elst(edits: &[EditSpec]) -> BoxBuf {
    let wide = edits
        .iter()
        .any(|e| u32::try_from(e.duration).is_err() || i32::try_from(e.media_time).is_err());
    let mut b = BoxBuf::full(*b"elst", u8::from(wide), 0);
    b.u32(u32_of(edits.len()));
    for e in edits {
        if wide {
            b.u64(e.duration).i64(e.media_time);
        } else {
            b.u32(u32::try_from(e.duration).unwrap_or(0));
            b.i32(i32::try_from(e.media_time).unwrap_or(0));
        }
        b.i32(e.rate);
    }
    b
}

fn mdhd(t: &TrackSpec, fragmented: bool) -> BoxBuf {
    let dur = if fragmented {
        0
    } else {
        media_duration(&t.samples)
    };
    let mut b;
    if let Ok(d) = u32::try_from(dur) {
        b = BoxBuf::full(*b"mdhd", 0, 0);
        b.u32(0).u32(0).u32(t.timescale).u32(d);
    } else {
        b = BoxBuf::full(*b"mdhd", 1, 0);
        b.u64(0).u64(0).u32(t.timescale).u64(dur);
    }
    let lang = t.language.iter().fold(0u16, |acc, c| {
        (acc << 5) | u16::from(c.wrapping_sub(0x60) & 0x1F)
    });
    b.u16(lang).u16(0);
    b
}

fn stbl(spec: &Mp4Spec, t: &TrackSpec, chunks: &[ChunkRow], fragmented: bool) -> BoxBuf {
    let samples: &[SampleSpec] = if fragmented { &[] } else { &t.samples };
    let mut stbl = BoxBuf::new(*b"stbl");
    let mut descriptions = BoxBuf::full(*b"stsd", 0, 0);
    descriptions.u32(u32_of(t.entries.len()));
    for e in &t.entries {
        descriptions.child(sample_entry(e));
    }
    stbl.child(descriptions);
    let stts_runs = runs(samples.iter().map(|s| s.duration));
    let mut stts = BoxBuf::full(*b"stts", 0, 0);
    stts.u32(u32_of(stts_runs.len()));
    for (n, d) in stts_runs {
        stts.u32(n).u32(d);
    }
    stbl.child(stts);
    if samples.iter().any(|s| s.cts != 0) {
        let negative = samples.iter().any(|s| s.cts < 0);
        let ctts_runs = runs(samples.iter().map(|s| s.cts));
        let mut ctts = BoxBuf::full(*b"ctts", u8::from(negative), 0);
        ctts.u32(u32_of(ctts_runs.len()));
        for (n, c) in ctts_runs {
            ctts.u32(n).i32(c);
        }
        stbl.child(ctts);
    }
    if samples.iter().any(|s| !s.sync) {
        let syncs: Vec<u32> = (1..)
            .zip(samples)
            .filter(|(_, s)| s.sync)
            .map(|(i, _)| i)
            .collect();
        let mut sync_table = BoxBuf::full(*b"stss", 0, 0);
        sync_table.u32(u32_of(syncs.len()));
        for i in syncs {
            sync_table.u32(i);
        }
        stbl.child(sync_table);
    }
    let stsc_runs: Vec<(u32, u32, u32)> = (1u32..)
        .zip(chunks)
        .map(|(i, c)| (i, u32_of(c.0), c.1))
        .fold(Vec::new(), |mut acc, r| {
            if acc
                .last()
                .is_none_or(|l: &(u32, u32, u32)| (l.1, l.2) != (r.1, r.2))
            {
                acc.push(r);
            }
            acc
        });
    let mut chunk_table = BoxBuf::full(*b"stsc", 0, 0);
    chunk_table.u32(u32_of(stsc_runs.len()));
    for (first, n, entry) in stsc_runs {
        chunk_table.u32(first).u32(n).u32(entry);
    }
    stbl.child(chunk_table);
    let sizes: Vec<usize> = samples.iter().map(|s| s.data.len()).collect();
    if spec.stz2 {
        let max = sizes.iter().copied().max().unwrap_or(0);
        let field: u8 = if max <= 0xFF { 8 } else { 16 };
        let mut z = BoxBuf::full(*b"stz2", 0, 0);
        z.zeros(3).u8(field).u32(u32_of(sizes.len()));
        for s in sizes {
            if field == 8 {
                z.u8(u8::try_from(s).unwrap_or(0));
            } else {
                z.u16(u16::try_from(s).expect("taille d'échantillon au-delà de stz2 (16 bits)"));
            }
        }
        stbl.child(z);
    } else {
        let mut z = BoxBuf::full(*b"stsz", 0, 0);
        z.u32(0).u32(u32_of(sizes.len()));
        for s in sizes {
            z.u32(u32_of(s));
        }
        stbl.child(z);
    }
    let mut co = BoxBuf::full(if spec.co64 { *b"co64" } else { *b"stco" }, 0, 0);
    co.u32(u32_of(chunks.len()));
    for c in chunks {
        if spec.co64 {
            co.u64(c.2);
        } else {
            co.u32(u32::try_from(c.2).expect("offset au-delà de stco : demander co64"));
        }
    }
    stbl.child(co);
    stbl
}

fn trak(spec: &Mp4Spec, t: &TrackSpec, chunks: &[ChunkRow], fragmented: bool) -> BoxBuf {
    let mut trak = BoxBuf::new(*b"trak");
    trak.child(tkhd(spec, t, fragmented));
    if !t.edits.is_empty() {
        let mut edts = BoxBuf::new(*b"edts");
        edts.child(elst(&t.edits));
        trak.child(edts);
    }
    let mut hdlr = BoxBuf::full(*b"hdlr", 0, 0);
    hdlr.u32(0).fourcc(t.handler).zeros(12).u8(0);
    let media_header = match &t.handler {
        b"vide" => {
            let mut b = BoxBuf::full(*b"vmhd", 0, 1);
            b.zeros(8);
            b
        }
        b"soun" => {
            let mut b = BoxBuf::full(*b"smhd", 0, 0);
            b.zeros(4);
            b
        }
        _ => BoxBuf::full(*b"nmhd", 0, 0),
    };
    let mut dref = BoxBuf::full(*b"dref", 0, 0);
    dref.u32(1).child(BoxBuf::full(*b"url ", 0, 1));
    let mut dinf = BoxBuf::new(*b"dinf");
    dinf.child(dref);
    let mut minf = BoxBuf::new(*b"minf");
    minf.child(media_header)
        .child(dinf)
        .child(stbl(spec, t, chunks, fragmented));
    let mut mdia = BoxBuf::new(*b"mdia");
    mdia.child(mdhd(t, fragmented)).child(hdlr).child(minf);
    trak.child(mdia);
    trak
}

/// Durée et taille communes des échantillons.
fn uniform(samples: &[SampleSpec], what: &str) -> (u32, u32) {
    let Some(first) = samples.first() else {
        return (0, 0);
    };
    assert!(
        samples
            .iter()
            .all(|s| s.duration == first.duration && s.data.len() == first.data.len()),
        "DefaultsIn::{what} : échantillons de durées ou de tailles différentes"
    );
    (first.duration, u32_of(first.data.len()))
}

/// Drapeaux par défaut : ceux du 2e échantillon (du 1er s'il est seul).
fn default_flags(samples: &[SampleSpec]) -> u32 {
    samples.get(1).or(samples.first()).map_or(0, sample_flags)
}

fn trex(t: &TrackSpec, mode: DefaultsIn) -> BoxBuf {
    let mut b = BoxBuf::full(*b"trex", 0, 0);
    b.u32(t.track_id).u32(1);
    if mode == DefaultsIn::Trex {
        let (d, s) = uniform(&t.samples, "Trex");
        b.u32(d).u32(s).u32(default_flags(&t.samples));
    } else {
        b.u32(0).u32(0).u32(0);
    }
    b
}

fn pssh(p: &PsshSpec) -> BoxBuf {
    let mut b = BoxBuf::full(*b"pssh", u8::from(!p.kids.is_empty()), 0);
    b.bytes(&p.system);
    if !p.kids.is_empty() {
        b.u32(u32_of(p.kids.len()));
        for k in &p.kids {
            b.bytes(k);
        }
    }
    b.u32(0);
    b
}

/// Boîte `pssh` seule (octets), écrite comme par [`build`] (pour [`append_to_moov`]).
#[must_use]
pub fn pssh_box(p: &PsshSpec) -> Vec<u8> {
    pssh(p).finish()
}

fn moov(spec: &Mp4Spec, chunks: &[Vec<ChunkRow>], frag: Option<DefaultsIn>) -> Vec<u8> {
    let fragmented = frag.is_some();
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(mvhd(spec, fragmented));
    for p in &spec.pssh {
        moov.child(pssh(p));
    }
    for (t, c) in spec.tracks.iter().zip(chunks) {
        moov.child(trak(spec, t, c, fragmented));
    }
    if let Some(mode) = frag {
        let mut mvex = BoxBuf::new(*b"mvex");
        for t in &spec.tracks {
            mvex.child(trex(t, mode));
        }
        moov.child(mvex);
    }
    moov.finish()
}

/// Boîte `emsg` seule (octets, en-tête compris), écrite comme par [`build`] ; `before_fragment`
/// ignoré (recettes qui l'insèrent par [`insert_top`]).
#[must_use]
pub fn emsg_box(e: &EmsgSpec) -> Vec<u8> {
    let mut b = BoxBuf::full(*b"emsg", e.version, 0);
    if e.version == 1 {
        b.u32(e.timescale).u64(e.time).u32(e.duration).u32(e.id);
        b.bytes(e.scheme.as_bytes())
            .u8(0)
            .bytes(e.value.as_bytes())
            .u8(0);
    } else {
        b.bytes(e.scheme.as_bytes())
            .u8(0)
            .bytes(e.value.as_bytes())
            .u8(0);
        b.u32(e.timescale)
            .u32(u32::try_from(e.time & 0xFFFF_FFFF).unwrap_or(0));
        b.u32(e.duration).u32(e.id);
    }
    b.bytes(&e.data);
    b.finish()
}

/// Morceaux d'un fichier non fragmenté, dans l'ordre du `mdat` : `(piste, premier, nombre)`.
fn plan_chunks(spec: &Mp4Spec) -> Vec<(usize, usize, usize)> {
    let per_track: Vec<Vec<(usize, usize, usize)>> = spec
        .tracks
        .iter()
        .enumerate()
        .map(|(ti, t)| {
            let mut out = Vec::new();
            let mut i = 0;
            while i < t.samples.len() {
                let entry = t.samples[i].entry;
                let mut n = 1;
                while i + n < t.samples.len()
                    && n < CHUNK_SAMPLES
                    && t.samples[i + n].entry == entry
                {
                    n += 1;
                }
                out.push((ti, i, n));
                i += n;
            }
            out
        })
        .collect();
    let rounds = per_track.iter().map(Vec::len).max().unwrap_or(0);
    (0..rounds)
        .flat_map(|r| per_track.iter().filter_map(move |c| c.get(r).copied()))
        .collect()
}

/// Morceaux par piste, le `mdat` commençant ses données à `start`.
fn place_chunks(spec: &Mp4Spec, plan: &[(usize, usize, usize)], start: u64) -> Vec<Vec<ChunkRow>> {
    let mut out = vec![Vec::new(); spec.tracks.len()];
    let mut at = start;
    for &(t, first, n) in plan {
        let samples = &spec.tracks[t].samples[first..first + n];
        out[t].push((n, samples[0].entry, at));
        at += samples.iter().map(|s| u64_of(s.data.len())).sum::<u64>();
    }
    out
}

/// `traf` d'une piste : échantillons `first..first + count`, données à `data_offset` du `moof`.
fn traf(
    t: &TrackSpec,
    first: usize,
    count: usize,
    data_offset: i32,
    tfdt: Option<u64>,
    mode: DefaultsIn,
) -> BoxBuf {
    let ss = &t.samples[first..first + count];
    let mut tf_flags = 0x02_0000;
    let entry = ss[0].entry;
    if entry != 1 {
        tf_flags |= 0x02;
    }
    let defaults = match mode {
        DefaultsIn::Trun => None,
        DefaultsIn::Tfhd => {
            tf_flags |= 0x38;
            Some(default_flags(ss))
        }
        DefaultsIn::Trex => Some(default_flags(&t.samples)),
    };
    let mut tfhd = BoxBuf::full(*b"tfhd", 0, tf_flags);
    tfhd.u32(t.track_id);
    if entry != 1 {
        tfhd.u32(entry);
    }
    if mode == DefaultsIn::Tfhd {
        let (d, s) = uniform(ss, "Tfhd");
        tfhd.u32(d).u32(s).u32(default_flags(ss));
    }
    let mut traf = BoxBuf::new(*b"traf");
    traf.child(tfhd);
    if let Some(base) = tfdt {
        let mut b = BoxBuf::full(*b"tfdt", 1, 0);
        b.u64(base);
        traf.child(b);
    }
    let mut flags = 0x01;
    match defaults {
        None => flags |= 0x700,
        Some(d) => {
            if ss[1..].iter().any(|s| sample_flags(s) != d) {
                flags |= 0x400;
            } else if sample_flags(&ss[0]) != d {
                flags |= 0x04;
            }
        }
    }
    if ss.iter().any(|s| s.cts != 0) {
        flags |= 0x800;
    }
    let negative = ss.iter().any(|s| s.cts < 0);
    let mut trun = BoxBuf::full(*b"trun", u8::from(negative), flags);
    trun.u32(u32_of(count)).i32(data_offset);
    if flags & 0x04 != 0 {
        trun.u32(sample_flags(&ss[0]));
    }
    for s in ss {
        if flags & 0x100 != 0 {
            trun.u32(s.duration);
        }
        if flags & 0x200 != 0 {
            trun.u32(u32_of(s.data.len()));
        }
        if flags & 0x400 != 0 {
            trun.u32(sample_flags(s));
        }
        if flags & 0x800 != 0 {
            trun.i32(s.cts);
        }
    }
    traf.child(trun);
    traf
}

/// Temps de décodage cumulés de chaque piste (`[piste][rang]`, un de plus que d'échantillons) :
/// calcul linéaire, un fichier de 40 000 fragments se construit vite.
fn decode_starts(spec: &Mp4Spec) -> Vec<Vec<u64>> {
    spec.tracks
        .iter()
        .map(|t| {
            let mut acc = 0u64;
            let mut v = vec![0];
            v.extend(t.samples.iter().map(|s| {
                acc += u64::from(s.duration);
                acc
            }));
            v
        })
        .collect()
}

/// `moof` et `mdat` d'une paire : `(piste, premier, nombre)` par `traf` ; `tfdt` : temps de
/// décodage cumulés de chaque piste (`tfdt[piste][rang]`), `None` sans `tfdt`.
fn fragment(
    spec: &Mp4Spec,
    unit: &[(usize, usize, usize)],
    seq: usize,
    tfdt: Option<&[Vec<u64>]>,
    mode: DefaultsIn,
) -> (Vec<u8>, Vec<u8>) {
    let data: Vec<Vec<u8>> = unit
        .iter()
        .map(|&(t, first, n)| {
            spec.tracks[t].samples[first..first + n]
                .iter()
                .flat_map(|s| s.data.iter().copied())
                .collect()
        })
        .collect();
    let moof_with = |offsets: &[i32]| {
        let mut moof = BoxBuf::new(*b"moof");
        let mut mfhd = BoxBuf::full(*b"mfhd", 0, 0);
        mfhd.u32(u32_of(seq + 1));
        moof.child(mfhd);
        for (&(t, first, n), &off) in unit.iter().zip(offsets) {
            let base = tfdt.map(|d| d[t][first]);
            moof.child(traf(&spec.tracks[t], first, n, off, base, mode));
        }
        moof.finish()
    };
    let moof_len = moof_with(&vec![0; unit.len()]).len();
    let mut at = moof_len + 8;
    let offsets: Vec<i32> = data
        .iter()
        .map(|d| {
            let o = i32::try_from(at).expect("data_offset au-delà de 31 bits");
            at += d.len();
            o
        })
        .collect();
    let mut mdat = BoxBuf::new(*b"mdat");
    for d in &data {
        mdat.bytes(d);
    }
    (moof_with(&offsets), mdat.finish())
}

fn sidx_box(t: &TrackSpec, first: usize, count: usize, referenced: usize) -> Vec<u8> {
    let ss = &t.samples[first..first + count];
    let base = media_duration(&t.samples[..first]);
    let earliest = ss
        .iter()
        .scan(base, |dts, s| {
            let p = i128::from(*dts) + i128::from(s.cts);
            *dts += u64::from(s.duration);
            Some(p)
        })
        .min()
        .unwrap_or(0);
    let mut b = BoxBuf::full(*b"sidx", 1, 0);
    b.u32(t.track_id)
        .u32(t.timescale)
        .u64(u64::try_from(earliest).unwrap_or(0))
        .u64(0)
        .u16(0)
        .u16(1);
    b.u32(u32_of(referenced) & 0x7FFF_FFFF);
    b.u32(u32::try_from(media_duration(ss)).unwrap_or(u32::MAX));
    // SAP : type 1 si le 1er échantillon (synchrone, donc point d'accès fermé) est aussi le
    // premier présenté, type 2 si des images de tête (décodables) le précèdent ; sinon aucun.
    let first_pts = i128::from(base) + i128::from(ss[0].cts);
    let sap = match (ss[0].sync, first_pts == earliest) {
        (true, true) => 0x9000_0000,
        (true, false) => 0xA000_0000,
        _ => 0,
    };
    b.u32(sap);
    b.finish()
}

/// Référence de données d'un [`sidx_tree`] : `size` octets (une boîte `mdat` de cette taille,
/// en-tête compris, au moins 8), sa durée en unités du `timescale`, son type de SAP (0 : ne
/// commence pas par un SAP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidxLeaf {
    pub size: u32,
    pub duration: u32,
    pub sap_type: u8,
}

/// Champ SAP d'une référence : `starts_with_SAP`, `SAP_type`, `SAP_delta_time` nul.
fn sap_field(sap_type: u8) -> u32 {
    if sap_type == 0 {
        0
    } else {
        0x8000_0000 | (u32::from(sap_type & 7) << 28)
    }
}

/// `sidx` (version 1, `first_offset` nul) de références `(is_sidx, taille, durée, SAP)`.
fn sidx_v1(
    reference_id: u32,
    timescale: u32,
    earliest: u64,
    refs: &[(bool, u32, u32, u8)],
) -> Vec<u8> {
    let mut b = BoxBuf::full(*b"sidx", 1, 0);
    b.u32(reference_id)
        .u32(timescale)
        .u64(earliest)
        .u64(0)
        .u16(0)
        .u16(u16::try_from(refs.len()).expect("au plus 65 535 références"));
    for &(is_sidx, size, duration, sap) in refs {
        b.u32(u32::from(is_sidx) << 31 | (size & 0x7FFF_FFFF))
            .u32(duration)
            .u32(sap_field(sap));
    }
    b.finish()
}

/// Index `sidx` à deux niveaux suivi de ses données : un `sidx` de tête (version 1) dont la
/// référence `k` (vers un `sidx`) couvre le `sidx` fils du groupe `groups[k]` et les `mdat` de
/// ses feuilles, écrits juste après lui ; chaque fils référence ses feuilles (durées, SAP), son
/// `earliest_presentation_time` est `earliest_pt` plus la durée des groupes précédents. Les
/// références de tête prennent le SAP de la 1re feuille du groupe. Rend les octets, à placer
/// après l'init d'un fichier `SegmentBase` (le `sidx` de tête en premier).
///
/// # Panics
/// Feuille de moins de 8 octets, groupe de plus de 65 535 feuilles, tailles ou durées au-delà de
/// 31 et 32 bits.
#[must_use]
pub fn sidx_tree(
    reference_id: u32,
    timescale: u32,
    earliest_pt: u64,
    groups: &[Vec<SidxLeaf>],
) -> Vec<u8> {
    let mut body = Vec::new();
    let mut top = Vec::new();
    let mut at = earliest_pt;
    for g in groups {
        let refs: Vec<_> = g
            .iter()
            .map(|l| (false, l.size, l.duration, l.sap_type))
            .collect();
        let child = sidx_v1(reference_id, timescale, at, &refs);
        let mut size = u64_of(child.len());
        let mut duration = 0u64;
        body.extend(child);
        for l in g {
            assert!(l.size >= 8, "feuille d'au moins 8 octets");
            let mut m = BoxBuf::new(*b"mdat");
            m.zeros(l.size as usize - 8);
            body.extend(m.finish());
            size += u64::from(l.size);
            duration += u64::from(l.duration);
        }
        at += duration;
        top.push((
            true,
            u32::try_from(size).expect("taille sur 31 bits"),
            u32::try_from(duration).expect("durée sur 32 bits"),
            g.first().map_or(0, |l| l.sap_type),
        ));
    }
    let mut out = sidx_v1(reference_id, timescale, earliest_pt, &top);
    out.extend(body);
    out
}

/// Fichier décrit par `spec` (voir le module).
///
/// # Panics
/// Taille d'échantillon hors de `stz2` (16 bits), offset hors de `stco` sans `co64`,
/// `samples_per_fragment` nul, échantillons non uniformes avec `DefaultsIn::Tfhd`/`Trex`.
#[must_use]
pub fn build(spec: &Mp4Spec) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some((major, brands)) = &spec.ftyp {
        out.extend(ftyp_like(*b"ftyp", *major, brands));
    }
    match &spec.layout {
        Layout::MoovFirst | Layout::MoovLast => {
            let plan = plan_chunks(spec);
            let emsgs: Vec<u8> = spec.emsg.iter().flat_map(emsg_box).collect();
            let mut mdat = BoxBuf::new(*b"mdat");
            for &(t, first, n) in &plan {
                for s in &spec.tracks[t].samples[first..first + n] {
                    mdat.bytes(&s.data);
                }
            }
            let mdat = mdat.finish();
            if spec.layout == Layout::MoovFirst {
                let probe = moov(spec, &place_chunks(spec, &plan, 0), None).len();
                let start = u64_of(out.len() + probe + emsgs.len() + 8);
                out.extend(moov(spec, &place_chunks(spec, &plan, start), None));
                out.extend(emsgs);
                out.extend(mdat);
            } else {
                let start = u64_of(out.len() + emsgs.len() + 8);
                out.extend(emsgs);
                out.extend(mdat);
                out.extend(moov(spec, &place_chunks(spec, &plan, start), None));
            }
        }
        Layout::Fragmented {
            samples_per_fragment,
            sidx,
            styp,
            tfdt,
            one_track_per_fragment,
            defaults_in,
        } => {
            let n = usize::try_from(*samples_per_fragment).unwrap_or(usize::MAX);
            assert!(n > 0, "samples_per_fragment nul");
            out.extend(moov(
                spec,
                &vec![Vec::new(); spec.tracks.len()],
                Some(*defaults_in),
            ));
            let rounds = spec
                .tracks
                .iter()
                .map(|t| t.samples.len().div_ceil(n))
                .max()
                .unwrap_or(0);
            let mut units: Vec<Vec<(usize, usize, usize)>> = Vec::new();
            for k in 0..rounds {
                let present: Vec<(usize, usize, usize)> = spec
                    .tracks
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| k * n < t.samples.len())
                    .map(|(ti, t)| (ti, k * n, n.min(t.samples.len() - k * n)))
                    .collect();
                if *one_track_per_fragment {
                    units.extend(present.into_iter().map(|p| vec![p]));
                } else if !present.is_empty() {
                    units.push(present);
                }
            }
            let starts = decode_starts(spec);
            for (f, unit) in units.iter().enumerate() {
                let (moof, mdat) = fragment(
                    spec,
                    unit,
                    f,
                    tfdt.then_some(starts.as_slice()),
                    *defaults_in,
                );
                let emsgs: Vec<u8> = spec
                    .emsg
                    .iter()
                    .filter(|e| usize::try_from(e.before_fragment) == Ok(f))
                    .flat_map(emsg_box)
                    .collect();
                if let Some(brands) = styp {
                    let major = brands.first().copied().unwrap_or(*b"msdh");
                    out.extend(ftyp_like(*b"styp", major, brands));
                }
                if *sidx {
                    let (t, first, count) = unit[0];
                    let referenced = emsgs.len() + moof.len() + mdat.len();
                    out.extend(sidx_box(&spec.tracks[t], first, count, referenced));
                }
                out.extend(emsgs);
                out.extend(moof);
                out.extend(mdat);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Flux élémentaires
// ---------------------------------------------------------------------------------------------

fn nal_type(codec: Codec, first: u8) -> u8 {
    match codec {
        Codec::H264 => first & 0x1F,
        Codec::Hevc => (first >> 1) & 0x3F,
        Codec::Mpeg2 => first,
    }
}

fn is_param_set(codec: Codec, t: u8) -> bool {
    match codec {
        Codec::H264 => matches!(t, 7 | 8),
        Codec::Hevc => matches!(t, 32..=34),
        Codec::Mpeg2 => false,
    }
}

/// `chroma_format_idc`, `bit_depth_luma_minus8`, `bit_depth_chroma_minus8` d'un SPS H.264 (profils
/// High et au-delà).
fn h264_formats(sps: &[u8]) -> Option<(u8, u8, u8)> {
    let r = ma_bits::rbsp(sps.get(1..)?);
    let mut br = ma_bits::BitReader::new(&r.data);
    br.skip(24).ok()?;
    br.ue().ok()?;
    let chroma = br.ue().ok()?;
    if chroma == 3 {
        br.flag().ok()?;
    }
    let luma = br.ue().ok()?;
    let chroma_depth = br.ue().ok()?;
    Some((
        u8::try_from(chroma).ok()?,
        u8::try_from(luma).ok()?,
        u8::try_from(chroma_depth).ok()?,
    ))
}

fn push_sets(out: &mut Vec<u8>, sets: &[&Vec<u8>]) {
    for s in sets {
        out.extend(
            u16::try_from(s.len())
                .expect("jeu de paramètres trop long")
                .to_be_bytes(),
        );
        out.extend(s.iter());
    }
}

fn avcc(params: &[Vec<u8>], length_size: u8) -> Vec<u8> {
    let of = |t: u8| -> Vec<&Vec<u8>> { params.iter().filter(|p| p[0] & 0x1F == t).collect() };
    let (sps, pps) = (of(7), of(8));
    let s0 = sps.first().expect("flux H.264 sans SPS");
    let mut c = vec![1, s0[1], s0[2], s0[3], 0xFC | (length_size - 1)];
    c.push(0xE0 | u8::try_from(sps.len()).expect("trop de SPS"));
    push_sets(&mut c, &sps);
    c.push(u8::try_from(pps.len()).expect("trop de PPS"));
    push_sets(&mut c, &pps);
    if matches!(s0[1], 100 | 110 | 122 | 144)
        && let Some((chroma, luma, chroma_depth)) = h264_formats(s0)
    {
        c.extend([0xFC | chroma, 0xF8 | luma, 0xF8 | chroma_depth, 0]);
    }
    c
}

/// Champs du `hvcC` lus dans le SPS : octets du `profile_tier_level` général (12), sous-couches,
/// `temporal_id_nesting`, `chroma_format_idc`, profondeurs.
struct HevcSps {
    id: u32,
    general: [u8; 12],
    sub_layers: u8,
    nesting: bool,
    chroma: u8,
    luma: u8,
    chroma_depth: u8,
}

fn hevc_sps(sps: &[u8]) -> Option<HevcSps> {
    let r = ma_bits::rbsp(sps.get(2..)?);
    let mut br = ma_bits::BitReader::new(&r.data);
    br.skip(4).ok()?;
    let max_sub = u8::try_from(br.u(3).ok()?).ok()?;
    let nesting = br.flag().ok()?;
    let mut general = [0u8; 12];
    for g in &mut general {
        *g = u8::try_from(br.u(8).ok()?).ok()?;
    }
    let mut present = Vec::new();
    for _ in 0..max_sub {
        present.push((br.flag().ok()?, br.flag().ok()?));
    }
    if max_sub > 0 {
        br.skip(2 * u64::from(8 - max_sub)).ok()?;
    }
    for (profile, level) in present {
        if profile {
            br.skip(88).ok()?;
        }
        if level {
            br.skip(8).ok()?;
        }
    }
    let id = br.ue().ok()?;
    let chroma = br.ue().ok()?;
    if chroma == 3 {
        br.flag().ok()?;
    }
    br.ue().ok()?;
    br.ue().ok()?;
    if br.flag().ok()? {
        for _ in 0..4 {
            br.ue().ok()?;
        }
    }
    let luma = br.ue().ok()?;
    let chroma_depth = br.ue().ok()?;
    Some(HevcSps {
        id,
        general,
        sub_layers: max_sub + 1,
        nesting,
        chroma: u8::try_from(chroma).ok()?,
        luma: u8::try_from(luma).ok()?,
        chroma_depth: u8::try_from(chroma_depth).ok()?,
    })
}

fn hvcc(params: &[Vec<u8>], length_size: u8) -> Vec<u8> {
    let of = |t: u8| -> Vec<&Vec<u8>> {
        params
            .iter()
            .filter(|p| nal_type(Codec::Hevc, p[0]) == t)
            .collect()
    };
    let sets = [(32u8, of(32)), (33, of(33)), (34, of(34))];
    let s0 = sets[1].1.first().expect("flux HEVC sans SPS");
    let info = hevc_sps(s0).expect("SPS HEVC illisible");
    let mut c = vec![1];
    c.extend(info.general);
    c.extend([0xF0, 0x00, 0xFC]);
    c.extend([
        0xFC | info.chroma,
        0xF8 | info.luma,
        0xF8 | info.chroma_depth,
        0,
        0,
    ]);
    c.push((info.sub_layers << 3) | (u8::from(info.nesting) << 2) | (length_size - 1));
    let arrays: Vec<&(u8, Vec<&Vec<u8>>)> = sets.iter().filter(|s| !s.1.is_empty()).collect();
    c.push(u8::try_from(arrays.len()).unwrap_or(0));
    for (t, list) in arrays {
        c.push(0x80 | t);
        c.extend(
            u16::try_from(list.len())
                .expect("trop de jeux")
                .to_be_bytes(),
        );
        push_sets(&mut c, list);
    }
    c
}

/// Clé de présentation de chaque AU : `(période, ordre)`, la période changeant à chaque remise à
/// zéro (IDR, BLA ; en-tête de GOP MPEG-2). `None` si une clé manque.
fn presentation_keys(codec: Codec, aus: &[&[u8]], resets: &[bool]) -> Option<Vec<(u32, i64)>> {
    let mut period = 0u32;
    let mut keys = Vec::with_capacity(aus.len());
    let mut walker = ma_es::PocWalker::new(codec, &[]);
    for (i, (au, &reset)) in aus.iter().zip(resets).enumerate() {
        if i > 0 && reset {
            period += 1;
        }
        let order = if codec == Codec::Mpeg2 {
            let pic = au.windows(4).position(|w| w == [0, 0, 1, 0])?;
            let b = au.get(pic + 4..pic + 6)?;
            (i64::from(b[0]) << 2) | i64::from(b[1] >> 6)
        } else {
            i64::from(walker.next(au)?)
        };
        keys.push((period, order));
    }
    Some(keys)
}

/// Point d'accès fermé (marqué synchrone) : H.264 IDR ; HEVC IDR et BLA sans RASL (types 17 à
/// 20) ; MPEG-2 image I d'un GOP fermé. Un CRA HEVC, un BLA à RASL ou une image I de GOP ouvert
/// (SAP de type 3, dont les images de tête ne se décodent pas) ne le sont pas, si bien qu'un
/// échantillon synchrone est un SAP de type 1 ou 2 (voir le `sidx`).
fn closed_rap(codec: Codec, meta: &ma_es::AuMeta) -> bool {
    use ma_es::RapClass;
    match codec {
        Codec::H264 => meta.rap == RapClass::Idr,
        Codec::Hevc => {
            matches!(meta.rap, RapClass::Idr | RapClass::Bla)
                && (17..=20).contains(&meta.first_vcl_type)
        }
        Codec::Mpeg2 => matches!(
            meta.rap,
            RapClass::Intra {
                closed_gop: true,
                ..
            }
        ),
    }
}

/// Identifiant d'un jeu de paramètres (`(type, id)`), pour refuser deux contenus sous le même.
fn param_id(codec: Codec, nal: &[u8]) -> Option<(u8, u32)> {
    let t = nal_type(codec, nal[0]);
    let id = match (codec, t) {
        (Codec::H264, 7) => {
            let r = ma_bits::rbsp(nal.get(1..)?);
            let mut br = ma_bits::BitReader::new(&r.data);
            br.skip(24).ok()?;
            br.ue().ok()?
        }
        (Codec::H264, 8) | (Codec::Hevc, 34) => {
            let r = ma_bits::rbsp(nal.get(usize::from(codec == Codec::Hevc) + 1..)?);
            ma_bits::BitReader::new(&r.data).ue().ok()?
        }
        (Codec::Hevc, 32) => u32::from(nal.get(2)? >> 4),
        (Codec::Hevc, 33) => hevc_sps(nal)?.id,
        _ => return None,
    };
    Some((t, id))
}

/// AU d'un ES Annex B (corpus `es_h264`, `es_hevc`, `es_mpeg2`) en échantillons à longueur
/// préfixée (`length_size` : 1, 2 ou 4) et enregistrement de configuration (`avcC`/`hvcC` ; vide
/// pour MPEG-2), durées constantes `duration`.
///
/// Les jeux de paramètres (H.264 SPS, PPS ; HEVC VPS, SPS, PPS) passent dans la configuration
/// (chaque contenu distinct une fois, dans l'ordre du flux) et sont retirés des échantillons ;
/// les autres unités (AUD, SEI, tranches) restent, dans l'ordre, sans leurs zéros de fin.
/// MPEG-2 : l'AU telle quelle. `sync` : point d'accès fermé (H.264 IDR ; HEVC IDR, BLA sans
/// RASL ; MPEG-2 image I de GOP fermé), jamais un CRA ni une image I de GOP ouvert. `cts` : rang de présentation (POC en H.264 et HEVC,
/// `temporal_reference` en MPEG-2) moins rang de décodage, plus le retard qui rend tous les
/// décalages positifs, fois `duration` ; 0 partout si un rang manque.
///
/// # Panics
/// `length_size` autre que 1, 2 ou 4 ; unité trop longue pour `length_size` ; flux sans SPS
/// (H.264, HEVC) ; deux jeux de même type et même identifiant au contenu différent (un seul
/// enregistrement de configuration ne peut pas les porter : construire deux entrées).
#[must_use]
pub fn es_samples(
    annexb: &[u8],
    codec: Codec,
    length_size: u8,
    duration: u32,
) -> (Vec<u8>, Vec<SampleSpec>) {
    use ma_es::RapClass;
    assert!(
        matches!(length_size, 1 | 2 | 4),
        "length_size {length_size} : 1, 2 ou 4"
    );
    let mut framer = ma_es::framer(codec);
    let mut bounds = Vec::new();
    framer.push(annexb, &mut bounds);
    framer.finish(&mut bounds);
    let aus: Vec<&[u8]> = bounds
        .iter()
        .map(|b| {
            let start = usize::try_from(b.start).expect("offset d'AU");
            let end = usize::try_from(b.end).expect("offset d'AU");
            &annexb[start..end]
        })
        .collect();
    let mut params: Vec<Vec<u8>> = Vec::new();
    let mut samples = Vec::with_capacity(aus.len());
    let max_len = 1usize << (8 * u32::from(length_size));
    for (au, b) in aus.iter().zip(&bounds) {
        let data = if codec == Codec::Mpeg2 {
            au.to_vec()
        } else {
            let mut d = Vec::with_capacity(au.len());
            for (_, nal) in crate::annexb_units(au, true) {
                if nal.is_empty() {
                    continue;
                }
                if is_param_set(codec, nal_type(codec, nal[0])) {
                    if !params.iter().any(|p| p == nal) {
                        let id = param_id(codec, nal);
                        assert!(
                            id.is_none() || params.iter().all(|p| param_id(codec, p) != id),
                            "jeu de paramètres {id:?} (type, id) repris avec un autre contenu : \
                             un avcC/hvcC ne peut pas le porter, construire deux entrées"
                        );
                        params.push(nal.to_vec());
                    }
                    continue;
                }
                assert!(
                    nal.len() < max_len,
                    "unité de {} octets : trop longue pour length_size {length_size}",
                    nal.len()
                );
                d.extend(&nal.len().to_be_bytes()[8 - usize::from(length_size)..]);
                d.extend_from_slice(nal);
            }
            d
        };
        samples.push(SampleSpec {
            data,
            duration,
            cts: 0,
            sync: closed_rap(codec, &b.meta),
            entry: 1,
        });
    }
    let resets: Vec<bool> = match codec {
        Codec::H264 => bounds.iter().map(|b| b.meta.rap == RapClass::Idr).collect(),
        Codec::Hevc => bounds
            .iter()
            .map(|b| matches!(b.meta.rap, RapClass::Idr | RapClass::Bla))
            .collect(),
        Codec::Mpeg2 => aus
            .iter()
            .map(|au| au.windows(4).any(|w| w == [0, 0, 1, 0xB8]))
            .collect(),
    };
    if let Some(keys) = presentation_keys(codec, &aus, &resets) {
        let mut order: Vec<usize> = (0..keys.len()).collect();
        order.sort_by_key(|&i| keys[i]);
        let mut rank = vec![0i64; keys.len()];
        for (r, &i) in (0i64..).zip(&order) {
            rank[i] = r;
        }
        let delay = (0i64..)
            .zip(&rank)
            .map(|(i, r)| i - r)
            .max()
            .unwrap_or(0)
            .max(0);
        for ((i, s), r) in (0i64..).zip(&mut samples).zip(&rank) {
            s.cts = i32::try_from((r + delay - i) * i64::from(duration))
                .expect("décalage de composition au-delà de 32 bits");
        }
    }
    let config = match codec {
        Codec::H264 => avcc(&params, length_size),
        Codec::Hevc => hvcc(&params, length_size),
        Codec::Mpeg2 => Vec::new(),
    };
    (config, samples)
}

// ---------------------------------------------------------------------------------------------
// Réécriture
// ---------------------------------------------------------------------------------------------

pub(crate) fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

pub(crate) fn be64(b: &[u8], at: usize) -> u64 {
    (u64::from(be32(b, at)) << 32) | u64::from(be32(b, at + 4))
}

fn patch_u64(bytes: &mut [u8], at: usize, v: u64) {
    bytes[at..at + 8].copy_from_slice(&v.to_be_bytes());
}

/// `(type, en-tête, taille)` de la boîte à `at`, bornée par `end` ; `None` si illisible.
pub(crate) fn read_head(b: &[u8], at: usize, end: usize) -> Option<(FourCc, usize, usize)> {
    if at.checked_add(8)? > end {
        return None;
    }
    let kind: FourCc = b[at + 4..at + 8].try_into().ok()?;
    let (hdr, size) = match be32(b, at) {
        0 => (8, end - at),
        1 => {
            if at + 16 > end {
                return None;
            }
            (16, usize::try_from(be64(b, at + 8)).ok()?)
        }
        s => (8, usize::try_from(s).ok()?),
    };
    (size >= hdr && at.checked_add(size)? <= end).then_some((kind, hdr, size))
}

fn header_len(b: &[u8], at: usize) -> usize {
    if be32(b, at) == 1 { 16 } else { 8 }
}

/// Octets à sauter dans le corps d'un conteneur connu avant ses filles.
pub(crate) fn child_skip(b: &[u8], body: usize, kind: FourCc) -> Option<usize> {
    Some(match &kind {
        b"moov" | b"trak" | b"mdia" | b"minf" | b"dinf" | b"stbl" | b"edts" | b"mvex" | b"moof"
        | b"traf" | b"mfra" | b"udta" | b"sinf" | b"schi" | b"wave" | b"tref" => 0,
        b"meta" => 4,
        b"stsd" | b"dref" | b"evte" => 8,
        b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"mp4v" | b"encv" => 78,
        b"mp4a" | b"enca" | b"ac-3" | b"ec-3" => {
            match b
                .get(body + 8..body + 10)
                .map(|v| u16::from_be_bytes([v[0], v[1]]))
            {
                Some(1) => 44,
                Some(2) => 64,
                _ => 28,
            }
        }
        _ => return None,
    })
}

fn find_in(b: &[u8], start: usize, end: usize, path: &[FourCc], out: &mut Vec<(usize, usize)>) {
    let Some((want, rest)) = path.split_first() else {
        return;
    };
    let mut at = start;
    while let Some((kind, hdr, size)) = read_head(b, at, end) {
        if kind == *want {
            if rest.is_empty() {
                out.push((at, size));
            } else if let Some(skip) = child_skip(b, at + hdr, kind) {
                let body = at + hdr + skip;
                if body <= at + size {
                    find_in(b, body, at + size, rest, out);
                }
            }
        }
        at += size;
    }
}

/// Boîtes du premier niveau : `(offset, type, taille)` ; s'arrête à la première taille
/// illisible.
#[must_use]
pub fn top_level(bytes: &[u8]) -> Vec<(usize, FourCc, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some((kind, _, size)) = read_head(bytes, at, bytes.len()) {
        out.push((at, kind, size));
        at += size;
    }
    out
}

/// `(offset, taille)` des boîtes au chemin `path` (types depuis le premier niveau), à travers
/// les conteneurs connus seulement.
#[must_use]
pub fn find_boxes(bytes: &[u8], path: &[FourCc]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    find_in(bytes, 0, bytes.len(), path, &mut out);
    out
}

/// Après une insertion de `len` octets à `at` : entrées de `stco`/`co64`, `base_data_offset`
/// explicites des `tfhd` et `data_offset` des `trun` corrigés pour désigner les mêmes octets.
fn shift_offsets(bytes: &mut [u8], at: usize, len: usize) {
    let stbl = [*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl"];
    let (at64, len64) = (u64_of(at), u64_of(len));
    for wide in [false, true] {
        let mut path = stbl.to_vec();
        path.push(if wide { *b"co64" } else { *b"stco" });
        for (o, size) in find_boxes(bytes, &path) {
            let body = o + header_len(bytes, o);
            let count = usize::try_from(be32(bytes, body + 4)).unwrap_or(0);
            let width = if wide { 8 } else { 4 };
            for i in 0..count {
                let p = body + 8 + width * i;
                if p + width > o + size {
                    break;
                }
                if wide {
                    let v = be64(bytes, p);
                    if v >= at64 {
                        patch_u64(bytes, p, v + len64);
                    }
                } else {
                    let v = be32(bytes, p);
                    if u64::from(v) >= at64 {
                        let shifted = u32::try_from(u64::from(v) + len64)
                            .expect("offset décalé au-delà de stco");
                        patch_u32(bytes, p, shifted);
                    }
                }
            }
        }
    }
    // `moof` : base de chaque `traf` dans les anciennes coordonnées (`base_data_offset`
    // explicite, sinon début du `moof`) ; une base explicite à partir de `at` est décalée, et le
    // `data_offset` de chaque `trun` l'est de l'écart entre le décalage de sa cible et celui de
    // sa base (cible = base + `data_offset`).
    let shift = |x: i64| -> i64 {
        if x >= i64::try_from(at64).unwrap_or(i64::MAX) {
            i64::try_from(len64).unwrap_or(0)
        } else {
            0
        }
    };
    let moofs: Vec<(usize, usize)> = top_level(bytes)
        .into_iter()
        .filter(|t| t.1 == *b"moof")
        .map(|t| (t.0, t.2))
        .collect();
    for (m, msize) in moofs {
        // Les boîtes placées à partir de `at` ont avancé de `len`.
        let m_old = if m >= at + len { m - len } else { m };
        let mut trafs = Vec::new();
        find_in(bytes, m, m + msize, &[*b"moof", *b"traf"], &mut trafs);
        for (t, tsize) in trafs {
            let mut found = Vec::new();
            find_in(bytes, t, t + tsize, &[*b"traf", *b"tfhd"], &mut found);
            let mut base = i64::try_from(m_old).unwrap_or(i64::MAX);
            if let Some(&(h, _)) = found.first() {
                let body = h + header_len(bytes, h);
                if be32(bytes, body) & 1 != 0 {
                    let explicit = be64(bytes, body + 8);
                    base = i64::try_from(explicit).unwrap_or(i64::MAX);
                    let moved = u64::try_from(shift(base)).unwrap_or(0);
                    patch_u64(bytes, body + 8, explicit + moved);
                }
            }
            let mut truns = Vec::new();
            find_in(bytes, t, t + tsize, &[*b"traf", *b"trun"], &mut truns);
            for (r, _) in truns {
                let body = r + header_len(bytes, r);
                if be32(bytes, body) & 1 == 0 {
                    continue;
                }
                let off = i64::from(i32::from_be_bytes(
                    bytes[body + 8..body + 12].try_into().unwrap_or([0; 4]),
                ));
                let delta = shift(base + off) - shift(base);
                if delta != 0 {
                    let shifted =
                        i32::try_from(off + delta).expect("data_offset décalé au-delà de 31 bits");
                    bytes[body + 8..body + 12].copy_from_slice(&shifted.to_be_bytes());
                }
            }
        }
    }
}

/// Insère `b` à l'offset `at` (limite de boîte du premier niveau) ; offsets décalés (voir le
/// module).
///
/// # Panics
/// `at` au-delà de `bytes`.
pub fn insert_top(bytes: &mut Vec<u8>, at: usize, b: &[u8]) {
    assert!(at <= bytes.len(), "insertion au-delà de la fin");
    bytes.splice(at..at, b.iter().copied());
    shift_offsets(bytes, at, b.len());
}

/// Écrit `v` en gros-boutiste à `at`.
///
/// # Panics
/// `at + 4` au-delà de `bytes`.
pub fn patch_u32(bytes: &mut [u8], at: usize, v: u32) {
    bytes[at..at + 4].copy_from_slice(&v.to_be_bytes());
}

fn swap_id(bytes: &mut [u8], pos: usize, end: usize, from: u32, to: u32) -> usize {
    if pos + 4 <= end && be32(bytes, pos) == from {
        patch_u32(bytes, pos, to);
        1
    } else {
        0
    }
}

/// Offset de `mvhd.next_track_ID` (après les temps, `timescale`, durée, `rate`, `volume`,
/// réservés, matrice et `pre_defined`).
fn next_track_id_at(bytes: &[u8]) -> Option<usize> {
    let (o, size) = *find_boxes(bytes, &[*b"moov", *b"mvhd"]).first()?;
    let body = o + header_len(bytes, o);
    let at = body + if bytes.get(body)? == &1 { 108 } else { 96 };
    (at + 4 <= o + size).then_some(at)
}

/// `mvhd.next_track_ID` du premier `moov` ; `None` sans `mvhd` lisible.
#[must_use]
pub fn next_track_id(bytes: &[u8]) -> Option<u32> {
    next_track_id_at(bytes).map(|at| be32(bytes, at))
}

/// Porte `mvhd.next_track_ID` au plus grand `track_ID` des `tkhd` plus 1 s'il ne le dépasse pas
/// (sortie fragmentée de `FFmpeg` 6.1 : nombre de pistes) ; rend la nouvelle valeur, `None` si
/// rien n'a changé (ou sans `mvhd`).
pub fn fix_next_track_id(bytes: &mut [u8]) -> Option<u32> {
    let at = next_track_id_at(bytes)?;
    let max = find_boxes(bytes, &[*b"moov", *b"trak", *b"tkhd"])
        .into_iter()
        .map(|(o, _)| {
            let body = o + header_len(bytes, o);
            let times = if bytes.get(body) == Some(&1) { 16 } else { 8 };
            be32(bytes, body + 4 + times)
        })
        .max()
        .unwrap_or(0);
    if be32(bytes, at) > max {
        return None;
    }
    let next = max.saturating_add(1);
    patch_u32(bytes, at, next);
    Some(next)
}

/// Remplace l'identifiant de piste `from` par `to` dans `tkhd`, `trex`, `tfhd` et les listes de
/// `tref` ; rend le nombre de champs changés. Si un champ a changé, `mvhd.next_track_ID` est
/// porté à `to + 1` s'il ne le dépasse pas déjà (14496-12 §8.2.2.3), sans compter dans le total.
pub fn set_track_id(bytes: &mut [u8], from: u32, to: u32) -> usize {
    let n = swap_track_ids(bytes, from, to);
    if n > 0
        && let Some(at) = next_track_id_at(bytes)
        && be32(bytes, at) <= to
    {
        patch_u32(bytes, at, to.saturating_add(1));
    }
    n
}

fn swap_track_ids(bytes: &mut [u8], from: u32, to: u32) -> usize {
    let mut n = 0;
    for (o, size) in find_boxes(bytes, &[*b"moov", *b"trak", *b"tkhd"]) {
        let body = o + header_len(bytes, o);
        let times = if bytes.get(body) == Some(&1) { 16 } else { 8 };
        n += swap_id(bytes, body + 4 + times, o + size, from, to);
    }
    for path in [
        [*b"moov", *b"mvex", *b"trex"],
        [*b"moof", *b"traf", *b"tfhd"],
    ] {
        for (o, size) in find_boxes(bytes, &path) {
            let body = o + header_len(bytes, o);
            n += swap_id(bytes, body + 4, o + size, from, to);
        }
    }
    for (o, size) in find_boxes(bytes, &[*b"moov", *b"trak", *b"tref"]) {
        let mut c = o + header_len(bytes, o);
        while let Some((_, hdr, csize)) = read_head(bytes, c, o + size) {
            for p in (c + hdr..c + csize).step_by(4) {
                n += swap_id(bytes, p, c + csize, from, to);
            }
            c += csize;
        }
    }
    n
}

/// Ajoute `delta` au `baseMediaDecodeTime` de chaque `tfdt` du `moof` de rang `fragment` (à
/// partir de 0), modulo la largeur du champ.
///
/// # Panics
/// Pas de `moof` de ce rang.
pub fn shift_tfdt(bytes: &mut [u8], fragment: usize, delta: i64) {
    let (m, _, size) = top_level(bytes)
        .into_iter()
        .filter(|t| t.1 == *b"moof")
        .nth(fragment)
        .unwrap_or_else(|| panic!("pas de moof de rang {fragment}"));
    let mut found = Vec::new();
    find_in(
        bytes,
        m,
        m + size,
        &[*b"moof", *b"traf", *b"tfdt"],
        &mut found,
    );
    for (o, _) in found {
        let body = o + header_len(bytes, o);
        if bytes[body] == 1 {
            let v = be64(bytes, body + 4).wrapping_add_signed(delta);
            patch_u64(bytes, body + 4, v);
        } else {
            let v = u64::from(be32(bytes, body + 4)).wrapping_add_signed(delta) & 0xFFFF_FFFF;
            patch_u32(bytes, body + 4, u32::try_from(v).unwrap_or(0));
        }
    }
}

/// Écarte les données du 1er fragment : `gap` octets de boîte `free` (au moins 8) entre son `moof` et
/// son `mdat`, `data_offset` de chaque `trun` avancé d'autant.
///
/// # Panics
/// `moof` ou `trun` introuvable, `trun` sans `data_offset`, `gap` trop petit.
pub fn push_media(bytes: &mut Vec<u8>, gap: u32) {
    assert!(gap >= 8, "boîte free d'au moins 8 octets");
    let (m, _, size) = top_level(bytes)
        .into_iter()
        .find(|t| t.1 == *b"moof")
        .expect("moof");
    let mut found = Vec::new();
    let path = [*b"moof", *b"traf", *b"trun"];
    find_in(bytes, m, m + size, &path, &mut found);
    assert!(!found.is_empty(), "trun");
    for (o, _) in found {
        assert_ne!(be32(bytes, o + 8) & 1, 0, "trun sans data_offset");
        let at = be32(bytes, o + 16) + gap;
        patch_u32(bytes, o + 16, at);
    }
    let mut free = vec![0; gap as usize];
    free[..4].copy_from_slice(&gap.to_be_bytes());
    free[4..8].copy_from_slice(b"free");
    let end = m + size;
    bytes.splice(end..end, free);
}

/// Retire le 1er échantillon du 1er `trun` du `moof` de rang `fragment`, sans changer aucune taille :
/// lignes de la table décalées (la dernière place reste, hors du compte), `data_offset` avancé, octets
/// laissés sans référence dans le `mdat`. Le `tfdt` et `first_sample_flags` sont gardés : un segment
/// dont l'IDR de tête est ainsi retiré commence par l'image suivante, encore dite synchrone.
///
/// # Panics
/// `moof` ou `trun` introuvable ; `trun` sans `data_offset`, sans taille par échantillon, ou vide.
pub fn drop_first_sample(bytes: &mut [u8], fragment: usize) {
    let (m, _, size) = top_level(bytes)
        .into_iter()
        .filter(|t| t.1 == *b"moof")
        .nth(fragment)
        .unwrap_or_else(|| panic!("pas de moof de rang {fragment}"));
    let mut found = Vec::new();
    let path = [*b"moof", *b"traf", *b"trun"];
    find_in(bytes, m, m + size, &path, &mut found);
    let body = found.first().expect("trun").0 + 8;
    let flags = be32(bytes, body);
    let has = |bit: u32| flags & bit != 0;
    assert!(
        has(0x1) && has(0x200),
        "trun {flags:#x} sans offset ou sans tailles"
    );
    let n = be32(bytes, body + 4) as usize;
    assert_ne!(n, 0, "trun vide");
    let rows = body + 12 + if has(0x4) { 4 } else { 0 };
    let width = 4 * [0x100, 0x200, 0x400, 0x800]
        .iter()
        .filter(|b| has(**b))
        .count();
    let dropped = be32(bytes, rows + if has(0x100) { 4 } else { 0 });
    bytes.copy_within(rows + width..rows + n * width, rows);
    patch_u32(bytes, body + 4, u32::try_from(n - 1).expect("compte"));
    let at = be32(bytes, body + 8) + dropped;
    patch_u32(bytes, body + 8, at);
}

/// Ajoute `b` à la fin du corps du `moov` et corrige sa taille ; offsets décalés (voir le
/// module).
///
/// # Panics
/// Pas de `moov`, ou `moov` à taille nulle (« jusqu'à la fin ») suivi d'autres boîtes.
pub fn append_to_moov(bytes: &mut Vec<u8>, b: &[u8]) {
    let (m, _, size) = top_level(bytes)
        .into_iter()
        .find(|t| t.1 == *b"moov")
        .expect("pas de moov");
    let end = m + size;
    match be32(bytes, m) {
        0 => {
            assert_eq!(
                end,
                bytes.len(),
                "moov à taille nulle suivi d'autres boîtes"
            );
            bytes.extend_from_slice(b);
        }
        1 => {
            bytes.splice(end..end, b.iter().copied());
            patch_u64(bytes, m + 8, u64_of(size + b.len()));
            shift_offsets(bytes, end, b.len());
        }
        _ => {
            bytes.splice(end..end, b.iter().copied());
            patch_u32(bytes, m, u32_of(size + b.len()));
            shift_offsets(bytes, end, b.len());
        }
    }
}

/// Remplace la marque compatible de rang `index` de la première boîte `ftyp`/`styp` au chemin
/// `box_path`.
///
/// # Panics
/// Pas de boîte à ce chemin, ou rang au-delà de ses marques.
pub fn set_compatible_brand(bytes: &mut [u8], box_path: &[FourCc], index: usize, brand: FourCc) {
    let (o, size) = *find_boxes(bytes, box_path)
        .first()
        .expect("pas de boîte à ce chemin");
    let p = o + header_len(bytes, o) + 8 + 4 * index;
    assert!(p + 4 <= o + size, "marque compatible {index} absente");
    bytes[p..p + 4].copy_from_slice(&brand);
}

#[cfg(test)]
mod tests;
