//! Fragments d'un film fragmenté (fMP4, CMAF) ou d'un fragment seul (`.m4s`) : boîtes de
//! premier niveau lues une à une, `moof` (`mfhd`, `traf` › `tfhd`, `tfdt`, `trun`) puis `mdat`.
//!
//! # Valeurs par défaut
//!
//! Durée, taille et drapeaux d'un échantillon : `trun` (`first_sample_flags` pour le 1er) >
//! `tfhd` > `trex` du film ; sans film (fragment seul, `trex` inconnus) : 0, les échantillons
//! restent listés. Entrée : `sample_description_index` de `tfhd` > `trex` > 1. Synchrone si
//! `sample_is_non_sync_sample` vaut 0.
//!
//! # Position des données
//!
//! Base d'un `traf` : `base_data_offset` de `tfhd` s'il est présent, sinon le 1er octet du
//! `moof` si `default-base-is-moof`, sinon le 1er octet du `moof` pour le 1er `traf` et la fin
//! des données du `traf` précédent pour les suivants. Un `trun` à `data_offset` commence à
//! `base + data_offset` ; sans, à la fin des données du `trun` précédent (ou à la base pour le
//! 1er). Temps de décodage : `tfdt`, sinon la suite de la piste (fragment ou `traf`
//! précédent, ou fin des tables du `moov` donnée par [`FragmentReader::seed_dts`]), sinon 0.
//!
//! # Bornes
//!
//! - Charge d'un `moof` lue dans la limite de `Limits::max_box_bytes` (`mp4-box-read-limit`) ;
//!   les `trun` coupés gardent leurs échantillons présents.
//! - `traf` d'un `moof` : au plus `Limits::max_tracks` (`mp4-count-limit`, `track-fragments`).
//! - Filles d'un `moof` ou d'un `traf` : lues à la demande, sans liste en mémoire, au plus
//!   `Limits::max_boxes` (`mp4-count-limit`, `child-boxes`).
//! - `emsg` et `sidx` d'un fragment : au plus `Limits::max_side_boxes` chacun
//!   (`mp4-count-limit`, `emsg` ou `sidx`).
//! - Échantillons : un budget `Limits::max_samples` pour tout ce que lit le lecteur (comme les
//!   tables d'un film, [`crate::SampleBudget`]) et au plus `Limits::max_fragment_samples` par
//!   fragment (un `trun` sans champ par échantillon, de taille par défaut 0 ou 1, en annonce des
//!   millions pour quelques octets : mémoire bornée par fragment) ; un `trun` sans champ par
//!   échantillon est en outre borné par la source (`len / taille + 1`). Coupe :
//!   `mp4-sample-limit`.
//! - `sidx` lu au plus sur `32 + 12 × 65 535` octets (`reference_count` sur 16 bits) et
//!   `max_box_bytes` (`mp4-box-read-limit`).
//! - Boîtes parcourues avant un `moof` en un appel : au plus `Limits::max_boxes` ; au-delà, la
//!   lecture s'arrête (`Ok(None)`) et le constat `mp4-box-limit` est rendu dans
//!   [`FragmentReader::take_trailing`].
//! - Entre le `moof` et son `mdat`, au plus [`MDAT_SEARCH`] boîtes sautées (`free`, `skip`,
//!   `uuid`, `prft`…) ; un `emsg` intercalé est rendu avec le fragment (son offset, après
//!   `moof_offset`, dit sa place). Un `styp`, `sidx`, `moof`, `ftyp` ou `moov` arrête la
//!   recherche : `mdat` absent.
//! - Annulation vue avant chaque boîte de premier niveau et chaque `traf`.
//!
//! # Fautes de structure
//!
//! Le lecteur juge les boîtes de premier niveau comme [`crate::read_tree`], mêmes constats : taille
//! inférieure à l'en-tête (`mp4-box-size-invalid`), en-tête coupé par `end`
//! (`mp4-box-header-truncated`), boîte qui dépasse `end` (`mp4-box-truncated`). Les deux premières
//! arrêtent la lecture (rien ne dit où est la boîte suivante). Ils sont rendus avec le fragment
//! ([`Fragment::faults`] : son `moof`, son `mdat`) ou avec la fin ([`Trailing::findings`]), une fois
//! chacun ; les boîtes déjà jugées par la lecture d'un arbre sont tues
//! ([`FragmentReader::set_judged`]). Aucun octet d'en-tête, de `moof`, `sidx`, `styp` ou `emsg`
//! n'est lu au-delà de `end` : une boîte qui en déborde n'emprunte rien au segment suivant.
//!
//! # Fin de lecture
//!
//! Quand un appel ne trouve plus de `moof`, les `styp`, `sidx` et `emsg` lus depuis la fin du
//! dernier fragment (et les constats de coupe) ne sont pas perdus : [`FragmentReader::take_trailing`]
//! les rend, « après le dernier fragment ». Pour qu'un `emsg` qui traîne en fin de segment
//! reste rattaché à ce segment, lire chaque segment avec `end` = sa fin.
//!
//! Les chemins des constats (`moof[3]/traf[1]`) comptent les boîtes de premier niveau depuis le
//! premier appel : justes quand la lecture part du début du fichier (ou du fragment seul).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::{MsgDef, Param, Severity};

