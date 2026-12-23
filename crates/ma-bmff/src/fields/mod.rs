//! Décodage général des champs d'une boîte, pour la vue de détail (exigence `MP4.PARSE.05`) :
//! [`decode_fields`] rend version, drapeaux, champs nommés et, pour une table, une page de ses
//! entrées ; [`hex_page`] rend une page d'octets de n'importe quelle boîte.
//!
//! - **Noms** : les noms de champs et de colonnes sont des clés (ceux des normes, en
//!   `snake_case`), jamais des libellés ; l'interface les traduit. Aucune interprétation textuelle.
//! - **Boîtes déjà typées** (Tâches 4 à 6 : `ftyp`, `mvhd`, `tkhd`, `stsz`, `trun`, `sidx`,
//!   `emsg`, `pssh`…) : leurs champs viennent des mêmes fonctions de lecture que `parse_movie`,
//!   `samples` et `FragmentReader` (`movie.rs`, `tables.rs`, `fragment.rs`, `sidx.rs`,
//!   `emsg.rs`, `protection.rs`, `config.rs`), appliquées à l'en-tête de la boîte suivi des seuls
//!   octets de la page demandée. Les autres boîtes sont lues ici (`meta`, `groups`, `cenc`,
//!   `video`, `index`).
//! - **Tables** : lues par page (`page`, au plus [`MAX_TABLE_PAGE`] entrées), jamais en entier.
//!   Entrées de taille fixe : seuls l'en-tête et la page sont lus. Entrées de taille variable
//!   (`senc`, `subs`, `ssix`, `sgpd` à longueurs par entrée…) : les entrées qui précèdent la page
//!   sont parcourues sans être gardées, dans la limite de `Limits::max_box_bytes` octets.
//! - **Bornes** : un compte d'entrées que la taille annoncée de la boîte ne peut pas contenir est
//!   une erreur ([`ReadError::Invalid`]) ; aucune allocation n'est proportionnelle à un compte
//!   annoncé. Texte décodé en UTF-8 avec remplacement, au plus [`TEXT_MAX`] octets ; données
//!   rendues par leur taille et leurs [`BYTES_HEAD`] premiers octets. Une lecture arrêtée par la
//!   fin de la source ou par une borne marque la vue coupée ([`Decoded::cut`]).
//! - Le contexte (parent) d'une boîte n'est pas connu : les types ambigus se décident sur leurs
//!   premiers octets (`meta` ISO ou `QuickTime`, élément `©xxx` de `udta` ou de `ilst`, `name`
//!   simple ou complète).

#![allow(
    clippy::many_single_char_names,
    reason = "décodeurs : lecteur `r`, valeurs courtes des normes"
)]

mod cenc;
mod groups;
mod index;
mod meta;
mod video;

use std::ops::Range;

use crate::header::{BoxHeader, FourCc};
use crate::registry::{
    Family, PIFF_PSSH, PIFF_SENC, PIFF_TENC, SMOOTH_TFRF, SMOOTH_TFXD, box_info, is_track_reference,
};
use crate::source::{ByteSource, ReadError};
use crate::tree::{Container, Limits, container};

/// Entrées au plus dans une page de table (F8) ; `ma-engine` la reprend comme `MAX_BOX_ENTRIES`.
pub const MAX_TABLE_PAGE: u32 = 1_000;
/// Octets au plus d'une page de [`hex_page`].
pub const HEX_PAGE: u32 = 4_096;
/// Octets au plus d'un champ texte (avant décodage UTF-8).
pub const TEXT_MAX: usize = 1_024;
/// Octets gardés au plus d'un champ de données ([`FieldValue::Bytes`]).
pub const BYTES_HEAD: usize = 64;

/// Préfixe des libellés FR/EN des champs (`locales/*/ui.ftl`) : `box-field-` suivi de la clé,
/// `_` devenu `-` ([`field_label_key`]).
pub const FIELD_LABEL_PREFIX: &str = "box-field-";

