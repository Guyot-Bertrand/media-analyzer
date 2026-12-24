//! Arbre des boîtes : en-têtes et positions de toutes les boîtes d'une plage, conteneurs connus
//! descendus, charges des feuilles jamais lues (un `mdat` n'est lu que par son en-tête).
//!
//! # Fautes et reprise
//!
//! - Une boîte qui dépasse la plage lue au premier niveau est **tronquée**
//!   ([`BoxState::Truncated`], `mp4-box-truncated`) ; une boîte qui dépasse son parent
//!   **déborde** ([`BoxState::Overflow`], `mp4-box-overflow`). Ce qui en est lisible (jusqu'à la
//!   fin de la plage ou du parent) est lu, ses filles comprises, puis la lecture reprend au
//!   parent. Les filles d'une boîte en faute qui en franchissent la fin lisible ont le même état,
//!   sans message : un seul message par faute.
//! - Une taille inférieure à l'en-tête (`mp4-box-size-invalid`), moins de 8 octets en fin de
//!   parent (`mp4-box-remnant`) ou un en-tête coupé par la fin du fichier
//!   (`mp4-box-header-truncated`) : impossible de savoir où est la boîte suivante. Le reste de
//!   la région forme une boîte [`BoxState::Invalid`] (type lu s'il l'a été, sinon
//!   [`NO_KIND`]), sans filles, pour que l'arbre couvre tous les octets et que le constat
//!   désigne un nœud ; la lecture reprend au niveau du dessus.
//! - Chaque constat désigne un nœud ([`BoxTree::node_at`]), sauf `mp4-box-limit` de nombre au
//!   premier niveau (chemin vide : le fichier).
//! - Limites ([`Limits`]) : au-delà de `max_depth`, un conteneur n'est pas descendu
//!   ([`BoxState::LimitReached`], un message par branche) ; au-delà de `max_boxes` boîtes, la
//!   lecture s'arrête (un message, le conteneur coupé en [`BoxState::LimitReached`]).
//!
//! Une boîte ni conteneur ni feuille connue est [`BoxState::Opaque`] (type, offset, taille),
//! sans message.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::{MsgDef, Param, Severity};

use crate::finding::{Finding, SubFamily};
use crate::header::{BoxHeader, FourCc, HeaderRead, be_u32, parse_header};
use crate::messages::{
    MP4_BOX_HEADER_TRUNCATED, MP4_BOX_LIMIT, MP4_BOX_OVERFLOW, MP4_BOX_REMNANT,
    MP4_BOX_SIZE_INVALID, MP4_BOX_TRUNCATED,
};
use crate::path::BoxPath;
use crate::source::{ByteSource, ReadError};

/// Bornes de la lecture d'un fichier hostile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Profondeur maximale (premier niveau : 1) ; un conteneur à cette profondeur n'est pas
    /// descendu.
    pub max_depth: u8,
    /// Boîtes gardées au plus dans un arbre (ou une liste de filles).
    pub max_boxes: u32,
    /// Taille maximale d'une boîte feuille lue en entier (champs des boîtes connues).
    pub max_box_bytes: u64,
    /// Taille maximale d'une boîte de configuration lue (`avcC`, `hvcC`, `esds`…), bien plus
    /// petite que celle d'une table.
    pub max_config_bytes: u64,
    /// Échantillons gardés au plus pour tout un film (budget commun à ses pistes, voir
    /// `SampleBudget`) : le compte d'un `stsz` à taille constante n'est borné par aucun octet
    /// présent.
    pub max_samples: u64,
    /// Échantillons gardés au plus par fragment (`moof`), dans le budget `max_samples`.
    pub max_fragment_samples: u64,
    /// Pistes lues au plus dans un `moov`.
    pub max_tracks: u32,
    /// Entrées d'échantillon lues au plus par piste (`stsd`).
    pub max_sample_entries: u32,
    /// Unités (jeux de paramètres) gardées au plus par enregistrement de configuration.
    pub max_parameter_sets: u32,
    /// Boîtes d'accompagnement gardées au plus : `emsg` et `sidx` d'un fragment, `pssh` d'un
    /// film.
    pub max_side_boxes: u32,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_depth: 16,
            max_boxes: 1_000_000,
            max_box_bytes: 64 << 20,
            max_config_bytes: 64 << 10,
            max_samples: 8_000_000,
            max_fragment_samples: 1_000_000,
            max_tracks: 1024,
            max_sample_entries: 256,
            max_parameter_sets: 256,
            max_side_boxes: 1024,
        }
    }
}