use crate::cursor::Cur;
use crate::emsg::{EMSG_DATA_MAX, Emsg, parse_emsg};
use crate::finding::{Finding, SubFamily};
use crate::header::{BoxHeader, FourCc, HeaderRead, parse_header};
use crate::messages::{
    MP4_BOX_HEADER_TRUNCATED, MP4_BOX_LIMIT, MP4_BOX_READ_LIMIT, MP4_BOX_SIZE_INVALID,
    MP4_BOX_TRUNCATED, MP4_COUNT_LIMIT, MP4_SAMPLE_LIMIT,
};
use crate::movie::{Brands, Movie, Trex};
use crate::path::BoxPath;
use crate::sidx::{Sidx, parse_sidx};
use crate::source::{ByteSource, ReadError};
use crate::tables::Sample;
use crate::tree::{Limits, NO_KIND};

/// Fragment : boîtes qui le précèdent (`styp`, `sidx`, `emsg`…), `moof` et `mdat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fragment {
    /// Rang du fragment parmi ceux rendus par le lecteur (à partir de 0).
    pub index: u32,
    /// De la 1re boîte après le fragment précédent (ou après `ftyp`/`moov`) à la fin du `mdat`
    /// (du `moof` sans `mdat`) ; fin annoncée, qui peut dépasser la source.
    pub range: Range<u64>,
    pub moof_offset: u64,
    /// `sequence_number` de `mfhd`.
    pub sequence: Option<u32>,
    /// 1er `styp` devant le `moof`.
    pub styp: Option<Brands>,
    pub sidx: Vec<Sidx>,
    pub emsg: Vec<Emsg>,
    pub trafs: Vec<Traf>,
    /// Charge (après l'en-tête) du `mdat` qui suit immédiatement le `moof`.
    pub mdat: Option<Range<u64>>,
    /// Coupes dues aux limites de l'analyseur.
    pub findings: Vec<Finding>,
    /// Fautes de structure du `moof` et du `mdat` (voir le module) : les échantillons annoncés
    /// restent tous listés.
    pub faults: Vec<Finding>,
}

/// Fragment de piste (`traf`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Traf {
    /// `track_ID` de `tfhd` (0 sans `tfhd`).
    pub track_id: u32,
    /// `baseMediaDecodeTime` de `tfdt`.
    pub tfdt: Option<u64>,
    /// `sample_description_index` retenu (voir le module).
    pub entry: u32,
    /// Échantillons, offsets absolus ; `dts` depuis `tfdt`, sinon suite du fragment précédent ;
    /// `chunk` : rang du `trun` dans le `traf` (à partir de 1).
    pub samples: Vec<Sample>,
    /// Boîtes qui déclarent les drapeaux des échantillons (voir [`Traf::flag_source`]).
    pub flag_decl: FlagDecl,
}

/// Boîte qui déclare les drapeaux (et donc le synchronisme) d'un échantillon : `stss` (MP4 non
/// fragmenté), `stss` absente (tout est synchrone), drapeaux par échantillon d'un `trun`,
/// `first_sample_flags` d'un `trun`, défaut du `tfhd`, défaut du `trex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagSource {
    Stss,
    NoStss,
    TrunSample,
    TrunFirst,
    Tfhd,
    Trex,
}

impl FlagSource {
    /// Nom normatif (paramètre des messages de M8c).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            FlagSource::Stss => "stss",
            FlagSource::NoStss => "stss-absent",
            FlagSource::TrunSample => "trun",
            FlagSource::TrunFirst => "trun-first",
            FlagSource::Tfhd => "tfhd",
            FlagSource::Trex => "trex",
        }
    }
}

/// Ce qu'il faut pour dire d'où viennent les drapeaux d'un échantillon d'un `traf` : offsets du
/// `traf`, de son `tfhd` (s'il donne des drapeaux par défaut), du `trex` de la piste (s'il est
/// connu) et, par `trun` dont un échantillon a été gardé (au plus un par échantillon : un `traf`
/// forgé de millions de `trun` vides ne coûte rien), son rang, son offset et ses champs de
/// drapeaux.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FlagDecl {
    traf: u64,
    /// Chemin du `traf` (« `moof[2]/traf` »).
    path: BoxPath,
    tfhd: Option<u64>,
    tfhd_flags: bool,
    trex: Option<u64>,
    truns: Vec<TrunDecl>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrunDecl {
    chunk: u32,
    offset: u64,
    per_sample: bool,
    first: bool,
}

impl TrunDecl {
    /// `trun` de rang `chunk`, de charge `b`, à `offset` : drapeaux par échantillon,
    /// `first_sample_flags`.
    fn of(chunk: u32, b: &[u8], offset: u64) -> TrunDecl {
        let (flags, first) = match TrunHead::parse(&mut Cur::new(b)) {
            Some(Ok(h)) => (h.flags, h.first_flags.is_some()),
            _ => (0, false),
        };
        TrunDecl {
            chunk,
            offset,
            per_sample: flags & 0x400 != 0,
            first,
        }
    }
}

impl FlagDecl {
    /// Chemin du `traf` (« `moof[2]/traf` ») : celui d'un `trun` lui ajoute `trun[rang]` (rang du
    /// `trun` = `Sample::chunk` − 1), celui du `tfhd`, `tfhd`.
    #[must_use]
    pub fn traf_path(&self) -> &BoxPath {
        &self.path
    }
}

impl Traf {
    /// Qui déclare les drapeaux de l'échantillon `i` du traf, et l'offset de cette boîte :
    /// `trun` (drapeaux par échantillon) > `first_sample_flags` du `trun` (1er échantillon du
    /// `trun`) > défaut du `tfhd` > défaut du `trex`. Sans aucun de ceux-là (drapeaux nuls, voir
    /// le module) : `Tfhd`, à l'offset du `tfhd` (du `traf` sans `tfhd`).
    #[must_use]
    pub fn flag_source(&self, i: u32) -> (FlagSource, u64) {
        let d = &self.flag_decl;
        if let Some(s) = self.samples.get(i as usize)
            && let Ok(k) = d.truns.binary_search_by_key(&s.chunk, |t| t.chunk)
        {
            let t = d.truns[k];
            if t.per_sample {
                return (FlagSource::TrunSample, t.offset);
            }
            let first = i == 0 || self.samples[i as usize - 1].chunk != s.chunk;
            if first && t.first {
                return (FlagSource::TrunFirst, t.offset);
            }
        }
        match (d.tfhd_flags, d.trex) {
            (false, Some(x)) => (FlagSource::Trex, x),
            _ => (FlagSource::Tfhd, d.tfhd.unwrap_or(d.traf)),
        }
    }
}