/// Toutes les clés de champs et de colonnes que [`decode_fields`] peut rendre, triées. Chacune a
/// son libellé FR/EN ([`field_label_key`]) ; une clé hors de cette liste fait échouer les tests.
pub const FIELD_KEYS: &[&str] = &[
    "acmod",
    "algorithm_id",
    "alternate_group",
    "assignment_type",
    "atleast_one_flag",
    "audio_object_type",
    "aux_info_type",
    "aux_info_type_parameter",
    "avc_level_indication",
    "avc_profile_indication",
    "avg_bitrate",
    "avg_pdu_size",
    "balance",
    "base_data_offset",
    "base_media_decode_time",
    "bit_depth",
    "bit_rate_code",
    "bl_present_flag",
    "brand",
    "bsid",
    "bsmod",
    "buffer_size_db",
    "bytes_per_frame",
    "channel_configuration",
    "channel_count",
    "channel_mapping_family",
    "chroma_sample_position",
    "chroma_subsampling",
    "chroma_subsampling_x",
    "chroma_subsampling_y",
    "chunk_offset",
    "clean_aperture_height_d",
    "clean_aperture_height_n",
    "clean_aperture_width_d",
    "clean_aperture_width_n",
    "codec_initialization_data",
    "codec_initialization_data_size",
    "colour_primaries",
    "colour_type",
    "composition_end_time",
    "composition_start_time",
    "composition_to_dts_shift",
    "compressor_name",
    "config_obus",
    "configuration_version",
    "constant_iv",
    "creation_time",
    "crypt_byte_block",
    "data",
    "data_format",
    "data_offset",
    "data_reference_index",
    "data_size",
    "data_type",
    "default_algorithm_id",
    "default_constant_iv",
    "default_constant_iv_size",
    "default_crypt_byte_block",
    "default_group_description_index",
    "default_is_protected",
    "default_iv_size",
    "default_kid",
    "default_length",
    "default_per_sample_iv_size",
    "default_sample_description_index",
    "default_sample_duration",
    "default_sample_flags",
    "default_sample_info_size",
    "default_sample_size",
    "default_skip_byte_block",
    "dependent_flag",
    "depth",
    "description_length",
    "detail",
    "display_primaries_x_0",
    "display_primaries_x_1",
    "display_primaries_x_2",
    "display_primaries_y_0",
    "display_primaries_y_1",
    "display_primaries_y_2",
    "duration",
    "dv_bl_signal_compatibility_id",
    "dv_level",
    "dv_md_compression",
    "dv_profile",
    "dv_version_major",
    "dv_version_minor",
    "earliest_presentation_time",
    "el_present_flag",
    "entry",
    "entry_count",
    "entry_size",
    "entry_version",
    "event_duration",
    "extended_language",
    "field_size",
    "fields",
    "first_chunk",
    "first_offset",
    "first_sample_flags",
    "fragment_absolute_time",
    "fragment_count",
    "fragment_duration",
    "frame_count",
    "frame_duration",
    "fscod",
    "full_range_flag",
    "general_level_idc",
    "general_profile_idc",
    "general_profile_space",
    "general_tier_flag",
    "graphics_mode",
    "greatest_decode_to_display_delta",
    "group_description_index",
    "grouping_type",
    "grouping_type_parameter",
    "h_spacing",
    "handler_type",
    "height",
    "height_fraction",
    "high_bitdepth",
    "horiz_off_d",
    "horiz_off_n",
    "horiz_resolution",
    "icc_profile",
    "id",
    "initial_presentation_delay_minus_one",
    "initial_presentation_delay_present",
    "input_sample_rate",
    "is_leading",
    "is_protected",
    "iv",
    "iv_size",
    "iv_size_inferred",
    "iv_size_override",
    "iv_size_undecidable",
    "kid",
    "kid_count",
    "language",
    "language_code",
    "layer",
    "least_decode_to_display_delta",
    "length",
    "length_size",
    "length_size_of_sample_num",
    "length_size_of_traf_num",
    "length_size_of_trun_num",
    "level",
    "level_count",
    "level_independently_decodable",
    "lfeon",
    "locale",
    "location",
    "major_brand",
    "marker",
    "matrix_a",
    "matrix_b",
    "matrix_c",
    "matrix_coefficients",
    "matrix_d",
    "matrix_u",
    "matrix_v",
    "matrix_w",
    "matrix_x",
    "matrix_y",
    "max_bitrate",
    "max_content_light_level",
    "max_display_mastering_luminance",
    "max_pdu_size",
    "max_pic_average_light_level",
    "mean",
    "media_rate",
    "media_time",
    "message_data",
    "min_display_mastering_luminance",
    "minor_version",
    "modification_time",
    "monochrome",
    "moof_offset",
    "nal_unit",
    "nal_unit_type",
    "name",
    "namespace",
    "next_track_id",
    "notice",
    "ntp_timestamp",
    "num_leading_samples",
    "num_leading_samples_known",
    "number_of_entry",
    "number_of_frames",
    "number_of_schemes",
    "object_type_indication",
    "offset",
    "opcolor_blue",
    "opcolor_green",
    "opcolor_red",
    "other_schemes_flag",
    "output_channel_count",
    "output_gain",
    "padding_flag",
    "per_sample_iv_size",
    "pre_defined",
    "pre_skip",
    "presentation_time",
    "presentation_time_delta",
    "profile",
    "profile_compatibility",
    "range_count",
    "ranges",
    "rate",
    "reference_count",
    "reference_id",
    "reference_track_id",
    "reference_type",
    "referenced_size",
    "roll_distance",
    "rpu_present_flag",
    "sample_composition_time_offset",
    "sample_count",
    "sample_delta",
    "sample_depends_on",
    "sample_description_index",
    "sample_duration",
    "sample_flags",
    "sample_has_redundancy",
    "sample_info_size",
    "sample_is_depended_on",
    "sample_number",
    "sample_offset",
    "sample_rate",
    "sample_size",
    "samples_per_chunk",
    "sampling_frequency",
    "sap_delta_time",
    "sap_type",
    "scheme_id_uri",
    "scheme_type",
    "scheme_uri",
    "scheme_version",
    "segment_duration",
    "seq_level_idx_0",
    "seq_profile",
    "seq_tier_0",
    "sequence_number",
    "set",
    "size",
    "skip_byte_block",
    "starts_with_sap",
    "sub_track_id",
    "subsample_count",
    "subsamples",
    "subsegment_count",
    "subsegment_duration",
    "system_id",
    "temporal_layer_id",
    "text",
    "time",
    "timecode_flags",
    "timescale",
    "tl_profile_idc",
    "tl_profile_space",
    "tl_tier_flag",
    "track_id",
    "traf_number",
    "transfer_characteristics",
    "trun_number",
    "twelve_bit",
    "v_spacing",
    "value",
    "version",
    "vert_off_d",
    "vert_off_n",
    "vert_resolution",
    "video_full_range_flag",
    "volume",
    "white_point_x",
    "white_point_y",
    "width",
    "width_fraction",
];