/// État d'une boîte dans l'arbre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxState {
    Ok,
    /// Dépasse la fin de la plage lue : `available` octets présents à partir de son offset.
    Truncated {
        available: u64,
    },
    /// Dépasse son parent, qui finit à `parent_end`.
    Overflow {
        parent_end: u64,
    },
    /// Type inconnu : type, offset et taille seulement.
    Opaque,
    /// Conteneur non descendu (ou descendu en partie) : limite de profondeur ou de nombre.
    LimitReached,
    /// Reste d'une région qui ne se lit pas en boîtes : taille annoncée (`declared`) inférieure
    /// à l'en-tête, ou pas d'en-tête lisible (`None` : moins de 8 octets avant la fin du parent,
    /// en-tête coupé par la fin du fichier). La boîte couvre ce reste, sans filles.
    Invalid {
        declared: Option<u64>,
    },
}

/// Type d'une boîte [`BoxState::Invalid`] dont l'en-tête n'a pas pu être lu.
pub const NO_KIND: FourCc = [0; 4];

impl BoxState {
    /// Tronquée ou débordante.
    #[must_use]
    pub fn is_fault(&self) -> bool {
        matches!(self, BoxState::Truncated { .. } | BoxState::Overflow { .. })
    }
}

/// Boîte de l'arbre : en-tête, parent, rang parmi les sœurs de même type, filles (indices dans
/// [`BoxTree::nodes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxNode {
    pub header: BoxHeader,
    pub parent: Option<u32>,
    /// Rang parmi les sœurs de même type qui la précèdent (0 pour la 1re), noté à la lecture :
    /// [`BoxTree::path_of`] ne parcourt pas les sœurs.
    pub rank: u32,
    pub children: Vec<u32>,
    pub state: BoxState,
}

/// Arbre des boîtes d'une plage, dans l'ordre du fichier, et constats de la lecture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoxTree {
    pub nodes: Vec<BoxNode>,
    pub roots: Vec<u32>,
    pub findings: Vec<Finding>,
}

impl BoxTree {
    /// Boîtes dont les types, depuis le premier niveau, sont exactement `path`, dans l'ordre du
    /// fichier.
    #[must_use]
    pub fn find(&self, path: &[FourCc]) -> Vec<u32> {
        let Some((first, rest)) = path.split_first() else {
            return Vec::new();
        };
        let mut level: Vec<u32> = self
            .roots
            .iter()
            .copied()
            .filter(|&n| self.kind(n) == *first)
            .collect();
        for k in rest {
            level = level
                .iter()
                .flat_map(|&n| self.nodes[n as usize].children.iter().copied())
                .filter(|&c| self.kind(c) == *k)
                .collect();
        }
        level
    }

    /// Chemin de la boîte `node` (types et rangs parmi les sœurs de même type) : temps de
    /// l'ordre de sa profondeur (rangs notés à la lecture, [`BoxNode::rank`]).
    ///
    /// # Panics
    /// `node` hors de l'arbre.
    #[must_use]
    pub fn path_of(&self, node: u32) -> BoxPath {
        let mut out = Vec::new();
        let mut cur = Some(node);
        while let Some(n) = cur {
            let b = &self.nodes[n as usize];
            out.push((b.header.kind, b.rank));
            cur = b.parent;
        }
        out.reverse();
        BoxPath(out)
    }