/// Boîtes après le dernier fragment : `styp`, `sidx`, `emsg` lus sans `moof` à leur suite, et
/// constats de cette lecture : coupes (`mp4-box-limit` si elle s'est arrêtée à `max_boxes`) et
/// fautes de structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trailing {
    /// De la fin du dernier fragment (ou de `from`) à la dernière boîte lue.
    pub range: Range<u64>,
    pub styp: Option<Brands>,
    pub sidx: Vec<Sidx>,
    pub emsg: Vec<Emsg>,
    pub findings: Vec<Finding>,
}

/// Boîtes sautées au plus entre un `moof` et son `mdat`.
pub const MDAT_SEARCH: u32 = 16;

/// Octets d'un `sidx` exploitables au plus : champs fixes (v1) et 65 535 références.
const SIDX_MAX: u64 = 32 + 12 * 65_535;

/// Types de premier niveau dont le rang est suivi (chemins des constats).
const RANKED: [FourCc; 12] = [
    *b"moof", *b"mdat", *b"styp", *b"sidx", *b"emsg", *b"ftyp", *b"moov", *b"mfra", *b"free",
    *b"skip", *b"uuid", *b"prft",
];

/// Source coupée à `end` : rien n'est lu au-delà (fin d'un segment de variante).
struct Until<'a> {
    src: &'a dyn ByteSource,
    end: u64,
}

impl ByteSource for Until<'_> {
    fn len(&self) -> u64 {
        self.end
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        let end = offset.checked_add(buf.len() as u64).ok_or(ReadError::Eof)?;
        if end > self.end {
            return Err(ReadError::Eof);
        }
        self.src.read_at(offset, buf)
    }
}

/// Lecture des fragments, un à un.
#[derive(Debug, Clone, Default)]
pub struct FragmentReader {
    trex: HashMap<u32, Trex>,
    /// Temps de décodage suivant de chaque piste (au plus `max_tracks` pistes).
    next_dts: HashMap<u32, u64>,
    /// Échantillons encore permis (`None` : pas encore de lecture).
    budget: Option<u64>,
    index: u32,
    ranks: [u32; RANKED.len()],
    trailing: Option<Trailing>,
    /// `mp4-sample-limit` déjà émis : pistes déclarées (`trex`, au plus `max_tracks`), et une
    /// fois pour toutes les pistes inconnues (un `track_ID` forgé par `traf` ne multiplie pas
    /// le constat).
    limited: HashSet<u32>,
    limited_unknown: bool,
    /// Boîtes commencées avant cet octet : déjà jugées ([`FragmentReader::set_judged`]).
    judged: u64,
}

/// Lecture d'un fragment : constats et rangs.
struct Ctx<'a> {
    limits: &'a Limits,
    src_len: u64,
    index: u32,
    findings: Vec<Finding>,
    /// Fautes de structure.
    faults: Vec<Finding>,
    /// [`FragmentReader::judged`].
    judged: u64,
    /// Échantillons encore permis dans ce fragment (`Limits::max_fragment_samples`).
    fragment_left: u64,
}

