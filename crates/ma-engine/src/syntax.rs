//! Syntaxe d'une image, données Séquence et Image, statistiques (sur `SyntaxAccess` de
//! `ma-open`) et alignement des autres pistes (`MediaFile::alignment`).
//!
//! - **Accès** : un `SyntaxAccess` par piste vidéo, gardé dans la session (au plus un par piste,
//!   lâché à la fermeture) : son parcours de POC et sa fréquence d'images servent d'un appel à
//!   l'autre. `MediaFile::syntax` en construit un neuf à chaque appel.
//! - **Entrée non validée** (D10) : `SyntaxError::NotCommitted` devient
//!   `NotReady { NotCommitted }`, jamais un arbre fait de jeux incomplets.
//! - **Requêtes** (`syntax_frame`, `frame_data`, `seq_stats`, `alignment`) : `Scheduler::query`,
//!   le jeton d'annulation de la tâche donné à `SyntaxAccess` (consulté avant la lecture, après
//!   la lecture des jeux en base et entre deux entrées du parcours de POC). `seq_stats` est
//!   presque toujours immédiat, mais la recherche de la fréquence d'images lit sur la voie
//!   « requêtes » de la base, qui peut être occupée. L'alignement n'a pas de jeton : une tâche
//!   annulée pendant son calcul finit `Cancelled` sans rendre sa valeur. La lecture de l'AU et
//!   son analyse syntaxique (`au_syntax`) ne consultent pas le jeton : elles sont bornées par la
//!   taille de l'AU, `MAX_DETAILED_UNITS` et les bornes de nœuds de l'arbre (`MAX_UNIT_NODES`,
//!   `MAX_DETAILED_NODES`).
//! - **Octets** ([`AuCache`]) : la tâche de `syntax_frame` garde l'AU de l'image et celles qui
//!   portent ses jeux en vigueur (au plus [`AU_CACHE_ENTRIES`] AU et [`AU_CACHE_BYTES`] octets,
//!   les plus récentes), que `syntax_bytes` rend en temps constant ; jamais dans `JobResult`.
//!   Chaque unité d'un jeu en vigueur est située dans l'AU qui le porte : la ligne `param_sets`
//!   du jeu (`serial`, voie « requêtes ») est cherchée parmi les unités de cette AU, à un début
//!   d'unité. Convention des lecteurs : la piste du moteur est la piste de la base (PID d'un TS,
//!   `ES_TRACK` d'un ES brut).
//! - **Arbres** : un nœud de `ma-bits` devient un [`SyntaxNodeView`] ; sa règle violée devient
//!   un message `{ clause, value }`. La valeur est celle de la faute relevée au début du nœud
//!   pour cette règle ; pour une feuille opaque (suite d'un arbre borné, qui reçoit les fautes
//!   posées après la borne), celle d'une faute de cette règle ailleurs dans l'unité ; sinon la
//!   valeur du champ. Un groupe sans faute propre (groupe traversé par un arrêt de lecture, dont
//!   la faute est celle de la règle qui a arrêté) porte 0, sans signification (voir le contrat).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use ma_bits::{End, Fault, Rule, SyntaxNode, UnitTree, Value};
use ma_core::{Codec, StampSource};
use ma_es::{ActiveParam, AuUnit};
use ma_open::{MediaFile, SyntaxAccess, SyntaxError};
use ma_store::ReadLane;

use crate::api::{
    ActiveParamView, Alignment, ApiError, AuUnitView, FrameData, IoKind, MsgRef, NodeValue,
    ParamUnitView, ParamValue, SeqStats, Severity, SyntaxFrame, SyntaxNodeView, TreeEnd,
    UnitTreeView, UnsupportedReason,
};
use crate::convert;
use crate::hooks::{OffsetRead, OffsetReadHook};
use crate::lifecycle::{self, Journal};
use crate::sched::CancelToken;
use crate::session::Session;

/// Octets rendus au plus par `Engine::syntax_bytes` : la taille d'une AU de l'index
/// (`ma_ts::MAX_AU_BYTES`, 32 Mio). Les lecteurs TS et ES l'imposent à l'indexation : aucune
/// entrée plus grande n'est publiée.
pub const MAX_SYNTAX_BYTES: usize = ma_ts::MAX_AU_BYTES;

/// AU gardées au plus pour `Engine::syntax_bytes` (une image et les AU de ses jeux en vigueur :
/// 4 au plus en HEVC, deux images).
pub const AU_CACHE_ENTRIES: usize = 8;

/// Octets des AU gardées au plus pour `Engine::syntax_bytes` ; une AU seule (au plus
/// [`MAX_SYNTAX_BYTES`]) tient toujours.
pub const AU_CACHE_BYTES: usize = 64 << 20;