    /// Boîte au chemin `path` (types et rangs, voir [`Self::path_of`]).
    #[must_use]
    pub fn node_at(&self, path: &BoxPath) -> Option<u32> {
        let mut level: &[u32] = &self.roots;
        let mut found = None;
        for &(kind, rank) in &path.0 {
            let n = level
                .iter()
                .copied()
                .filter(|&n| self.kind(n) == kind)
                .nth(rank as usize)?;
            found = Some(n);
            level = &self.nodes[n as usize].children;
        }
        found
    }

    /// Boîte qui commence à `offset` (nœuds dans l'ordre du fichier : recherche dichotomique).
    #[must_use]
    pub fn node_starting_at(&self, offset: u64) -> Option<u32> {
        let k = self.nodes.partition_point(|n| n.header.offset < offset);
        let n = self.nodes.get(k)?;
        (n.header.offset == offset).then(|| u32::try_from(k).ok())?
    }

    fn kind(&self, n: u32) -> FourCc {
        self.nodes[n as usize].header.kind
    }
}

/// Façon de descendre dans une boîte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    /// Feuille.
    No,
    /// Filles dès le début de la charge.
    Plain,
    /// Version et drapeaux (4 octets) avant les filles.
    Full,
    /// Boîte complète et nombre d'entrées (`stsd`, `dref` : 8 octets) avant les entrées.
    Entries { skip: u8 },
    /// Entrée d'échantillon : champs fixes avant les boîtes filles (visuelle 78, audio 28, plus
    /// 16 ou 36 pour une description de son `QuickTime` v1 ou v2, décidé à la lecture).
    SampleEntry { skip: u16 },
    /// `meta` : boîte complète ISO ou boîte simple `QuickTime`, décidé en regardant les 4 premiers
    /// octets (nuls : version et drapeaux).
    Meta,
}

/// Champs fixes d'une entrée d'échantillon audio (`AudioSampleEntry`).
const AUDIO_SKIP: u16 = 28;

/// Façon de descendre dans une boîte de type `kind` dont le parent est `parent`.
#[must_use]
pub fn container(kind: FourCc, parent: Option<FourCc>) -> Container {
    match parent.as_ref() {
        Some(b"stsd") => return sample_entry(kind),
        // Éléments d'une liste de métadonnées : boîtes de `data`.
        Some(b"ilst") => return Container::Plain,
        // Atomes de `wave` (QuickTime) : feuilles, y compris le `mp4a` de 12 octets.
        Some(b"wave") => return Container::No,
        _ => {}
    }
    match &kind {
        b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"dinf" | b"edts" | b"mvex" | b"moof"
        | b"traf" | b"mfra" | b"udta" | b"tref" | b"sinf" | b"schi" | b"wave" | b"ilst" => {
            Container::Plain
        }
        b"meta" => Container::Meta,
        b"stsd" | b"dref" => Container::Entries { skip: 8 },
        _ => Container::No,
    }
}

fn sample_entry(kind: FourCc) -> Container {
    match &kind {
        b"avc1" | b"avc2" | b"avc3" | b"avc4" | b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" | b"dva1"
        | b"dvav" | b"vvc1" | b"vvi1" | b"mp4v" | b"encv" | b"vp08" | b"vp09" | b"av01"
        | b"s263" | b"mjp2" | b"jpeg" | b"m2v1" | b"apch" | b"apcn" | b"apcs" | b"apco"
        | b"ap4h" => Container::SampleEntry { skip: 78 },
        b"mp4a" | b"ac-3" | b"ec-3" | b"ac-4" | b"enca" | b"lpcm" | b"Opus" | b"fLaC" | b"alac"
        | b"sowt" | b"twos" | b"ipcm" | b"fpcm" | b"mha1" | b"mhm1" | b".mp3" | b"samr"
        | b"sawb" => Container::SampleEntry { skip: AUDIO_SKIP },
        b"evte" | b"wvtt" => Container::SampleEntry { skip: 8 },
        _ => Container::No,
    }
}