impl Ctx<'_> {
    fn push(&mut self, mut f: Finding, track: Option<u32>) {
        f.track = track;
        f.fragment = Some(self.index);
        self.findings.push(f);
    }

    /// Faute de structure de la boîte (ou du reste) à `offset`, de type `kind` et de rang `rank`.
    fn fault(
        &mut self,
        def: &'static MsgDef,
        offset: u64,
        (kind, rank): (FourCc, u32),
        params: [(&'static str, u64); 2],
    ) {
        if offset < self.judged {
            return;
        }
        let mut f = Finding::new(
            def,
            Severity::Error,
            SubFamily::Structure,
            offset,
            BoxPath(vec![(kind, rank)]),
        );
        for (name, v) in params {
            if def.params.contains(&name) {
                f = f.param(name, Param::UInt(v));
            }
        }
        f.fragment = Some(self.index);
        self.faults.push(f);
    }

    /// Boîte lue `h` (rang `rank`) qui dépasse la fin `end` : tronquée.
    fn judge_end(&mut self, h: &BoxHeader, rank: u32, end: u64) {
        if h.end() > end {
            let params = [("size", h.size), ("available", end - h.offset)];
            self.fault(&MP4_BOX_TRUNCATED, h.offset, (h.kind, rank), params);
        }
    }

    fn count_limit(&mut self, offset: u64, path: BoxPath, kind: &str, limit: u32) {
        let f = Finding::new(
            &MP4_COUNT_LIMIT,
            Severity::Warning,
            SubFamily::Fragments,
            offset,
            path,
        )
        .param("kind", Param::Text(kind.into()))
        .param("limit", Param::UInt(u64::from(limit)));
        self.push(f, None);
    }

    fn read_limit(&mut self, offset: u64, path: BoxPath, size: u64, limit: u64) {
        let f = Finding::new(
            &MP4_BOX_READ_LIMIT,
            Severity::Warning,
            SubFamily::Structure,
            offset,
            path,
        )
        .param("size", Param::UInt(size))
        .param("limit", Param::UInt(limit));
        self.push(f, None);
    }
}

/// `emsg` de l'en-tête `h` (chemin `path`), lu au plus sur `max_config_bytes` + [`EMSG_DATA_MAX`]
/// octets ; chaînes coupées par cette borne : `mp4-box-read-limit`.
fn read_emsg(
    cx: &mut Ctx<'_>,
    src: &dyn ByteSource,
    h: &BoxHeader,
    path: BoxPath,
) -> Result<Emsg, ReadError> {
    let cap = cx
        .limits
        .max_config_bytes
        .saturating_add(EMSG_DATA_MAX as u64);
    let (b, present, _) = read_capped(src, h, cap)?;
    let (mut e, cut) = parse_emsg(&b, present, h.offset);
    e.size = h.size;
    if cut {
        cx.read_limit(h.offset, path, present, cap);
    }
    Ok(e)
}

/// Octets présents de la charge de `h` (bornée par la source), au plus `cap` ; vrai si coupée
/// par `cap`.
fn read_capped(
    src: &dyn ByteSource,
    h: &BoxHeader,
    cap: u64,
) -> Result<(Vec<u8>, u64, bool), ReadError> {
    let payload = h.payload();
    let present = payload.end.min(src.len()).saturating_sub(payload.start);
    let len = present.min(cap);
    let mut buf = vec![0u8; usize::try_from(len).map_err(|_| ReadError::Eof)?];
    src.read_at(payload.start, &mut buf)?;
    Ok((buf, present, present > cap))
}

/// Boîtes filles d'une charge en mémoire, lues à la demande : `(type, offset dans b, charge)`.
/// Une boîte coupée par la fin de `b` garde sa partie présente ; une taille invalide arrête la
/// liste. Au plus `max` filles : au-delà, l'itérateur s'arrête et [`Children::capped`] est vrai
/// (aucune liste gardée en mémoire : un `moof` forgé de millions de petites boîtes ne coûte que
/// son tampon).
fn boxes(b: &[u8], max: u32) -> Children<'_> {
    Children {
        b,
        at: 0,
        left: max,
        capped: false,
    }
}

/// Itérateur de [`boxes`].
struct Children<'a> {
    b: &'a [u8],
    at: usize,
    left: u32,
    capped: bool,
}

impl<'a> Iterator for Children<'a> {
    type Item = (FourCc, usize, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let (b, at) = (self.b, self.at);
        if b.len().saturating_sub(at) < 8 {
            return None;
        }
        if self.left == 0 {
            self.capped = true;
            return None;
        }
        let mut c = Cur::new(&b[at..]);
        let (Some(size), Some(kind)) = (c.u32(), c.fourcc()) else {
            return None;
        };
        let (size, header) = match size {
            0 => ((b.len() - at) as u64, 8u8),
            1 => (c.u64()?, 16),
            n => (u64::from(n), 8),
        };
        if size < u64::from(header) {
            self.at = b.len();
            return None;
        }
        let end = usize::try_from(size)
            .ok()
            .and_then(|s| at.checked_add(s))
            .map_or(b.len(), |e| e.min(b.len()));
        let start = at.saturating_add(usize::from(header)).min(end);
        self.at = end;
        self.left -= 1;
        Some((kind, at, &b[start..end]))
    }
}

/// Champs de `tfhd`.
#[derive(Debug, Default)]
pub(crate) struct Tfhd {
    pub(crate) flags: u32,
    pub(crate) track_id: u32,
    pub(crate) base: Option<u64>,
    pub(crate) entry: Option<u32>,
    pub(crate) duration: Option<u32>,
    pub(crate) size: Option<u32>,
    pub(crate) sample_flags: Option<u32>,
}

/// `mfhd` : `sequence_number`.
pub(crate) fn parse_mfhd(b: &[u8]) -> Option<u32> {
    let mut c = Cur::new(b);
    c.full().and_then(|_| c.u32())
}

/// `tfdt` : `baseMediaDecodeTime` (32 ou 64 bits selon la version).
pub(crate) fn parse_tfdt(b: &[u8]) -> Option<u64> {
    let mut r = Cur::new(b);
    match r.full()? {
        (1, _) => r.u64(),
        _ => r.u32().map(u64::from),
    }
}

/// En-tête d'un `trun` : version, drapeaux, compte, champs optionnels, octets par échantillon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrunHead {
    pub(crate) version: u8,
    pub(crate) flags: u32,
    pub(crate) count: u32,
    pub(crate) data_offset: Option<i32>,
    pub(crate) first_flags: Option<u32>,
}

/// Champs par échantillon d'un `trun` dans l'ordre : bit de drapeau et nom.
pub(crate) const TRUN_FIELDS: [(u32, &str); 4] = [
    (0x100, "sample_duration"),
    (0x200, "sample_size"),
    (0x400, "sample_flags"),
    (0x800, "sample_composition_time_offset"),
];

impl TrunHead {
    /// Lit l'en-tête ; `Err(compte)` si un champ optionnel manque après le compte.
    pub(crate) fn parse(c: &mut Cur<'_>) -> Option<Result<TrunHead, u32>> {
        let (version, flags) = c.full()?;
        let count = c.u32()?;
        let mut h = TrunHead {
            version,
            flags,
            count,
            data_offset: None,
            first_flags: None,
        };
        if flags & 0x01 != 0 {
            match c.i32() {
                Some(o) => h.data_offset = Some(o),
                None => return Some(Err(count)),
            }
        }
        if flags & 0x04 != 0 {
            match c.u32() {
                Some(f) => h.first_flags = Some(f),
                None => return Some(Err(count)),
            }
        }
        Some(Ok(h))
    }