// `AuCache::put` garde toujours l'AU la plus récente, même seule au-delà de `AU_CACHE_BYTES` :
// inatteignable tant qu'aucune AU publiée ne dépasse la borne (vérifié à la compilation).
const _: () = assert!(MAX_SYNTAX_BYTES <= AU_CACHE_BYTES);

/// AU gardées d'une session, par `(piste, decode_idx)`, les plus récentes (LRU) ; vidées et
/// refusées après la fermeture.
#[derive(Default)]
pub(crate) struct AuCache {
    state: Mutex<CacheState>,
}

/// `(piste, decode_idx)`.
type AuKey = (u32, u32);

#[derive(Default)]
struct CacheState {
    closed: bool,
    /// Du moins récent au plus récent.
    entries: VecDeque<(AuKey, Arc<[u8]>)>,
    bytes: usize,
}

impl AuCache {
    fn lock(&self) -> std::sync::MutexGuard<'_, CacheState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Octets gardés de l'AU `decode_idx` de `video`, rendue la plus récente.
    pub fn get(&self, video: u32, decode_idx: u32) -> Option<Arc<[u8]>> {
        let mut st = self.lock();
        let i = st
            .entries
            .iter()
            .position(|(k, _)| *k == (video, decode_idx))?;
        let e = st.entries.remove(i)?;
        let bytes = Arc::clone(&e.1);
        st.entries.push_back(e);
        Some(bytes)
    }

    /// Garde `bytes` comme AU la plus récente ; retire les moins récentes au-delà des bornes.
    pub fn put(&self, video: u32, decode_idx: u32, bytes: Arc<[u8]>) {
        let mut st = self.lock();
        if st.closed {
            return;
        }
        let key = (video, decode_idx);
        if let Some(i) = st.entries.iter().position(|(k, _)| *k == key)
            && let Some((_, old)) = st.entries.remove(i)
        {
            st.bytes -= old.len();
        }
        st.bytes += bytes.len();
        st.entries.push_back((key, bytes));
        while st.entries.len() > 1
            && (st.entries.len() > AU_CACHE_ENTRIES || st.bytes > AU_CACHE_BYTES)
        {
            if let Some((_, old)) = st.entries.pop_front() {
                st.bytes -= old.len();
            }
        }
    }

    /// Fermeture : tout est lâché, rien n'est plus gardé.
    pub fn close(&self) {
        let mut st = self.lock();
        st.closed = true;
        st.entries.clear();
        st.bytes = 0;
    }
}

/// Accès à la syntaxe de la piste `video`, gardé dans la session ; `media.syntax` est appelé
/// hors du verrou de la session.
///
/// # Errors
/// `UnknownVideo` (pas une piste vidéo), `Unsupported { NoSyntax }` (format sans arbres
/// syntaxiques),
/// `SessionClosed`.
pub(crate) fn access(
    s: &Session,
    media: &dyn MediaFile,
    video: u32,
) -> Result<Arc<SyntaxAccess>, ApiError> {
    if let Some(a) = kept(s, video) {
        return Ok(a);
    }
    let Some(made) = media.syntax(video) else {
        return Err(no_syntax(media, video));
    };
    let mut d = s.lock();
    if d.state == crate::api::SessionState::Closed {
        return Err(ApiError::SessionClosed { session: s.id });
    }
    // Un appel concurrent a pu en garder un : le premier gardé sert à tous.
    if let Some((_, a)) = d.syntax.iter().find(|(v, _)| *v == video) {
        return Ok(Arc::clone(a));
    }
    d.syntax.push((video, Arc::clone(&made)));
    Ok(made)
}

/// Accès de fond à la syntaxe de la piste `video` (export d'une vue) : neuf, jamais gardé
/// (`MediaFile::syntax_background`).
///
/// # Errors
/// `UnknownVideo`, `Unsupported { NoSyntax }`, comme [`access`].
pub(crate) fn background_access(
    media: &dyn MediaFile,
    video: u32,
) -> Result<Arc<SyntaxAccess>, ApiError> {
    media
        .syntax_background(video)
        .ok_or_else(|| no_syntax(media, video))
}

/// Refus d'un accès à la syntaxe absent : `UnknownVideo` si `video` n'est pas une piste vidéo,
/// sinon `Unsupported { NoSyntax }` (format sans arbres).
fn no_syntax(media: &dyn MediaFile, video: u32) -> ApiError {
    if media.source(video).is_none() {
        ApiError::UnknownVideo { video }
    } else {
        convert::unsupported(UnsupportedReason::NoSyntax)
    }
}

fn kept(s: &Session, video: u32) -> Option<Arc<SyntaxAccess>> {
    s.lock()
        .syntax
        .iter()
        .find(|(v, _)| *v == video)
        .map(|(_, a)| Arc::clone(a))
}