/// Clé Fluent du libellé de la clé de champ `key` (`track_id` → `box-field-track-id`).
#[must_use]
pub fn field_label_key(key: &str) -> String {
    format!("{FIELD_LABEL_PREFIX}{}", key.replace('_', "-"))
}

/// Valeur d'un champ ou d'une cellule de table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    U64(u64),
    I64(i64),
    Bool(bool),
    Text(String),
    FourCc(FourCc),
    Uuid([u8; 16]),
    /// Données : taille annoncée (ou restante) et premiers octets présents (au plus
    /// [`BYTES_HEAD`]).
    Bytes {
        len: u64,
        head: Vec<u8>,
    },
}

/// Champ nommé (clé de la norme).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub value: FieldValue,
}

/// Page d'une table d'entrées : colonnes, nombre total d'entrées annoncé, lignes de la page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub columns: Vec<&'static str>,
    pub total: u64,
    /// Entrées de la page demandée (au plus [`MAX_TABLE_PAGE`]) ; moins si la source ou la
    /// borne de parcours les coupe.
    pub rows: Vec<Vec<FieldValue>>,
}

/// Champs décodés d'une boîte. Un conteneur sans champ propre rend une liste vide.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decoded {
    /// Version d'une boîte complète.
    pub version: Option<u8>,
    /// Drapeaux d'une boîte complète.
    pub flags: Option<u32>,
    pub fields: Vec<Field>,
    pub table: Option<Table>,
    /// Lecture arrêtée par la fin de la source (boîte tronquée) ou par une borne
    /// (`Limits::max_box_bytes`, `max_config_bytes`) : champs ou lignes manquants.
    pub cut: bool,
}