    /// Octets par échantillon.
    pub(crate) fn per_sample(&self) -> usize {
        4 * (self.flags & 0xF00).count_ones() as usize
    }
}

pub(crate) fn parse_tfhd(b: &[u8]) -> Tfhd {
    let mut t = Tfhd::default();
    let mut c = Cur::new(b);
    let _ = (|| {
        let (_, flags) = c.full()?;
        t.flags = flags;
        t.track_id = c.u32()?;
        if flags & 0x01 != 0 {
            t.base = Some(c.u64()?);
        }
        let mut opt = |bit: u32| -> Option<Option<u32>> {
            if flags & bit == 0 {
                Some(None)
            } else {
                c.u32().map(Some)
            }
        };
        t.entry = opt(0x02)?;
        t.duration = opt(0x08)?;
        t.size = opt(0x10)?;
        t.sample_flags = opt(0x20)?;
        Some(())
    })();
    t
}

/// Défauts d'un `traf` : `tfhd` > `trex` > 0.
#[derive(Debug, Clone, Copy)]
struct Defaults {
    duration: u32,
    size: u32,
    flags: u32,
}

fn non_sync(flags: u32) -> bool {
    flags & 0x0001_0000 != 0
}

/// Lecture des `trun` d'un `traf` : position des données et temps de décodage courants.
struct Run<'a> {
    base: u64,
    cursor: u64,
    dts: u64,
    defaults: Defaults,
    entry: u32,
    /// Échantillons encore permis (budget du lecteur).
    budget: &'a mut u64,
    src_len: u64,
}

impl Run<'_> {
    /// Échantillons du `trun` `b` (rang `chunk`) ajoutés à `out` ; rend le compte annoncé et
    /// vrai si le budget a coupé la liste.
    fn trun(&mut self, bytes: &[u8], chunk: u32, out: &mut Vec<Sample>) -> (u64, bool) {
        let defaults = self.defaults;
        let mut c = Cur::new(bytes);
        let head = match TrunHead::parse(&mut c) {
            None => return (0, false),
            Some(Err(count)) => return (u64::from(count), false),
            Some(Ok(h)) => h,
        };
        let (flags, count, first_flags) = (head.flags, head.count, head.first_flags);
        if let Some(o) = head.data_offset {
            self.cursor = self.base.saturating_add_signed(i64::from(o));
        }
        let per = head.per_sample();
        let mut kept = u64::from(count);
        kept = match c.remaining().checked_div(per) {
            Some(k) => kept.min(k as u64),
            // Sans champ par échantillon : borné par la source.
            None => kept.min(self.src_len / u64::from(defaults.size.max(1)) + 1),
        };
        let capped = kept > *self.budget;
        kept = kept.min(*self.budget);
        let field = |c: &mut Cur<'_>, bit: u32, default: u32| {
            if flags & bit != 0 {
                c.u32()
            } else {
                Some(default)
            }
        };
        for i in 0..kept {
            let first = first_flags.filter(|_| i == 0).unwrap_or(defaults.flags);
            let (Some(duration), Some(size), Some(sflags), Some(cts)) = (
                field(&mut c, 0x100, defaults.duration),
                field(&mut c, 0x200, defaults.size),
                field(&mut c, 0x400, first),
                field(&mut c, 0x800, 0),
            ) else {
                break;
            };
            out.push(Sample {
                offset: self.cursor,
                size,
                dts: self.dts,
                // Version 0 : non signé, lu comme ctts (signé) ; version 1 : signé.
                cts_offset: i32::from_be_bytes(cts.to_be_bytes()),
                duration,
                sync: !non_sync(sflags),
                entry: self.entry,
                chunk,
            });
            *self.budget -= 1;
            self.cursor = self.cursor.saturating_add(u64::from(size));
            self.dts = self.dts.saturating_add(u64::from(duration));
        }
        (u64::from(count), capped)
    }
}

/// Boîtes qui précèdent un `moof` : début du fragment, `styp`, `sidx`, `emsg`.
struct Side {
    start: u64,
    styp: Option<Brands>,
    sidx: Vec<Sidx>,
    emsg: Vec<Emsg>,
}

impl FragmentReader {
    /// Lecteur pour le film `movie` (ses `trex`) ; `None` : fragment seul, `trex` inconnus.
    #[must_use]
    pub fn new(movie: Option<&Movie>) -> FragmentReader {
        let mut r = FragmentReader::default();
        if let Some(m) = movie {
            r.set_movie(m);
        }
        r
    }

    /// Nouveau segment d'initialisation : ses `trex` remplacent les précédents. Le budget
    /// d'échantillons et la suite des temps de décodage sont gardés.
    pub fn set_movie(&mut self, movie: &Movie) {
        self.trex = movie
            .extends
            .iter()
            .flat_map(|e| &e.trex)
            .map(|t| (t.track_id, t.clone()))
            .collect();
    }

    /// Temps de décodage de fin des tables du `moov` de la piste `track` : un `traf` sans `tfdt`
    /// de cette piste avant tout autre la continue (ISO 14496-12 : somme des durées de tous les
    /// échantillons précédents, ceux du `moov` compris). Sans effet au-delà de
    /// `Limits::max_tracks` pistes suivies.
    pub fn seed_dts(&mut self, track: u32, dts: u64, limits: &Limits) {
        if self.next_dts.len() < limits.max_tracks as usize || self.next_dts.contains_key(&track) {
            self.next_dts.insert(track, dts);
        }
    }

    /// Boîtes lues après le dernier fragment par le dernier appel de [`Self::next`] qui a rendu
    /// `Ok(None)` (voir le module), retirées ; `None` s'il n'y en avait pas.
    pub fn take_trailing(&mut self) -> Option<Trailing> {
        self.trailing.take()
    }