pub(crate) fn value(v: Value) -> NodeValue {
    match v {
        Value::U(value) => NodeValue::U { value },
        Value::S(value) => NodeValue::S { value },
        Value::Flag(value) => NodeValue::Flag { value },
        Value::Opaque => NodeValue::Opaque,
    }
}

/// Message de la règle `rule` violée par `node` (voir la documentation du module).
fn fault(rule: &'static Rule, node: &SyntaxNode, faults: &[Fault]) -> MsgRef {
    let same = |f: &&Fault| f.rule.def.id == rule.def.id;
    let opaque = node.value == Some(Value::Opaque);
    let v = faults
        .iter()
        .filter(same)
        .find(|f| f.bit == node.bit_offset)
        .or_else(|| faults.iter().find(same).filter(|_| opaque))
        .map(|f| ParamValue::Int(f.value))
        .or_else(|| match node.value {
            // Au-delà de `i64::MAX`, la valeur du champ est rendue telle quelle, en `UInt`.
            Some(Value::U(v)) => {
                Some(i64::try_from(v).map_or(ParamValue::UInt(v), ParamValue::Int))
            }
            Some(Value::S(v)) => Some(ParamValue::Int(v)),
            Some(Value::Flag(b)) => Some(ParamValue::Int(i64::from(b))),
            Some(Value::Opaque) | None => None,
        })
        .unwrap_or(ParamValue::Int(0));
    MsgRef {
        id: rule.def.id.to_owned(),
        params: vec![
            (
                "clause".to_owned(),
                ParamValue::Text(rule.clause.to_owned()),
            ),
            ("value".to_owned(), v),
        ],
    }
}

#[cfg(test)]
fn node(n: &SyntaxNode, faults: &[Fault]) -> SyntaxNodeView {
    node_in(0, n, faults, &[])
}

/// Règles posées sur un groupe avant son premier champ (`UnitTree::group_rules`), avec le bit
/// du groupe : (indice du groupe, bit, règle).
type GroupRules = [(u32, u64, &'static Rule)];

fn group_rules(t: &UnitTree) -> Vec<(u32, u64, &'static Rule)> {
    t.group_rules
        .iter()
        .filter_map(|&(i, r)| {
            let n = t.nodes.get(usize::try_from(i).ok()?)?;
            Some((i, n.bit_offset, r))
        })
        .collect()
}

/// Vue du nœud `n`, d'indice `i` dans l'arbre.
fn node_in(i: u32, n: &SyntaxNode, faults: &[Fault], groups: &GroupRules) -> SyntaxNodeView {
    let others = other_rules(i, n, faults, groups);
    SyntaxNodeView {
        name: n.name.to_owned(),
        idx: n.idx.as_slice().to_vec(),
        bit_offset: n.bit_offset,
        bit_len: n.bit_len,
        value: n.value.map(value),
        interp: n.interp.map(convert::interp),
        fault: n.error.map(|r| fault(r, n, faults)),
        more_faults: others.iter().map(|&r| fault(r, n, faults)).collect(),
        severity: severity(n, &others),
        children: (n.children.start, n.children.end),
        inserted: None,
    }
}

/// Marque tous les nœuds de `tree` insérés (jeu de l'entrée d'un échantillon MP4).
fn mark_inserted(mut tree: UnitTreeView) -> UnitTreeView {
    for n in &mut tree.nodes {
        n.inserted = Some(true);
    }
    tree
}

/// Autres règles du nœud que la sienne (`error`), une par règle, dans l'ordre où elles ont été
/// relevées. Groupe : toutes celles posées sur lui avant son premier champ. Champ : celles
/// relevées à son bit de début, moins celles des groupes qui commencent au même bit (une faute
/// par règle posée sur un groupe).
fn other_rules(
    i: u32,
    n: &SyntaxNode,
    faults: &[Fault],
    groups: &GroupRules,
) -> Vec<&'static Rule> {
    let Some(own) = n.error else {
        return Vec::new();
    };
    let candidates: Vec<&'static Rule> = if n.value.is_none() {
        groups.iter().filter(|g| g.0 == i).map(|g| g.2).collect()
    } else {
        let mut at: Vec<&'static Rule> = faults
            .iter()
            .filter(|f| f.bit == n.bit_offset)
            .map(|f| f.rule)
            .collect();
        for g in groups.iter().filter(|g| g.1 == n.bit_offset) {
            if let Some(k) = at.iter().position(|r| r.def.id == g.2.def.id) {
                at.remove(k);
            }
        }
        at
    };
    let mut out: Vec<&'static Rule> = Vec::new();
    for r in candidates {
        if r.def.id != own.def.id && out.iter().all(|o| o.def.id != r.def.id) {
            out.push(r);
        }
    }
    out
}