/// Boîte connue : conteneur, fille de `tref` ou de `wave`, ou type du registre (UUID connu pour
/// une boîte `uuid`).
fn known(kind: FourCc, uuid: Option<&[u8; 16]>, parent: Option<FourCc>) -> bool {
    container(kind, parent) != Container::No
        || matches!(parent.as_ref(), Some(b"tref" | b"wave"))
        || crate::registry::box_info(kind, uuid).is_some()
}

/// Partie lisible d'une boîte (ou de la plage lue) où chercher des boîtes.
#[derive(Debug, Clone, Copy)]
struct Region {
    start: u64,
    /// Fin lisible : jamais au-delà de la source.
    end: u64,
    /// La boîte propriétaire est en faute : les filles qui franchissent `end` prennent son état
    /// sans message.
    faulty: bool,
    /// Plage du premier niveau.
    top: bool,
    /// Type de la boîte propriétaire.
    owner: Option<FourCc>,
    /// Profondeur des boîtes de la région (premier niveau : 1).
    depth: usize,
}

/// Boîte lue dans une région.
struct Entry {
    header: BoxHeader,
    state: BoxState,
    /// Conteneur non descendu à cause de `max_depth`.
    depth_limited: bool,
    inner: Option<Region>,
}

/// Cause d'une boîte [`BoxState::Invalid`].
#[derive(Debug, Clone, Copy)]
enum Invalid {
    /// En-tête coupé par la fin de la source.
    Short { needed: u8, available: u64 },
    /// Moins de 8 octets avant la fin de la région (qui est dans la source).
    Remnant { room: u64 },
    /// Taille annoncée inférieure à l'en-tête.
    Size { declared: u64 },
}

enum Step {
    Done,
    Box(Entry),
    /// Reste de la région en boîte invalide : dernière boîte de la région.
    Invalid(BoxHeader, Invalid),
}

/// Boîte invalide couvrant `pos..end`, sans en-tête lisible.
fn remnant(pos: u64, end: u64, kind: Option<FourCc>) -> BoxHeader {
    BoxHeader {
        kind: kind.unwrap_or(NO_KIND),
        uuid: None,
        offset: pos,
        header_len: 0,
        size: end - pos,
        to_end: false,
        large: false,
    }
}

fn read_bytes<const N: usize>(
    src: &dyn ByteSource,
    at: u64,
    end: u64,
) -> Result<Option<[u8; N]>, ReadError> {
    if at.saturating_add(N as u64) > end {
        return Ok(None);
    }
    let mut b = [0u8; N];
    src.read_at(at, &mut b)?;
    Ok(Some(b))
}

/// Boîte plausible à `at` : vide (fin de l'entrée), ou en-tête dont la taille tient dans
/// l'entrée et dont le type est imprimable.
fn plausible(src: &dyn ByteSource, at: u64, end: u64) -> Result<bool, ReadError> {
    if at == end {
        return Ok(true);
    }
    let Some(h) = read_bytes::<8>(src, at, end)? else {
        return Ok(false);
    };
    let size = u64::from(be_u32(&h));
    Ok(size >= 8
        && at.saturating_add(size) <= end
        && h[4..].iter().all(|b| (0x20..0x7f).contains(b)))
}

/// Début des filles d'un conteneur dont la charge commence à `payload` et la partie lisible
/// finit à `end` ; `None` si la charge est trop courte pour ses champs fixes.
fn children_start(
    src: &dyn ByteSource,
    c: Container,
    payload: u64,
    end: u64,
) -> Result<Option<u64>, ReadError> {
    let skip = match c {
        Container::No => return Ok(None),
        Container::Plain => 0,
        Container::Full => 4,
        Container::Entries { skip } => u64::from(skip),
        Container::Meta => match read_bytes::<4>(src, payload, end)? {
            Some([0, 0, 0, 0]) => 4,
            Some(_) => 0,
            None => return Ok(None),
        },
        Container::SampleEntry { skip } if skip == AUDIO_SKIP => {
            // Description de son QuickTime : version (2 octets après le data_reference_index),
            // 16 (v1) ou 36 (v2) octets de plus quand les filles y sont plausibles.
            let base = u64::from(AUDIO_SKIP);
            let extra = match read_bytes::<2>(src, payload.saturating_add(8), end)? {
                Some([0, 1]) => 16,
                Some([0, 2]) => 36,
                _ => 0,
            };
            if extra > 0 && plausible(src, payload.saturating_add(base + extra), end)? {
                base + extra
            } else {
                base
            }
        }
        Container::SampleEntry { skip } => u64::from(skip),
    };
    let start = payload.saturating_add(skip);
    Ok((start <= end).then_some(start))
}