/// Ce que l'appelant sait de la boîte hors de ses octets (il a l'arbre).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecodeContext {
    /// Type du parent : départage les types qui changent de sens selon leur place (`tmcd`
    /// entrée d'échantillon ou référence de `tref`, `©xxx` de `udta` ou de `ilst`, `name`,
    /// filles de `dref`, `wave`). `None` : décidé sur les premiers octets.
    pub parent: Option<FourCc>,
    /// Taille des IV de `senc` (`default_Per_Sample_IV_Size` du `tenc`, ou du `seig` qui
    /// s'applique). `None` : déduite de la taille de la boîte quand une seule taille convient,
    /// sinon indécidable (champ `iv_size_undecidable`, pas de table).
    pub iv_size: Option<u8>,
}

type Dec = fn(&mut Reader<'_>, &mut Out, &Range<u64>) -> Option<()>;

/// Décode la boîte si son type est décodé ; `Ok(None)` : reconnue ou inconnue mais non décodée
/// (vue des octets), ou taille invalide. `page` : entrées de table voulues (bornée à
/// [`MAX_TABLE_PAGE`]).
///
/// # Errors
/// [`ReadError::Invalid`] : compte d'entrées que la taille annoncée ne peut contenir ; erreurs de
/// la source.
pub fn decode_fields(
    header: &BoxHeader,
    src: &dyn ByteSource,
    ctx: &DecodeContext,
    page: Range<u64>,
    limits: &Limits,
) -> Result<Option<Decoded>, ReadError> {
    if header.size_invalid() {
        return Ok(None);
    }
    let mut r = Reader::new(src, header, limits, ctx);
    let Some(dec) = decoder(header.kind, header.uuid.as_ref(), ctx.parent, &mut r) else {
        return match r.err.take() {
            Some(e) => Err(e),
            None => Ok(None),
        };
    };
    r.seek(0);
    r.cut = false;
    let end = page
        .end
        .min(page.start.saturating_add(u64::from(MAX_TABLE_PAGE)));
    let page = page.start..end.max(page.start);
    let mut out = Out::default();
    let _ = dec(&mut r, &mut out, &page);
    if let Some(e) = r.err {
        return Err(e);
    }
    out.d.cut = r.cut;
    Ok(Some(out.d))
}

/// La boîte de type `kind` (UUID `uuid`) placée dans `parent` a un décodeur de champs
/// ([`decode_fields`] la décode, conteneurs compris) ; sans lire un octet (liste des boîtes de
/// l'interface : état « décodée » d'une ligne). `parent` absent : décidé comme par
/// [`decode_fields`] sans contexte, ses types ambigus (`©xxx`) étant décodés dans les deux cas.
#[must_use]
pub fn is_decoded(kind: FourCc, uuid: Option<&[u8; 16]>, parent: Option<FourCc>) -> bool {
    let empty: &[u8] = &[];
    let header = BoxHeader {
        kind,
        uuid: uuid.copied(),
        offset: 0,
        header_len: 8,
        size: 8,
        to_end: false,
        large: false,
    };
    let limits = Limits::default();
    let ctx = DecodeContext {
        parent,
        iv_size: None,
    };
    let mut r = Reader::new(&empty, &header, &limits, &ctx);
    decoder(kind, uuid, parent, &mut r).is_some()
}

/// Page d'octets de la boîte (en-tête compris) : `len` octets au plus à partir de `from`
/// (compté depuis le 1er octet de la boîte), bornés par la fin de la boîte et de la source.
///
/// # Errors
/// [`ReadError::Invalid`] si `len` dépasse [`HEX_PAGE`] ; erreurs de la source.
pub fn hex_page(
    header: &BoxHeader,
    src: &dyn ByteSource,
    from: u64,
    len: u32,
) -> Result<Vec<u8>, ReadError> {
    if len > HEX_PAGE {
        return Err(ReadError::Invalid);
    }
    let end = header.end().min(src.len());
    let start = header.offset.saturating_add(from);
    if start >= end {
        return Ok(Vec::new());
    }
    let n = (end - start).min(u64::from(len));
    let mut buf = vec![0u8; usize::try_from(n).map_err(|_| ReadError::Eof)?];
    src.read_at(start, &mut buf)?;
    Ok(buf)
}

/// Décodeur du type `kind` (UUID `uuid`) placé dans `parent` ; sans parent, le début de la
/// charge (lu par `r`) départage les types ambigus.
fn decoder(
    kind: FourCc,
    uuid: Option<&[u8; 16]>,
    parent: Option<FourCc>,
    r: &mut Reader<'_>,
) -> Option<Dec> {
    if &kind == b"uuid" {
        return match *uuid? {
            PIFF_SENC => Some(cenc::senc),
            PIFF_TENC => Some(cenc::piff_tenc),
            PIFF_PSSH => Some(cenc::piff_pssh),
            SMOOTH_TFXD => Some(index::tfxd),
            SMOOTH_TFRF => Some(index::tfrf),
            _ => None,
        };
    }
    match parent.as_ref() {
        // Toute fille de `tref` est un type de référence : `track_IDs`.
        Some(b"tref") => return Some(meta::track_refs),
        // Toute fille de `stsd` est une entrée d'échantillon.
        Some(b"stsd") => return Some(sample_entry(kind)),
        Some(b"dref") => return Some(meta::dref_entry(kind)),
        // Éléments de `ilst` : conteneurs de `data` (`name`, `mean` de `----` compris).
        Some(b"ilst") => return Some(meta::container_box),
        _ => {}
    }
    if let Some(d) = meta::decoder(kind, parent, r)
        .or_else(|| groups::decoder(kind))
        .or_else(|| cenc::decoder(kind))
        .or_else(|| video::decoder(kind))
        .or_else(|| index::decoder(kind))
    {
        return Some(d);
    }
    if parent.is_none() && container(kind, Some(*b"stsd")) != Container::No {
        return Some(sample_entry(kind));
    }
    if container(kind, parent) != Container::No {
        return Some(meta::container_box);
    }
    // Sans parent, un type de référence seulement s'il n'a pas d'autre sens au registre
    // (`tmcd`, `avcp`, `thmb`… sont aussi entrées d'échantillon ou éléments de `udta`).
    let only_ref = box_info(kind, None).is_some_and(|i| i.family == Family::TrackReference);
    (parent.is_none() && is_track_reference(kind) && only_ref).then_some(meta::track_refs as Dec)
}

/// Entrée d'échantillon de format `kind` : visuelle, audio, `tmcd` (`QuickTime`), ou de base.
fn sample_entry(kind: FourCc) -> Dec {
    match container(kind, Some(*b"stsd")) {
        Container::SampleEntry { skip: 78 } => video::visual_entry,
        Container::SampleEntry { skip: 8 } => video::base_entry,
        Container::SampleEntry { .. } => video::audio_entry,
        _ if &kind == b"tmcd" => video::tmcd_entry,
        _ => video::base_entry,
    }
}

// ── Lecture ────────────────────────────────────────────────────────────────────────────────

/// Octets lus d'un coup par la lecture séquentielle.
const BLOCK: u64 = 4_096;

/// Lecture bornée de la charge d'une boîte, par blocs, à des positions relatives au début de la
/// charge. Une lecture qui sort de la charge annoncée rend `None` ; une lecture qui sort de ce
/// qui est présent (source) ou permis (`cap`) rend `None` et marque la vue coupée.
pub(crate) struct Reader<'a> {
    pub(crate) src: &'a dyn ByteSource,
    pub(crate) header: &'a BoxHeader,
    pub(crate) ctx: &'a DecodeContext,
    start: u64,
    /// Taille annoncée de la charge.
    declared: u64,
    /// Octets lisibles : présents dans la source et sous la borne de parcours.
    limit: u64,
    pub(crate) limits: &'a Limits,
    pos: u64,
    buf: Vec<u8>,
    buf_at: u64,
    pub(crate) err: Option<ReadError>,
    pub(crate) cut: bool,
}