    /// Boîtes commencées avant `offset` déjà jugées par ailleurs (`crate::read_tree` jusqu'au
    /// `moov`) : leurs fautes de structure ne sont pas rendues une 2e fois.
    pub fn set_judged(&mut self, offset: u64) {
        self.judged = offset;
    }

    fn rank(&mut self, kind: FourCc) -> u32 {
        match RANKED.iter().position(|k| *k == kind) {
            Some(i) => {
                let r = self.ranks[i];
                self.ranks[i] = r.saturating_add(1);
                r
            }
            None => 0,
        }
    }

    /// Boîtes de premier niveau à partir de `from` jusqu'au 1er `moof` : `styp`, `sidx`,
    /// `emsg` gardés ; `None` sans `moof` lisible (ou après `max_boxes` boîtes : constat en
    /// attente).
    fn scan(
        &mut self,
        cx: &mut Ctx<'_>,
        src: &dyn ByteSource,
        from: u64,
        end: u64,
        cancel: &AtomicBool,
    ) -> Result<Option<(Side, BoxHeader, u32)>, ReadError> {
        let limits = cx.limits;
        let mut side = Side {
            start: from,
            styp: None,
            sidx: Vec::new(),
            emsg: Vec::new(),
        };
        let mut pos = from;
        let mut scanned = 0u32;
        // Constat de coupe `sidx`, `emsg` déjà émis pour ce fragment.
        let mut side_cut = [false; 2];
        let max_side = limits.max_side_boxes as usize;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            let h = match parse_header(src, pos, end)? {
                HeaderRead::Header(h) if !h.size_invalid() => h,
                bad => {
                    match bad {
                        HeaderRead::End => {}
                        HeaderRead::Short {
                            needed,
                            available,
                            kind,
                        } => {
                            let kind = kind.unwrap_or(NO_KIND);
                            let at = (kind, self.rank(kind));
                            let params = [("needed", u64::from(needed)), ("available", available)];
                            cx.fault(&MP4_BOX_HEADER_TRUNCATED, pos, at, params);
                        }
                        HeaderRead::Header(h) => {
                            let at = (h.kind, self.rank(h.kind));
                            let params = [("size", h.size), ("available", end - pos)];
                            cx.fault(&MP4_BOX_SIZE_INVALID, pos, at, params);
                        }
                    }
                    self.keep_trailing(side, pos, cx);
                    return Ok(None);
                }
            };
            if scanned >= limits.max_boxes {
                let f = Finding::new(
                    &MP4_BOX_LIMIT,
                    Severity::Warning,
                    SubFamily::Fragments,
                    h.offset,
                    BoxPath::default(),
                )
                .param("kind", Param::Text("boxes".into()))
                .param("limit", Param::UInt(u64::from(limits.max_boxes)));
                cx.push(f, None);
                self.keep_trailing(side, pos, cx);
                return Ok(None);
            }
            scanned += 1;
            let rank = self.rank(h.kind);
            let path = || BoxPath(vec![(h.kind, rank)]);
            cx.judge_end(&h, rank, end);
            match &h.kind {
                b"moof" => return Ok(Some((side, h, rank))),
                b"ftyp" | b"moov" => {
                    side = Side {
                        start: h.end(),
                        styp: None,
                        sidx: Vec::new(),
                        emsg: Vec::new(),
                    };
                    cx.findings.clear();
                    side_cut = [false; 2];
                }
                b"styp" if side.styp.is_none() => {
                    let (b, _, _) = read_capped(src, &h, limits.max_config_bytes)?;
                    side.styp = Brands::parse(&b);
                }
                b"sidx" if side.sidx.len() < max_side => {
                    let cap = limits.max_box_bytes.min(SIDX_MAX);
                    let (b, present, cut) = read_capped(src, &h, cap)?;
                    if cut {
                        cx.read_limit(h.offset, path(), present, cap);
                    }
                    side.sidx
                        .extend(parse_sidx(&b, h.offset).map(|s| Sidx { end: h.end(), ..s }));
                }
                b"emsg" if side.emsg.len() < max_side => {
                    side.emsg.push(read_emsg(cx, src, &h, path())?);
                }
                b"sidx" if !side_cut[0] => {
                    side_cut[0] = true;
                    cx.count_limit(h.offset, path(), "sidx", limits.max_side_boxes);
                }
                b"emsg" if !side_cut[1] => {
                    side_cut[1] = true;
                    cx.count_limit(h.offset, path(), "emsg", limits.max_side_boxes);
                }
                _ => {}
            }
            pos = h.end();
        }
    }

    /// Garde les boîtes lues sans `moof` à leur suite (et les constats de cette lecture).
    fn keep_trailing(&mut self, side: Side, pos: u64, cx: &mut Ctx<'_>) {
        let mut findings = std::mem::take(&mut cx.findings);
        findings.append(&mut cx.faults);
        if side.styp.is_none()
            && side.sidx.is_empty()
            && side.emsg.is_empty()
            && findings.is_empty()
        {
            return;
        }
        let findings = findings
            .into_iter()
            .map(|mut f| {
                f.fragment = None;
                f
            })
            .collect();
        self.trailing = Some(Trailing {
            range: side.start..pos.max(side.start),
            styp: side.styp,
            sidx: side.sidx,
            emsg: side.emsg,
            findings,
        });
    }

    /// `mdat` du `moof` qui finit à `after` : au plus [`MDAT_SEARCH`] boîtes sautées ; les
    /// `emsg` intercalés sont ajoutés à `emsg` si le `mdat` est trouvé.
    fn find_mdat(
        &mut self,
        cx: &mut Ctx<'_>,
        src: &dyn ByteSource,
        after: u64,
        end: u64,
        emsg: &mut Vec<Emsg>,
    ) -> Result<Option<BoxHeader>, ReadError> {
        let mut skipped = Vec::new();
        let mut pos = after;
        for _ in 0..=MDAT_SEARCH {
            // Boîte illisible ou hors de la plage : jugée par la lecture qui reprend au `moof`.
            let h = match parse_header(src, pos, end)? {
                HeaderRead::Header(h) if !h.size_invalid() => h,
                _ => return Ok(None),
            };
            match &h.kind {
                b"mdat" => {
                    for s in skipped {
                        let s: BoxHeader = s;
                        let rank = self.rank(s.kind);
                        if &s.kind == b"emsg" && emsg.len() < cx.limits.max_side_boxes as usize {
                            emsg.push(read_emsg(cx, src, &s, BoxPath(vec![(s.kind, rank)]))?);
                        }
                    }
                    let rank = self.rank(h.kind);
                    cx.judge_end(&h, rank, end);
                    return Ok(Some(h));
                }
                b"moof" | b"styp" | b"sidx" | b"ftyp" | b"moov" => return Ok(None),
                _ => {
                    pos = h.end();
                    skipped.push(h);
                }
            }
        }
        Ok(None)
    }

    /// Fragment suivant à partir de `from` (boîtes de premier niveau, jusqu'à `end`, borné à la
    /// source) ;
    /// `Ok(None)` : fin, plus de `moof`, ou boîte illisible. Un `ftyp` ou un `moov` rencontré
    /// repousse le début du fragment après lui (le lecteur ne lit pas le `moov` : voir
    /// [`Self::set_movie`]).
    ///
    /// Les boîtes lues sans `moof` à leur suite sont gardées pour [`Self::take_trailing`].
    ///
    /// # Errors
    /// Erreur de la source, ou [`ReadError::Cancelled`] (`cancel`, vu avant chaque boîte de
    /// premier niveau et chaque `traf`) ; les coupes sont des constats ([`Fragment::findings`]).
    pub fn next(
        &mut self,
        src: &dyn ByteSource,
        from: u64,
        end: u64,
        limits: &Limits,
        cancel: &AtomicBool,
    ) -> Result<Option<Fragment>, ReadError> {
        self.trailing = None;
        let src_len = src.len();
        let end = end.min(src_len);
        let src = &Until { src, end };
        let mut cx = Ctx {
            limits,
            src_len,
            index: self.index,
            findings: Vec::new(),
            faults: Vec::new(),
            judged: self.judged,
            fragment_left: limits.max_fragment_samples,
        };
        let Some((mut side, moof, moof_rank)) = self.scan(&mut cx, src, from, end, cancel)? else {
            return Ok(None);
        };
        let moof_path = BoxPath(vec![(*b"moof", moof_rank)]);
        let (buf, present, cut) = read_capped(src, &moof, limits.max_box_bytes)?;
        if cut {
            cx.read_limit(
                moof.offset,
                moof_path.clone(),
                present,
                limits.max_box_bytes,
            );
        }
        let mut sequence = None;
        let mut trafs = Vec::new();
        let mut prev_end = None;
        let mut children = boxes(&buf, limits.max_boxes);
        let payload = moof.payload().start;
        for (kind, at, body) in children.by_ref() {
            match &kind {
                b"mfhd" if sequence.is_none() => sequence = parse_mfhd(body),
                b"traf" => {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(ReadError::Cancelled);
                    }
                    if trafs.len() >= limits.max_tracks as usize {
                        cx.count_limit(
                            moof.offset,
                            moof_path.clone(),
                            "track-fragments",
                            limits.max_tracks,
                        );
                        break;
                    }
                    let mut path = moof_path.clone();
                    path.0
                        .push((*b"traf", u32::try_from(trafs.len()).unwrap_or(u32::MAX)));
                    let traf_at = payload + at as u64;
                    let body_at = traf_at + header_len(&buf, at) as u64;
                    let at = (traf_at, body_at);
                    let t = self.traf(&mut cx, body, at, moof.offset, &mut prev_end, path);
                    trafs.push(t);
                }
                _ => {}
            }
        }
        if children.capped {
            cx.count_limit(moof.offset, moof_path, "child-boxes", limits.max_boxes);
        }
        let mut range_end = moof.end();
        let mut mdat = None;
        if let Some(m) = self.find_mdat(&mut cx, src, moof.end(), end, &mut side.emsg)? {
            mdat = Some(m.payload());
            range_end = m.end();
        }
        let f = Fragment {
            index: self.index,
            range: side.start..range_end,
            moof_offset: moof.offset,
            sequence,
            styp: side.styp,
            sidx: side.sidx,
            emsg: side.emsg,
            trafs,
            mdat,
            findings: cx.findings,
            faults: cx.faults,
        };
        self.index = self.index.saturating_add(1);
        Ok(Some(f))
    }

    /// Un `traf` (offsets de la boîte et de sa charge) : défauts, base des données, échantillons
    /// de ses `trun`.
    fn traf(
        &mut self,
        cx: &mut Ctx<'_>,
        body: &[u8],
        (traf_at, body_at): (u64, u64),
        moof_offset: u64,
        prev_end: &mut Option<u64>,
        path: BoxPath,
    ) -> Traf {
        // Deux parcours paresseux (`tfhd` et `tfdt` d'abord, puis les `trun`), sans liste des
        // filles : au plus `max_boxes` chacun.
        let max = cx.limits.max_boxes;
        let (mut tfhd, mut tfdt) = (None, None);
        let mut decl = FlagDecl {
            traf: traf_at,
            ..FlagDecl::default()
        };
        let mut children = boxes(body, max);
        for (kind, at, b) in children.by_ref() {
            match &kind {
                b"tfhd" if tfhd.is_none() => tfhd = Some((body_at + at as u64, parse_tfhd(b))),
                b"tfdt" if tfdt.is_none() => tfdt = Some(parse_tfdt(b)),
                _ => {}
            }
        }
        if children.capped {
            cx.count_limit(moof_offset, path.clone(), "child-boxes", max);
        }
        decl.tfhd = tfhd.as_ref().map(|t| t.0);
        let tfhd = tfhd.map(|t| t.1).unwrap_or_default();
        let tfdt = tfdt.flatten();
        let trex = self.trex.get(&tfhd.track_id);
        decl.tfhd_flags = tfhd.sample_flags.is_some();
        decl.trex = trex.map(|t| t.offset);
        let d = Defaults {
            duration: tfhd.duration.or(trex.map(|t| t.duration)).unwrap_or(0),
            size: tfhd.size.or(trex.map(|t| t.size)).unwrap_or(0),
            flags: tfhd.sample_flags.or(trex.map(|t| t.flags)).unwrap_or(0),
        };
        let entry = tfhd.entry.or(trex.map(|t| t.entry)).unwrap_or(1);
        let base = match tfhd.base {
            Some(b) => b,
            None if tfhd.flags & 0x02_0000 != 0 => moof_offset,
            None => prev_end.unwrap_or(moof_offset),
        };
        let track = tfhd.track_id;
        let dts = tfdt
            .or_else(|| self.next_dts.get(&track).copied())
            .unwrap_or(0);
        let mut out = Vec::new();
        let mut announced = 0u64;
        let mut capped = false;
        // Budget du lecteur, borné par ce qui reste au fragment.
        let reader_left = self.budget.get_or_insert(cx.limits.max_samples);
        let mut allowed = (*reader_left).min(cx.fragment_left);
        let mut run = Run {
            base,
            cursor: base,
            dts,
            defaults: d,
            entry,
            budget: &mut allowed,
            src_len: cx.src_len,
        };
        for (j, (_, at, b)) in boxes(body, max).filter(|c| &c.0 == b"trun").enumerate() {
            let chunk = u32::try_from(j + 1).unwrap_or(u32::MAX);
            let before = out.len();
            let (count, cut) = run.trun(b, chunk, &mut out);
            if out.len() > before {
                decl.truns.push(TrunDecl::of(chunk, b, body_at + at as u64));
            }
            announced = announced.saturating_add(count);
            capped |= cut;
        }
        let (cursor, dts) = (run.cursor, run.dts);
        let used = out.len() as u64;
        if let Some(left) = self.budget.as_mut() {
            *left = left.saturating_sub(used);
        }
        cx.fragment_left = cx.fragment_left.saturating_sub(used);
        *prev_end = Some(cursor);
        let known = self.trex.contains_key(&track);
        if capped
            && if known {
                self.limited.insert(track)
            } else {
                !std::mem::replace(&mut self.limited_unknown, true)
            }
        {
            let f = Finding::new(
                &MP4_SAMPLE_LIMIT,
                Severity::Warning,
                SubFamily::Fragments,
                moof_offset,
                path.clone(),
            )
            .param("track", Param::UInt(u64::from(track)))
            .param("limit", Param::UInt(out.len() as u64))
            .param("announced", Param::UInt(announced));
            cx.push(f, known.then_some(track));
        }
        if self.next_dts.len() < cx.limits.max_tracks as usize || self.next_dts.contains_key(&track)
        {
            self.next_dts.insert(track, dts);
        }
        Traf {
            track_id: track,
            tfdt,
            entry,
            samples: out,
            flag_decl: FlagDecl { path, ..decl },
        }
    }
}