fn step(src: &dyn ByteSource, pos: u64, r: &Region, limits: &Limits) -> Result<Step, ReadError> {
    let len = src.len();
    if pos >= r.end {
        return Ok(Step::Done);
    }
    let room = r.end - pos;
    if room < 8 && !(r.top && r.end >= len) {
        return Ok(Step::Invalid(
            remnant(pos, r.end, None),
            Invalid::Remnant { room },
        ));
    }
    let h = match parse_header(src, pos, r.end)? {
        HeaderRead::End => return Ok(Step::Done),
        HeaderRead::Short {
            needed,
            available,
            kind,
        } => {
            return Ok(Step::Invalid(
                remnant(pos, r.end, kind),
                Invalid::Short { needed, available },
            ));
        }
        HeaderRead::Header(h) => h,
    };
    if h.size_invalid() {
        let declared = h.size;
        let h = BoxHeader {
            size: r.end - pos,
            ..h
        };
        return Ok(Step::Invalid(h, Invalid::Size { declared }));
    }
    let end = h.end();
    let (mut state, inner_end) = if end > r.end {
        // Tronquée si la fin lisible est celle de la plage (premier niveau) ou de la source (sous
        // une boîte tronquée) ; sinon elle déborde de la fin lisible de son parent, qui peut
        // être celle d'un ancêtre (sous une boîte qui déborde).
        let state = if r.top || (r.faulty && r.end >= len) {
            BoxState::Truncated {
                available: r.end - h.offset,
            }
        } else {
            BoxState::Overflow { parent_end: r.end }
        };
        (state, r.end)
    } else {
        (BoxState::Ok, end)
    };
    let c = container(h.kind, r.owner);
    let mut depth_limited = false;
    let mut inner = None;
    if let Some(start) = children_start(src, c, h.payload().start, inner_end)? {
        if r.depth >= usize::from(limits.max_depth) {
            depth_limited = start < inner_end;
            if depth_limited && state == BoxState::Ok {
                state = BoxState::LimitReached;
            }
        } else {
            inner = Some(Region {
                start,
                end: inner_end,
                faulty: state.is_fault(),
                top: false,
                owner: Some(h.kind),
                depth: r.depth + 1,
            });
        }
    }
    if state == BoxState::Ok && !known(h.kind, h.uuid.as_ref(), r.owner) {
        state = BoxState::Opaque;
    }
    Ok(Step::Box(Entry {
        header: h,
        state,
        depth_limited,
        inner,
    }))
}

struct Builder<'a> {
    src: &'a dyn ByteSource,
    limits: &'a Limits,
    cancel: &'a AtomicBool,
    tree: BoxTree,
    /// Chemin de la boîte dont on lit les filles.
    path: BoxPath,
    stopped: bool,
}