impl<'a> Reader<'a> {
    fn new(
        src: &'a dyn ByteSource,
        h: &'a BoxHeader,
        limits: &'a Limits,
        ctx: &'a DecodeContext,
    ) -> Reader<'a> {
        let payload = h.payload();
        let declared = payload.end - payload.start;
        let present = src.len().min(payload.end).saturating_sub(payload.start);
        Reader {
            src,
            header: h,
            ctx,
            start: payload.start,
            declared,
            limit: present.min(limits.max_box_bytes),
            limits,
            pos: 0,
            buf: Vec::new(),
            buf_at: 0,
            err: None,
            cut: false,
        }
    }

    pub(crate) fn pos(&self) -> u64 {
        self.pos
    }

    pub(crate) fn seek(&mut self, pos: u64) {
        self.pos = pos;
    }

    /// Octets lisibles (présents, permis et annoncés) après la position courante.
    pub(crate) fn avail(&self) -> u64 {
        self.limit.saturating_sub(self.pos).min(self.left())
    }

    /// Octets annoncés après la position courante.
    pub(crate) fn left(&self) -> u64 {
        self.declared.saturating_sub(self.pos)
    }

    /// Vrai si `n` octets à partir de la position sont lisibles ; sinon marque la coupe (ou rien
    /// si la charge annoncée est dépassée : boîte trop courte).
    fn check(&mut self, n: u64) -> bool {
        let end = self.pos.saturating_add(n);
        if end > self.declared {
            return false;
        }
        if end > self.limit {
            self.cut = true;
            return false;
        }
        true
    }

    /// `n` octets à la position courante (n ≤ ce que `check` a admis), par le tampon.
    fn with<R>(&mut self, n: usize, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        if self.err.is_some() || !self.check(n as u64) {
            return None;
        }
        let pos = self.pos;
        let in_buf = pos >= self.buf_at
            && pos.saturating_add(n as u64) <= self.buf_at.saturating_add(self.buf.len() as u64);
        if !in_buf {
            let want = (n as u64).max(BLOCK).min(self.limit - pos);
            let mut b = vec![0u8; usize::try_from(want).ok()?];
            if let Err(e) = self.src.read_at(self.start.saturating_add(pos), &mut b) {
                self.err = Some(e);
                return None;
            }
            self.buf = b;
            self.buf_at = pos;
        }
        let at = usize::try_from(pos - self.buf_at).ok()?;
        let r = f(&self.buf[at..at + n]);
        self.pos = pos + n as u64;
        Some(r)
    }

    fn arr<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.with(N, |b| {
            let mut a = [0u8; N];
            a.copy_from_slice(b);
            a
        })
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.arr::<1>().map(|b| b[0])
    }
    pub(crate) fn u16(&mut self) -> Option<u16> {
        self.arr().map(u16::from_be_bytes)
    }
    pub(crate) fn i16(&mut self) -> Option<i16> {
        self.arr().map(i16::from_be_bytes)
    }
    pub(crate) fn u24(&mut self) -> Option<u32> {
        self.arr::<3>()
            .map(|b| u32::from_be_bytes([0, b[0], b[1], b[2]]))
    }
    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.arr().map(u32::from_be_bytes)
    }
    pub(crate) fn i32(&mut self) -> Option<i32> {
        self.arr().map(i32::from_be_bytes)
    }
    pub(crate) fn u64(&mut self) -> Option<u64> {
        self.arr().map(u64::from_be_bytes)
    }
    pub(crate) fn i64(&mut self) -> Option<i64> {
        self.arr().map(i64::from_be_bytes)
    }
    pub(crate) fn fourcc(&mut self) -> Option<FourCc> {
        self.arr()
    }
    pub(crate) fn uuid(&mut self) -> Option<[u8; 16]> {
        self.arr()
    }

    /// Entier de `n` octets (1 à 8), `n` = 0 : 0.
    pub(crate) fn uint(&mut self, n: u8) -> Option<u64> {
        let n = usize::from(n.min(8));
        self.with(n, |b| b.iter().fold(0u64, |a, &x| (a << 8) | u64::from(x)))
    }

    pub(crate) fn skip(&mut self, n: u64) -> Option<()> {
        if !self.check(n) {
            return None;
        }
        self.pos += n;
        Some(())
    }

    /// Version et drapeaux d'une boîte complète, rangés dans `out`.
    pub(crate) fn full(&mut self, out: &mut Out) -> Option<u8> {
        let v = self.u32()?;
        let version = (v >> 24) as u8;
        out.d.version = Some(version);
        out.d.flags = Some(v & 0x00FF_FFFF);
        Some(version)
    }

    /// `n` octets (n petit : l'appelant le borne).
    pub(crate) fn bytes(&mut self, n: usize) -> Option<Vec<u8>> {
        if n as u64 <= BLOCK {
            return self.with(n, <[u8]>::to_vec);
        }
        if self.err.is_some() || !self.check(n as u64) {
            return None;
        }
        let mut b = vec![0u8; n];
        if let Err(e) = self
            .src
            .read_at(self.start.saturating_add(self.pos), &mut b)
        {
            self.err = Some(e);
            return None;
        }
        self.pos += n as u64;
        Some(b)
    }

    /// Octets des entrées entières présentes d'une page : `n` entrées de `size` octets à partir
    /// de `at` ; une page coupée (source, borne) garde ses entrées entières et marque la coupe.
    pub(crate) fn page_bytes(&mut self, at: u64, n: u64, size: u64) -> Option<Vec<u8>> {
        self.seek(at);
        let want = n.saturating_mul(size);
        let avail = self.avail();
        if avail < want {
            self.cut = true;
        }
        let take = want.min(avail - avail % size.max(1));
        self.bytes(idx(take))
    }

    /// Octets restants de la charge, au plus `cap` (coupe marquée au-delà) ; la position va à la
    /// fin de ce qui est rendu.
    pub(crate) fn rest_upto(&mut self, cap: u64) -> Option<Vec<u8>> {
        let left = self.left();
        let avail = self.limit.saturating_sub(self.pos).min(left);
        let n = avail.min(cap);
        if left > n {
            self.cut = true;
        }
        self.bytes(usize::try_from(n).ok()?)
    }

    /// Données de `len` octets annoncés à la position courante : taille et premiers octets
    /// présents ; la position passe les `len` octets.
    pub(crate) fn data(&mut self, len: u64) -> FieldValue {
        let present = self.limit.saturating_sub(self.pos).min(len);
        let n = idx(present.min(BYTES_HEAD as u64));
        let head = self.bytes(n).unwrap_or_default();
        if present < len && self.pos.saturating_add(len - n as u64) <= self.declared {
            self.cut = true;
        }
        self.pos = self.pos.saturating_add(len - n as u64);
        FieldValue::Bytes { len, head }
    }

    /// Données jusqu'à la fin de la charge.
    pub(crate) fn data_rest(&mut self) -> FieldValue {
        let len = self.left();
        self.data(len)
    }

    /// Chaîne terminée par un octet nul (ou par la fin de la charge), au plus [`TEXT_MAX`]
    /// octets gardés ; `None` si la charge est déjà finie.
    pub(crate) fn cstr(&mut self) -> Option<String> {
        if self.left() == 0 {
            return None;
        }
        let mut kept = Vec::new();
        while self.left() > 0 {
            let b = self.u8()?;
            if b == 0 {
                break;
            }
            if kept.len() < TEXT_MAX {
                kept.push(b);
            }
        }
        Some(String::from_utf8_lossy(&kept).into_owned())
    }

    /// Texte de `n` octets (au plus [`TEXT_MAX`] gardés), nuls de fin retirés.
    pub(crate) fn text(&mut self, n: u64) -> Option<String> {
        let keep = n.min(TEXT_MAX as u64);
        let b = self.bytes(usize::try_from(keep).ok()?)?;
        self.skip(n - keep)?;
        Some(text_of(&b))
    }

    /// Vérifie qu'un compte annoncé tient dans la charge : `count` entrées d'au moins `min`
    /// octets après la position courante ; sinon erreur [`ReadError::Invalid`].
    pub(crate) fn fits(&mut self, count: u64, min: u64) -> Option<()> {
        if count.saturating_mul(min) > self.left() {
            self.err = Some(ReadError::Invalid);
            return None;
        }
        Some(())
    }
}