/// Longueur de l'en-tête de la boîte à `at` dans `b` (16 pour une taille sur 64 bits).
fn header_len(b: &[u8], at: usize) -> usize {
    if b.get(at..at + 4) == Some(&[0, 0, 0, 1]) {
        16
    } else {
        8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tfhd_optional_fields() {
        let mut b = vec![0, 0, 0, 0x3B, 0, 0, 0, 7];
        b.extend(9u64.to_be_bytes());
        for v in [2u32, 3, 4, 5] {
            b.extend(v.to_be_bytes());
        }
        let t = parse_tfhd(&b);
        assert_eq!((t.track_id, t.base, t.entry), (7, Some(9), Some(2)));
        assert_eq!(
            (t.duration, t.size, t.sample_flags),
            (Some(3), Some(4), Some(5))
        );
        // Coupé : ce qui précède la coupe est gardé.
        let t = parse_tfhd(&b[..12]);
        assert_eq!((t.track_id, t.base), (7, None));
    }

    #[test]
    fn child_boxes_tolerate_cuts() {
        let b = [
            0, 0, 0, 10, b'a', b'b', b'c', b'd', 1, 2, 0, 0, 0, 4, b'x', b'x', b'x', b'x',
        ];
        let v: Vec<_> = boxes(&b, u32::MAX).collect();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].2, [1, 2]);
        let v: Vec<_> = boxes(&b[..9], u32::MAX).collect();
        assert_eq!(v[0].2, [1]);
        // Plafond : 2 filles lues sur 3, coupe signalée ; sans coupe, `capped` reste faux.
        let three = [[0u8, 0, 0, 8, b'f', b'r', b'e', b'e']; 3].concat();
        let mut it = boxes(&three, 2);
        assert_eq!(it.by_ref().count(), 2);
        assert!(it.capped);
        let mut it = boxes(&three, 3);
        assert_eq!(it.by_ref().count(), 3);
        assert!(!it.capped);
    }
}