impl Builder<'_> {
    fn emit(
        &mut self,
        def: &'static MsgDef,
        offset: u64,
        path: BoxPath,
        params: Vec<(&'static str, Param)>,
    ) {
        // Limite de l'analyseur : un avertissement, pas une faute du fichier (Ruling 13).
        let severity = if def.id == MP4_BOX_LIMIT.id {
            Severity::Warning
        } else {
            Severity::Error
        };
        let f = params.into_iter().fold(
            Finding::new(def, severity, SubFamily::Structure, offset, path),
            |f, (name, v)| f.param(name, v),
        );
        self.tree.findings.push(f);
    }

    fn with_child(&self, kind: FourCc, rank: u32) -> BoxPath {
        let mut p = self.path.clone();
        p.0.push((kind, rank));
        p
    }

    fn walk(&mut self, r: Region, parent: Option<u32>) -> Result<(), ReadError> {
        let mut pos = r.start;
        let mut ranks: HashMap<FourCc, u32> = HashMap::new();
        while !self.stopped {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            match step(self.src, pos, &r, self.limits)? {
                Step::Done => break,
                Step::Invalid(h, cause) => {
                    if self.at_box_limit(h.offset, parent) {
                        break;
                    }
                    self.add_invalid(h, cause, &r, parent, &mut ranks);
                    break;
                }
                Step::Box(e) => {
                    if self.at_box_limit(e.header.offset, parent) {
                        break;
                    }
                    // Fin de la boîte : la suivante commence là (au moins 8 octets plus loin).
                    pos = e.header.end();
                    self.add(e, &r, parent, &mut ranks)?;
                }
            }
        }
        Ok(())
    }

    /// `max_boxes` atteint : constat, conteneur coupé, lecture arrêtée.
    fn at_box_limit(&mut self, offset: u64, parent: Option<u32>) -> bool {
        if self.tree.nodes.len() < self.limits.max_boxes as usize {
            return false;
        }
        let path = self.path.clone();
        let limit = u64::from(self.limits.max_boxes);
        self.emit(
            &MP4_BOX_LIMIT,
            offset,
            path,
            vec![
                ("kind", Param::Text("boxes".into())),
                ("limit", Param::UInt(limit)),
            ],
        );
        if let Some(p) = parent {
            let node = &mut self.tree.nodes[p as usize];
            if node.state == BoxState::Ok {
                node.state = BoxState::LimitReached;
            }
        }
        self.stopped = true;
        true
    }

    /// Ajoute un nœud ; renvoie son indice et son chemin.
    fn push_node(
        &mut self,
        header: BoxHeader,
        state: BoxState,
        parent: Option<u32>,
        ranks: &mut HashMap<FourCc, u32>,
    ) -> (u32, BoxPath) {
        let id = u32::try_from(self.tree.nodes.len()).unwrap_or(u32::MAX);
        let kind = header.kind;
        let rank = ranks.entry(kind).or_insert(0);
        let my_rank = *rank;
        *rank += 1;
        self.tree.nodes.push(BoxNode {
            header,
            parent,
            rank: my_rank,
            children: Vec::new(),
            state,
        });
        match parent {
            Some(p) => self.tree.nodes[p as usize].children.push(id),
            None => self.tree.roots.push(id),
        }
        (id, self.with_child(kind, my_rank))
    }

    fn add_invalid(
        &mut self,
        h: BoxHeader,
        cause: Invalid,
        r: &Region,
        parent: Option<u32>,
        ranks: &mut HashMap<FourCc, u32>,
    ) {
        let offset = h.offset;
        let declared = match cause {
            Invalid::Size { declared } => Some(declared),
            Invalid::Short { .. } | Invalid::Remnant { .. } => None,
        };
        let (_, path) = self.push_node(h, BoxState::Invalid { declared }, parent, ranks);
        if r.faulty {
            return;
        }
        match cause {
            Invalid::Short { needed, available } => self.emit(
                &MP4_BOX_HEADER_TRUNCATED,
                offset,
                path,
                vec![
                    ("needed", Param::UInt(u64::from(needed))),
                    ("available", Param::UInt(available)),
                ],
            ),
            Invalid::Remnant { room } => self.emit(
                &MP4_BOX_REMNANT,
                offset,
                path,
                vec![("size", Param::UInt(room))],
            ),
            Invalid::Size { declared } => self.emit(
                &MP4_BOX_SIZE_INVALID,
                offset,
                path,
                vec![("size", Param::UInt(declared))],
            ),
        }
    }

    fn add(
        &mut self,
        e: Entry,
        r: &Region,
        parent: Option<u32>,
        ranks: &mut HashMap<FourCc, u32>,
    ) -> Result<(), ReadError> {
        let (offset, size) = (e.header.offset, e.header.size);
        let (id, path) = self.push_node(e.header, e.state.clone(), parent, ranks);
        if !r.faulty {
            match e.state {
                BoxState::Truncated { available } => {
                    self.emit(
                        &MP4_BOX_TRUNCATED,
                        offset,
                        path.clone(),
                        vec![
                            ("size", Param::UInt(size)),
                            ("available", Param::UInt(available)),
                        ],
                    );
                }
                BoxState::Overflow { .. } => {
                    let parent_text = self.path.to_string();
                    self.emit(
                        &MP4_BOX_OVERFLOW,
                        offset,
                        path.clone(),
                        vec![("parent", Param::Text(parent_text))],
                    );
                }
                _ => {}
            }
        }
        if e.depth_limited {
            let limit = u64::from(self.limits.max_depth);
            self.emit(
                &MP4_BOX_LIMIT,
                offset,
                path.clone(),
                vec![
                    ("kind", Param::Text("depth".into())),
                    ("limit", Param::UInt(limit)),
                ],
            );
        }
        if let Some(inner) = e.inner {
            let saved = std::mem::replace(&mut self.path, path);
            let res = self.walk(inner, Some(id));
            self.path = saved;
            res?;
        }
        Ok(())
    }
}