/// Indice en mémoire d'une valeur 64 bits (saturé : les tailles sont déjà bornées).
pub(crate) fn idx(v: u64) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

fn text_of(b: &[u8]) -> String {
    let end = b.iter().rposition(|&c| c != 0).map_or(0, |i| i + 1);
    String::from_utf8_lossy(&b[..end]).into_owned()
}

// ── Sortie ─────────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
pub(crate) struct Out {
    pub(crate) d: Decoded,
}

impl Out {
    pub(crate) fn push(&mut self, name: &'static str, value: FieldValue) {
        debug_assert!(
            FIELD_KEYS.contains(&name),
            "clé de champ hors de FIELD_KEYS : {name}"
        );
        self.d.fields.push(Field { name, value });
    }
    pub(crate) fn u(&mut self, name: &'static str, v: impl Into<u64>) {
        self.push(name, FieldValue::U64(v.into()));
    }
    pub(crate) fn i(&mut self, name: &'static str, v: impl Into<i64>) {
        self.push(name, FieldValue::I64(v.into()));
    }
    pub(crate) fn b(&mut self, name: &'static str, v: bool) {
        self.push(name, FieldValue::Bool(v));
    }
    pub(crate) fn k(&mut self, name: &'static str, v: FourCc) {
        self.push(name, FieldValue::FourCc(v));
    }
    pub(crate) fn t(&mut self, name: &'static str, v: String) {
        self.push(name, FieldValue::Text(v));
    }
    pub(crate) fn id(&mut self, name: &'static str, v: [u8; 16]) {
        self.push(name, FieldValue::Uuid(v));
    }