/// Gravité la plus haute des règles du nœud (`error` et `others`) ; `None` sans faute.
fn severity(n: &SyntaxNode, others: &[&'static Rule]) -> Option<Severity> {
    let own = n.error?;
    let rank = |s: ma_core::Severity| match s {
        ma_core::Severity::Error => 0,
        ma_core::Severity::Warning => 1,
        ma_core::Severity::Info => 2,
    };
    let worst = others
        .iter()
        .map(|r| r.severity)
        .fold(own.severity, |a, b| if rank(b) < rank(a) { b } else { a });
    Some(convert::severity(worst))
}

fn tree_end(e: End) -> TreeEnd {
    match e {
        End::Complete => TreeEnd::Complete,
        End::Cut => TreeEnd::Cut,
        End::Truncated => TreeEnd::Truncated,
        End::Unreadable => TreeEnd::Unreadable,
    }
}

pub(crate) fn unit_tree(t: &UnitTree) -> UnitTreeView {
    UnitTreeView {
        nodes: {
            let groups = group_rules(t);
            t.nodes
                .iter()
                .zip(0u32..)
                .map(|(n, i)| node_in(i, n, &t.faults, &groups))
                .collect()
        },
        end: tree_end(t.end),
        stream_len: t.stream_len,
        capped: t.capped,
        emulation: t.emulation().to_vec(),
    }
}

/// Jeu en vigueur `a` ; `offsets` : 1er octet de chacune de ses unités dans l'AU qui le porte,
/// `None` si leur place n'a pas pu être lue (`offset_known` faux, unités non situées) ;
/// `inserted` : jeu inséré par la conversion d'un échantillon MP4 (nœuds marqués).
fn active(a: &ActiveParam, offsets: Option<&[Option<u32>]>, inserted: bool) -> ActiveParamView {
    ActiveParamView {
        kind: convert::param_kind(a.kind),
        id: a.id,
        decode_idx: a.decode_idx,
        offset: a.offset,
        offset_known: offsets.is_some(),
        trees: a
            .trees
            .iter()
            .enumerate()
            .map(|(k, t)| ParamUnitView {
                offset: offsets.and_then(|o| o.get(k).copied().flatten()),
                tree: if inserted {
                    mark_inserted(unit_tree(t))
                } else {
                    unit_tree(t)
                },
            })
            .collect(),
    }
}

/// 1er octet (après le code de début) de chacune des `count` unités du jeu stocké `set` dans
/// l'AU `carrier` : le jeu commence à un début d'unité de l'AU dont les octets commencent par
/// les siens (un jeu coupé à la borne du découpeur n'en a que le début) ; ses unités sont alors
/// celles qui commencent dans son étendue. `None` partout si le jeu n'est pas dans l'AU.
fn set_offsets(codec: Codec, carrier: &[u8], set: &[u8], count: usize) -> Vec<Option<u32>> {
    let starts: Vec<usize> = ma_es::units(codec, carrier).map(|(at, _)| at).collect();
    let found = (!set.is_empty())
        .then(|| {
            starts
                .iter()
                .position(|&at| carrier.get(at..).is_some_and(|rest| rest.starts_with(set)))
        })
        .flatten();
    let Some(first) = found else {
        return vec![None; count];
    };
    let end = starts[first] + set.len();
    (0..count)
        .map(|k| {
            starts
                .get(first + k)
                .filter(|&&at| at < end)
                .and_then(|&at| u32::try_from(at).ok())
        })
        .collect()
}

/// Unité `u` de l'image ; `inserted` : octets de l'AU insérés par la conversion d'un échantillon
/// MP4 (ses unités qui y commencent sont marquées).
fn au_unit(u: &AuUnit, inserted: Option<&std::ops::Range<u32>>) -> AuUnitView {
    let tree = unit_tree(&u.tree);
    AuUnitView {
        offset: u.offset,
        unit_type: u.unit_type,
        tree: if inserted.is_some_and(|r| r.contains(&u.offset)) {
            mark_inserted(tree)
        } else {
            tree
        },
    }
}

/// Tâche de `Engine::syntax_frame` (et de l'export de l'arbre syntaxique d'une image).
pub(crate) struct FrameJob {
    pub acc: Arc<SyntaxAccess>,
    pub media: Arc<dyn MediaFile>,
    /// AU gardées de la session (écran) ; `None` pour l'export d'une vue : rien n'est gardé, les
    /// AU qui portent les jeux sont relues par l'accès de fond `acc` (jamais par la source de
    /// la navigation).
    pub aus: Option<Arc<AuCache>>,
    pub video: u32,
    pub decode_idx: u32,
    /// Voie de la base des jeux de paramètres : `Query` pour l'écran, `Analysis` pour l'export.
    pub lane: ReadLane,
    /// Journal du cycle de vie : une place de jeu illisible y est notée (avertissement).
    pub journal: Arc<Journal>,
    /// Crochet de test : lecture de la place d'un jeu en échec (`TestHooks::offset_read`).
    pub offset_read: Option<OffsetReadHook>,
}

impl FrameJob {
    /// Syntaxe de l'image ; ses octets et ceux des AU qui portent ses jeux en vigueur sont
    /// gardés dans `aus` (voir la documentation du module).
    /// `cancelled` est consulté avant la lecture, après celle des jeux et avant chaque jeu actif
    /// (tâche de l'écran : son jeton ; export : le jeton et le crochet de test).
    pub fn run(&self, cancelled: &dyn Fn() -> bool) -> Result<SyntaxFrame, ApiError> {
        let (video, decode_idx) = (self.video, self.decode_idx);
        let f = self
            .acc
            .frame_on(self.lane, decode_idx, cancelled)
            .map_err(|e| convert::syntax_error(&e, video, decode_idx))?;
        let au: Arc<[u8]> = Arc::from(f.au);
        let mut carriers: Vec<(u32, Arc<[u8]>)> = vec![(decode_idx, Arc::clone(&au))];
        let mut views = Vec::with_capacity(f.syntax.active.len());
        for a in &f.syntax.active {
            if cancelled() {
                return Err(ApiError::Cancelled);
            }
            // Place des unités illisible (AU qui porte le jeu ou base des jeux) : unités non
            // situées, noté au journal, l'image est rendue quand même. Annulation et base
            // supprimée (fichier fermé) arrêtent la requête.
            let offsets = match self
                .carrier_of(a.decode_idx, &mut carriers)
                .and_then(|carrier| self.offsets(a, &carrier))
            {
                Ok(o) => Some(o),
                Err(
                    e @ (ApiError::Cancelled
                    | ApiError::Io {
                        kind: IoKind::Discarded,
                        ..
                    }),
                ) => return Err(e),
                Err(e) => {
                    self.journal
                        .push(lifecycle::param_units_unknown(video, a.decode_idx, &e));
                    None
                }
            };
            views.push(active(
                a,
                offsets.as_deref(),
                self.acc.is_inserted_set(a.offset),
            ));
        }
        // L'image en dernier : la plus récente du cache.
        if let Some(aus) = &self.aus {
            for (d, b) in carriers.into_iter().rev() {
                aus.put(video, d, b);
            }
        }
        Ok(SyntaxFrame {
            video,
            decode_idx,
            pres_idx: f.entry.pres_idx,
            damaged: f.damaged,
            interpretable: f.syntax.interpretable,
            active: views,
            units: f
                .syntax
                .units
                .iter()
                .map(|u| au_unit(u, f.inserted.as_ref()))
                .collect(),
            omitted: f.syntax.omitted,
            size: u32::try_from(au.len()).unwrap_or(u32::MAX),
        })
    }

    /// Octets de l'AU `decode_idx` déjà lus par cette tâche (`carriers`), sinon par [`Self::carrier`]
    /// et ajoutés à `carriers`.
    fn carrier_of(
        &self,
        decode_idx: u32,
        carriers: &mut Vec<(u32, Arc<[u8]>)>,
    ) -> Result<Arc<[u8]>, ApiError> {
        if let Some((_, b)) = carriers.iter().find(|(d, _)| *d == decode_idx) {
            return Ok(Arc::clone(b));
        }
        let b = self.carrier(decode_idx)?;
        carriers.push((decode_idx, Arc::clone(&b)));
        Ok(b)
    }

    /// Octets de l'AU `decode_idx` : gardée, sinon lue par la source de la piste (écran) ; par
    /// l'accès de fond pour l'export (`aus` absent).
    fn carrier(&self, decode_idx: u32) -> Result<Arc<[u8]>, ApiError> {
        if let Some(e) = self
            .offset_read
            .as_ref()
            .and_then(|h| h(OffsetRead::Carrier))
        {
            return Err(e);
        }
        let Some(aus) = &self.aus else {
            let mut buf = Vec::new();
            self.acc
                .au(decode_idx, &mut buf)
                .map_err(|e| convert::au_read_error(&e))?;
            return Ok(Arc::from(buf));
        };
        if let Some(b) = aus.get(self.video, decode_idx) {
            return Ok(b);
        }
        let src = self
            .media
            .source(self.video)
            .ok_or(ApiError::UnknownVideo { video: self.video })?;
        let mut buf = Vec::new();
        src.read_au(decode_idx, &mut buf)
            .map_err(|e| convert::au_read_error(&e))?;
        Ok(Arc::from(buf))
    }

    /// Place des unités du jeu `a` dans l'AU `carrier` qui le porte, d'après sa ligne
    /// `param_sets` ; `None` si la ligne n'est pas trouvée ou pas dans l'AU ; erreur si la base
    /// des jeux n'a pas pu être lue (ou crochet `offset_read`).
    fn offsets(&self, a: &ActiveParam, carrier: &[u8]) -> Result<Vec<Option<u32>>, ApiError> {
        let track = self.video;
        if let Some(e) = self
            .offset_read
            .as_ref()
            .and_then(|h| h(OffsetRead::ParamSets))
        {
            return Err(e);
        }
        let sets = self
            .media
            .store()
            .param_sets_for(self.lane, track, a.decode_idx)
            .map_err(|e| convert::store_error(&e))?;
        Ok(sets.own.iter().find(|r| r.serial == a.serial).map_or_else(
            || vec![None; a.trees.len()],
            |r| {
                set_offsets(
                    self.acc.codec_at(a.decode_idx),
                    carrier,
                    &r.bytes,
                    a.trees.len(),
                )
            },
        ))
    }
}

/// Données de l'image `decode_idx` de la piste `video` et de sa séquence ; jeux de paramètres
/// lus sur la voie `lane` (`Query` pour l'écran, `Analysis` pour l'export d'une vue).
pub(crate) fn data(
    acc: &SyntaxAccess,
    video: u32,
    decode_idx: u32,
    lane: ReadLane,
    cancelled: &dyn Fn() -> bool,
) -> Result<FrameData, ApiError> {
    let d = acc
        .data_on(lane, decode_idx, cancelled)
        .map_err(|e| convert::syntax_error(&e, video, decode_idx))?;
    Ok(FrameData {
        video,
        entry: convert::frame_entry(d.entry, d.undated),
        size: d.size,
        poc: d.poc,
        pic: convert::pic_info(&d.pic),
        sequence: d.seq.as_ref().map(convert::seq_info),
        grids: d.grids.iter().map(convert::slice_grid).collect(),
        tiles: d.tiles.as_ref().map(convert::tile_grid),
        segment: None,
        events: None,
        mp4: None,
    })
}

/// Statistiques de la piste `video`, en temps constant (sauf la recherche de la fréquence
/// d'images, au plus 16 entrées validées, jusqu'à ce qu'elle soit fixée). `SyntaxAccess::stats`
/// ne rend que `Read` et `Store` ; toute autre variante serait une erreur interne.
pub(crate) fn stats(acc: &SyntaxAccess, video: u32) -> Result<SeqStats, ApiError> {
    acc.stats()
        .map(|s| convert::seq_stats(video, s))
        .map_err(|e| match e {
            SyntaxError::Read(e) => convert::au_read_error(&e),
            SyntaxError::Store(e) => convert::store_error(&e),
            SyntaxError::UnknownFrame
            | SyntaxError::NotCommitted
            | SyntaxError::StartLost
            | SyntaxError::Cancelled => ApiError::Internal {
                message: MsgRef::plain(crate::messages::API_INTERNAL),
            },
        })
}

/// Unités des autres pistes rattachées à l'image `pres_idx` de la piste `video`.
pub(crate) fn alignment(
    media: &dyn MediaFile,
    video: u32,
    pres_idx: u32,
    cancel: &CancelToken,
) -> Result<Alignment, ApiError> {
    let a = media
        .alignment(video, pres_idx)
        .map_err(|e| convert::align_error(&e, video))?;
    if cancel.is_cancelled() {
        return Err(ApiError::Cancelled);
    }
    let undated = a.start_lost.is_some()
        && media
            .index_source(video)
            .and_then(|s| s.decode_idx_of(pres_idx))
            .map(|d| media.frame_info(video, d))
            .transpose()
            .map_err(|e| convert::store_error(&e))?
            .flatten()
            .is_some_and(|i| i.pts_source == StampSource::Unknown);
    Ok(convert::alignment(&a, video, undated))
}

#[cfg(test)]
mod tests {
    use super::*;

    static RULE: Rule = Rule {
        def: ma_core::MsgDef {
            id: "syn-test-rule",
            params: &["clause", "value"],
        },
        clause: "H.264 §0",
        severity: ma_core::Severity::Error,
    };

    fn leaf(bit: u64, v: Option<Value>) -> SyntaxNode {
        SyntaxNode {
            name: "f",
            idx: ma_bits::Idx::new(&[2]),
            bit_offset: bit,
            bit_len: 2,
            value: v,
            interp: None,
            error: Some(&RULE),
            children: 1..1,
        }
    }

    fn param(m: &MsgRef, k: &str) -> ParamValue {
        m.params.iter().find(|(n, _)| n == k).unwrap().1.clone()
    }

    #[test]
    fn fault_value_comes_from_the_fault_at_the_node_then_the_rule_then_the_field() {
        let at = |bit, value| Fault {
            rule: &RULE,
            bit,
            value,
        };
        let n = leaf(8, Some(Value::U(3)));
        let m = fault(&RULE, &n, &[at(0, 1), at(8, 5)]);
        assert_eq!(m.id, "syn-test-rule");
        assert_eq!(param(&m, "clause"), ParamValue::Text("H.264 §0".into()));
        assert_eq!(param(&m, "value"), ParamValue::Int(5));
        // Faute de la règle ailleurs : reprise seulement par une feuille opaque.
        assert_eq!(
            param(&fault(&RULE, &n, &[at(0, 1)]), "value"),
            ParamValue::Int(3)
        );
        let opaque = leaf(8, Some(Value::Opaque));
        assert_eq!(
            param(&fault(&RULE, &opaque, &[at(0, 1)]), "value"),
            ParamValue::Int(1)
        );
        assert_eq!(param(&fault(&RULE, &n, &[]), "value"), ParamValue::Int(3));
        let flag = leaf(8, Some(Value::Flag(true)));
        assert_eq!(
            param(&fault(&RULE, &flag, &[]), "value"),
            ParamValue::Int(1)
        );
        let group = leaf(8, None);
        assert_eq!(
            param(&fault(&RULE, &group, &[]), "value"),
            ParamValue::Int(0)
        );
        // Champ non signé au-delà de `i64::MAX` : rendu tel quel, jamais ramené à 0.
        let big = leaf(8, Some(Value::U(u64::MAX)));
        assert_eq!(
            param(&fault(&RULE, &big, &[]), "value"),
            ParamValue::UInt(u64::MAX)
        );
    }

    #[test]
    fn two_faults_on_the_same_bit_are_both_rendered() {
        static OTHER: Rule = Rule {
            def: ma_core::MsgDef {
                id: "syn-other-rule",
                params: &["clause", "value"],
            },
            clause: "H.262 §6.3.3",
            severity: ma_core::Severity::Error,
        };
        static WARN: Rule = Rule {
            def: ma_core::MsgDef {
                id: "syn-warn-rule",
                params: &["clause", "value"],
            },
            clause: "H.264 §E",
            severity: ma_core::Severity::Warning,
        };
        let at = |rule, bit, value| Fault { rule, bit, value };
        // Le nœud porte la dernière règle posée (RULE) ; OTHER, posée avant au même bit, est
        // rendue à côté, avec sa valeur ; une faute à un autre bit ou de la même règle, non.
        let v = node(
            &leaf(8, Some(Value::U(3))),
            &[
                at(&OTHER, 8, 7),
                at(&OTHER, 8, 7),
                at(&RULE, 8, 3),
                at(&OTHER, 0, 1),
            ],
        );
        assert_eq!(v.fault.as_ref().unwrap().id, "syn-test-rule");
        assert_eq!(v.more_faults.len(), 1);
        let m = &v.more_faults[0];
        assert_eq!(m.id, "syn-other-rule");
        assert_eq!(param(m, "clause"), ParamValue::Text("H.262 §6.3.3".into()));
        assert_eq!(param(m, "value"), ParamValue::Int(7));
        assert_eq!(v.severity, Some(Severity::Error));
        // Gravité : la plus haute des règles du nœud.
        let mut w = leaf(8, Some(Value::U(3)));
        w.error = Some(&WARN);
        assert_eq!(node(&w, &[]).severity, Some(Severity::Warning));
        assert_eq!(node(&w, &[at(&RULE, 8, 3)]).severity, Some(Severity::Error));
        // Sans faute du nœud (groupe ou champ sain), rien.
        let mut clean = leaf(8, Some(Value::U(3)));
        clean.error = None;
        assert_eq!(
            node(&clean, &[at(&OTHER, 8, 7)]).more_faults,
            Vec::<MsgRef>::new()
        );
        assert_eq!(node(&clean, &[at(&OTHER, 8, 7)]).severity, None);
        let group = leaf(8, None);
        assert_eq!(
            node(&group, &[at(&OTHER, 8, 7)]).more_faults,
            Vec::<MsgRef>::new()
        );
    }

    #[test]
    fn group_faults_before_its_first_field_stay_on_the_group() {
        const fn rule(id: &'static str, severity: ma_core::Severity) -> Rule {
            Rule {
                def: ma_core::MsgDef {
                    id,
                    params: &["clause", "value"],
                },
                clause: "H.264 §7.3",
                severity,
            }
        }
        static G1: Rule = rule("syn-group-1", ma_core::Severity::Error);
        static G2: Rule = rule("syn-group-2", ma_core::Severity::Error);
        static FW: Rule = rule("syn-field-warn", ma_core::Severity::Warning);
        // Deux fautes posées sur le groupe avant tout champ, puis un avertissement sur son
        // 1er champ (même bit 0) : lecture réelle, arbre détaillé.
        let mut rec = ma_bits::TreeRecorder::default();
        let mut s = ma_bits::Syntax::new(&[0x12, 0x34], &mut rec);
        s.group("g", |s| {
            s.fault(&G1, 1);
            s.fault(&G2, 2);
            s.u("f", 8)?;
            s.fault(&FW, 3);
            Ok(())
        })
        .unwrap();
        let faults = s.faults.clone();
        let v = unit_tree(&UnitTree::from_parts(rec, &faults, End::Complete, None, 2));
        let (g, f) = (&v.nodes[0], &v.nodes[1]);
        // Le groupe garde ses deux règles : la dernière en `fault`, l'autre en `more_faults`.
        assert_eq!(g.fault.as_ref().unwrap().id, "syn-group-2");
        assert_eq!(
            g.more_faults
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["syn-group-1"]
        );
        assert_eq!(g.severity, Some(Severity::Error));
        // Le champ n'a que son avertissement : aucune règle du groupe, gravité avertissement
        // (erreur si les fautes du groupe lui étaient attribuées).
        assert_eq!(f.fault.as_ref().unwrap().id, "syn-field-warn");
        assert_eq!(f.more_faults, Vec::<MsgRef>::new());
        assert_eq!(f.severity, Some(Severity::Warning));
    }

    #[test]
    fn node_keeps_indices_children_and_values() {
        let v = node(&leaf(4, Some(Value::S(-2))), &[]);
        assert_eq!(v.idx, [2]);
        assert_eq!(v.children, (1, 1));
        assert_eq!(v.value, Some(NodeValue::S { value: -2 }));
        assert!(v.fault.is_some());
        assert_eq!(value(Value::Opaque), NodeValue::Opaque);
        assert_eq!(tree_end(End::Cut), TreeEnd::Cut);
        assert_eq!(tree_end(End::Unreadable), TreeEnd::Unreadable);
    }

    #[test]
    fn au_cache_keeps_the_most_recent_within_its_bounds() {
        let c = AuCache::default();
        let au = |n: usize| -> Arc<[u8]> { Arc::from(vec![0_u8; n]) };
        for d in 0..9 {
            c.put(0, d, au(4));
        }
        assert!(c.get(0, 0).is_none(), "la plus ancienne est lâchée");
        assert!(c.get(0, 1).is_some());
        // 1 est redevenue la plus récente : 2 part la première.
        c.put(0, 20, au(4));
        assert!(c.get(0, 2).is_none());
        assert!(c.get(0, 1).is_some());
        // Bornes d'octets : une AU de 40 Mio puis une de 30 Mio n'en gardent qu'une.
        c.put(1, 0, au(40 << 20));
        c.put(1, 1, au(30 << 20));
        assert!(c.get(1, 0).is_none());
        assert_eq!(c.get(1, 1).map(|b| b.len()), Some(30 << 20));
        // La même clé remplace ses octets.
        c.put(1, 1, au(2));
        assert_eq!(c.get(1, 1).map(|b| b.len()), Some(2));
        c.close();
        assert!(c.get(1, 1).is_none());
        c.put(1, 2, au(2));
        assert!(c.get(1, 2).is_none(), "rien n'est gardé après la fermeture");
    }

    #[test]
    fn set_units_are_found_at_unit_starts_of_their_carrier() {
        // AU H.264 : SPS, PPS, tranche ; le PPS stocké est cherché parmi les débuts d'unité.
        let au = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 9, 0, 0, 1, 0x65, 5];
        assert_eq!(set_offsets(Codec::H264, &au, &[0x68, 9], 1), [Some(10)]);
        // Jeu coupé à la borne du découpeur : son début suffit.
        assert_eq!(set_offsets(Codec::H264, &au, &[0x67, 1], 1), [Some(4)]);
        // Jeu hors de l'AU, ou vide.
        assert_eq!(set_offsets(Codec::H264, &au, &[0x68, 7], 1), [None]);
        assert_eq!(set_offsets(Codec::H264, &au, &[], 1), [None]);
        // Bloc de séquence MPEG-2 : en-tête et extension, deux unités ; le GOP qui suit n'en
        // fait pas partie.
        let m2 = [0, 0, 1, 0xB3, 1, 2, 0, 0, 1, 0xB5, 3, 0, 0, 1, 0xB8, 4];
        let block = [0xB3, 1, 2, 0, 0, 1, 0xB5, 3];
        assert_eq!(
            set_offsets(Codec::Mpeg2, &m2, &block, 3),
            [Some(3), Some(9), None]
        );
    }
}