/// Arbre de `range` : en-têtes de toutes les boîtes, conteneurs connus descendus, jamais la
/// charge d'un `mdat`. `range` est bornée à la source ; une boîte qui en dépasse la fin est
/// tronquée. Seule une erreur de la source (ou l'annulation, vue avant chaque boîte) fait
/// échouer la lecture ; les fautes de structure sont des constats.
pub fn read_tree(
    src: &dyn ByteSource,
    range: Range<u64>,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<BoxTree, ReadError> {
    let end = range.end.min(src.len());
    let start = range.start.min(end);
    let mut b = Builder {
        src,
        limits,
        cancel,
        tree: BoxTree::default(),
        path: BoxPath::default(),
        stopped: false,
    };
    b.walk(
        Region {
            start,
            end,
            faulty: false,
            top: true,
            owner: None,
            depth: 1,
        },
        None,
    )?;
    Ok(b.tree)
}

/// Boîtes de premier niveau de la plage `range` (lecture paresseuse de l'interface, UI.BOX.01),
/// avec leur état, sans constat ni fille : au plus `max` boîtes, coupe silencieuse (demander une
/// boîte de plus que nécessaire pour savoir s'il y en a d'autres). Seuls les en-têtes sont lus
/// (et, pour un conteneur, les quelques octets qui précèdent ses filles) : jamais la charge d'un
/// `mdat`. Égales aux racines de [`read_tree`] sur la même plage.
///
/// # Errors
/// Celles de la source.
pub fn top_level(
    src: &dyn ByteSource,
    range: Range<u64>,
    max: u32,
    limits: &Limits,
) -> Result<Vec<(BoxHeader, BoxState)>, ReadError> {
    let end = range.end.min(src.len());
    let start = range.start.min(end);
    let r = Region {
        start,
        end,
        faulty: false,
        top: true,
        owner: None,
        depth: 1,
    };
    let mut out = Vec::new();
    let mut pos = start;
    while out.len() < max as usize {
        match step(src, pos, &r, limits)? {
            Step::Box(e) => {
                pos = e.header.end();
                out.push((e.header, e.state));
            }
            Step::Invalid(h, cause) => {
                let declared = match cause {
                    Invalid::Size { declared } => Some(declared),
                    Invalid::Short { .. } | Invalid::Remnant { .. } => None,
                };
                out.push((h, BoxState::Invalid { declared }));
                break;
            }
            Step::Done => break,
        }
    }
    Ok(out)
}

/// Filles directes de `parent` (lecture paresseuse de l'interface, UI.BOX.01), avec leur état,
/// sans constat. `state` : état de `parent` dans l'arbre (ou dans la liste qui l'a donné) ; sa
/// partie lisible s'arrête à la fin du grand-parent pour [`BoxState::Overflow`], à la fin de la
/// source sinon. `parent_kind_path` : types depuis le premier niveau jusqu'à `parent` compris
/// (ils décident de la façon de descendre et de la profondeur). Égales aux filles du même nœud
/// de [`read_tree`] lu sur toute la source.
///
/// Au plus `limits.max_boxes` filles, coupe silencieuse : pour savoir s'il y en a d'autres,
/// demander une fille de plus que nécessaire. Pas d'annulation : une liste de filles est bornée
/// par `max_boxes` et ne lit que des en-têtes (page à partir d'un rang : [`children_from`]).
pub fn children(
    src: &dyn ByteSource,
    parent: &BoxHeader,
    state: &BoxState,
    parent_kind_path: &[FourCc],
    limits: &Limits,
) -> Result<Vec<(BoxHeader, BoxState)>, ReadError> {
    let page = (0, limits.max_boxes);
    children_from(
        src,
        parent,
        state,
        parent_kind_path,
        page,
        limits,
        &AtomicBool::new(false),
    )
}

/// En-têtes de filles parcourus entre deux vérifications de l'annulation.
const SKIP_CHECK: u32 = 1024;

/// Comme [`children`], filles de rang `skip..skip + max` : les `skip` premières sont parcourues
/// sans être gardées (mémoire bornée par `max`), `skip + max` plafonné à `limits.max_boxes`
/// (vide au-delà). Annulable (`cancel`, tous les 1024 en-têtes).
///
/// # Errors
/// Erreur de la source, ou [`ReadError::Cancelled`].
pub fn children_from(
    src: &dyn ByteSource,
    parent: &BoxHeader,
    state: &BoxState,
    parent_kind_path: &[FourCc],
    (skip, max): (u32, u32),
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<Vec<(BoxHeader, BoxState)>, ReadError> {
    let len = src.len();
    let depth = parent_kind_path.len().max(1);
    let total = skip.saturating_add(max).min(limits.max_boxes);
    if skip >= total {
        return Ok(Vec::new());
    }
    let grand = parent_kind_path
        .len()
        .checked_sub(2)
        .map(|i| parent_kind_path[i]);
    if depth >= usize::from(limits.max_depth) || matches!(state, BoxState::Invalid { .. }) {
        return Ok(Vec::new());
    }
    let mut end = parent.end().min(len);
    if let BoxState::Overflow { parent_end } = state {
        end = end.min(*parent_end);
    }
    let c = container(parent.kind, grand);
    let Some(start) = children_start(src, c, parent.payload().start.min(end), end)? else {
        return Ok(Vec::new());
    };
    let r = Region {
        start,
        end,
        faulty: state.is_fault() || parent.end() > len,
        top: false,
        owner: Some(parent.kind),
        depth: depth + 1,
    };
    let mut out = Vec::new();
    let mut pos = start;
    let mut rank = 0u32;
    while rank < total {
        if rank.is_multiple_of(SKIP_CHECK) && cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Cancelled);
        }
        let (item, last) = match step(src, pos, &r, limits)? {
            Step::Box(e) => {
                pos = e.header.end();
                ((e.header, e.state), false)
            }
            Step::Invalid(h, cause) => {
                let declared = match cause {
                    Invalid::Size { declared } => Some(declared),
                    Invalid::Short { .. } | Invalid::Remnant { .. } => None,
                };
                ((h, BoxState::Invalid { declared }), true)
            }
            Step::Done => break,
        };
        if rank >= skip {
            out.push(item);
        }
        rank += 1;
        if last {
            break;
        }
    }
    Ok(out)
}