    /// Table vide de colonnes `columns` et de `total` entrées ; les lignes s'ajoutent par
    /// [`Self::row`].
    pub(crate) fn table(&mut self, columns: &[&'static str], total: u64) {
        debug_assert!(
            columns.iter().all(|c| FIELD_KEYS.contains(c)),
            "colonne hors de FIELD_KEYS : {columns:?}"
        );
        self.d.table = Some(Table {
            columns: columns.to_vec(),
            total,
            rows: Vec::new(),
        });
    }

    pub(crate) fn row(&mut self, row: Vec<FieldValue>) {
        if let Some(t) = &mut self.d.table {
            t.rows.push(row);
        }
    }
}

pub(crate) fn u(v: impl Into<u64>) -> FieldValue {
    FieldValue::U64(v.into())
}
pub(crate) fn i(v: impl Into<i64>) -> FieldValue {
    FieldValue::I64(v.into())
}
pub(crate) fn b(v: bool) -> FieldValue {
    FieldValue::Bool(v)
}

/// Entrées de la page `page` parmi `count` entrées (indices, bornés par le compte).
pub(crate) fn page_of(page: &Range<u64>, count: u64) -> Range<u64> {
    page.start.min(count)..page.end.min(count)
}

/// Table d'entrées de `size` octets à partir de la position courante : vérifie le compte, va à
/// la page et lit ses lignes par `row` (arrêt à la première ligne incomplète).
pub(crate) fn fixed_table(
    r: &mut Reader<'_>,
    out: &mut Out,
    columns: &[&'static str],
    count: u64,
    size: u64,
    page: &Range<u64>,
    mut row: impl FnMut(&mut Reader<'_>) -> Option<Vec<FieldValue>>,
) -> Option<()> {
    r.fits(count, size)?;
    out.table(columns, count);
    let p = page_of(page, count);
    let base = r.pos();
    r.seek(base + p.start * size);
    for _ in p {
        let line = row(r)?;
        out.row(line);
    }
    r.seek(base + count * size);
    Some(())
}

/// Table d'entrées de taille variable (au moins `min` octets, `min` ≥ 1) : les entrées avant la
/// page sont lues et oubliées.
pub(crate) fn scan_table(
    r: &mut Reader<'_>,
    out: &mut Out,
    columns: &[&'static str],
    count: u64,
    min: u64,
    page: &Range<u64>,
    mut row: impl FnMut(&mut Reader<'_>, bool) -> Option<Vec<FieldValue>>,
) -> Option<()> {
    r.fits(count, min.max(1))?;
    out.table(columns, count);
    let p = page_of(page, count);
    for k in 0..p.end {
        let keep = k >= p.start;
        let line = row(r, keep)?;
        if keep {
            out.row(line);
        }
    }
    Some(())
}

/// Texte borné d'une suite de valeurs séparées par des espaces (sous-échantillons, plages) :
/// coupé à [`TEXT_MAX`] octets.
pub(crate) struct Joined(String);

impl Joined {
    pub(crate) fn new() -> Joined {
        Joined(String::new())
    }

    pub(crate) fn push(&mut self, parts: &[u64]) {
        if self.0.len() >= TEXT_MAX {
            return;
        }
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        let item: Vec<String> = parts.iter().map(u64::to_string).collect();
        self.0.push_str(&item.join(":"));
        self.0.truncate(TEXT_MAX);
    }

    pub(crate) fn value(self) -> FieldValue {
        FieldValue::Text(self.0)
    }
}
