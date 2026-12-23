//! Contrôles de conformité d'un film (MP4.CHECK.02 à 04) : structure des boîtes du `moov`,
//! cohérence des tables d'échantillons, liste d'édition. Les constats sont typés ([`Finding`],
//! famille `MP4`, sous-familles `Structure` et `Samples`) ; aucune phrase.
//!
//! # Bornes
//!
//! - Les pistes contrôlées sont celles du film ([`Movie::tracks`], au plus `Limits::max_tracks`) ;
//!   les chemins des constats sont construits à partir de [`crate::Track::path`], jamais par une
//!   recherche dans l'arbre.
//! - Les échantillons sont parcourus une fois par piste à partir des tables
//!   ([`SampleTables::iter`]), sans liste : mémoire de l'ordre des morceaux (contrôle de
//!   recouvrement, au plus [`MAX_CHUNKS`], coupe signalée par `mp4-count-limit`), temps de
//!   l'ordre du nombre d'échantillons listés (bornés par le budget du film). Annulation vue tous
//!   les 4 096 échantillons, toutes les 4 096 filles d'un conteneur et à chaque piste.
//! - Structure : temps de l'ordre du nombre de filles des conteneurs contrôlés ; en-têtes lus
//!   par une lecture brute bornée (aucun constat ni chemin calculé par boîte lue). Boîtes en
//!   double : un constat par conteneur et par groupe (le 1er doublon, `count` boîtes en trop).
//! - Un constat d'échantillon est donné **une fois par piste et par message** (le premier dans
//!   l'ordre de décodage, ou dans l'ordre du fichier pour un recouvrement), avec le nombre
//!   d'occurrences de la piste (`count`).
//!
//! # Ce qui n'est pas contrôlé ici
//!
//! - Tables coupées par une limite ([`SampleTables::truncated`]) : pas de contrôle de compte
//!   (la liste est plus courte que le compte annoncé par la limite, pas par une faute).
//! - Boîtes non lues à cause d'une limite (`mp4-box-limit`) : aucune n'est dite absente.
//! - Arbre qui ne couvre pas le fichier (film fragmenté lu jusqu'au `moov`) : pas de contrôle
//!   « hors de tout `mdat` ».
//! - Emplacement des échantillons d'une piste à référence de données externe (`dref`) :
//!   constat d'information `mp4-data-external` à la place.
//! - `mvhd.next_track_ID` : pas contrôlé (`FFmpeg` 6.1 écrit en fragmenté une valeur trop petite ;
//!   MP4.CHECK.02 ne le demande pas).
//! - Fragments (`moof`), CMAF, `emsg` : [`FragmentChecker`] (MP4.CHECK.05 à 07, fragment par
//!   fragment, voir [`fragments`]).

mod cmaf;
mod edit;
mod emsg;
mod fragments;
mod structure;
mod tables;

pub use emsg::MAX_EMSG_EVENTS;
pub use fragments::{
    Boundary, FragmentChecker, MAX_ACTIVE_SIDX, MAX_PENDING_REFS, TFDT_TOLERANCE_TICKS,
};

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use ma_core::{MsgDef, Param, Severity};

use crate::finding::{Finding, SubFamily};
use crate::header::FourCc;
use crate::movie::{Movie, Track};
use crate::path::BoxPath;
use crate::source::{ByteSource, ReadError};
use crate::tables::SampleTables;
use crate::tree::BoxTree;

/// Morceaux gardés au plus pour le contrôle de recouvrement (32 octets chacun).
pub const MAX_CHUNKS: usize = 1 << 20;

/// Contrôles d'un film : structure de l'arbre et du `moov`, tables d'échantillons des pistes
/// `tables` (`(track_ID, tables)`, celles que l'appelant a lues, chacune une fois), liste
/// d'édition. `src` : la source de l'arbre (sa longueur est celle du fichier, ou de la ressource
/// lue).
///
/// # Errors
/// `Cancelled`, ou l'erreur de la source en lisant l'en-tête d'une boîte.
pub fn check_movie(
    src: &dyn ByteSource,
    tree: &BoxTree,
    movie: &Movie,
    tables: &[(u32, &SampleTables)],
    cancel: &AtomicBool,
) -> Result<Vec<Finding>, ReadError> {
    let mut cx = Ctx {
        src,
        tree,
        movie,
        cancel,
        out: Vec::new(),
    };
    structure::check(&mut cx)?;
    let ends = tables::check(&mut cx, tables)?;
    edit::check(&mut cx, &ends)?;
    Ok(cx.out)
}

/// Contrôle en cours : source, arbre, film, constats.
pub(crate) struct Ctx<'a> {
    pub(crate) src: &'a dyn ByteSource,
    pub(crate) tree: &'a BoxTree,
    pub(crate) movie: &'a Movie,
    pub(crate) cancel: &'a AtomicBool,
    pub(crate) out: Vec<Finding>,
}

impl Ctx<'_> {
    /// Ajoute un constat sur le nœud `node` (offset de son en-tête), au chemin `path`.
    pub(crate) fn push(
        &mut self,
        def: &'static MsgDef,
        severity: Severity,
        sub: SubFamily,
        at: (u64, BoxPath),
        params: Vec<(&'static str, Param)>,
    ) -> &mut Finding {
        let f = params.into_iter().fold(
            Finding::new(def, severity, sub, at.0, at.1),
            |f, (name, v)| f.param(name, v),
        );
        self.out.push(f);
        self.out.last_mut().unwrap_or_else(|| unreachable!())
    }

    /// `Cancelled` si l'appelant a annulé.
    pub(crate) fn cancelled(&self) -> Result<(), ReadError> {
        if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            Err(ReadError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Offset de l'en-tête du nœud `node`.
    pub(crate) fn offset(&self, node: u32) -> u64 {
        self.tree.nodes[node as usize].header.offset
    }
}

/// Texte d'un code de quatre caractères (paramètre `kind`).
pub(crate) fn kind_text(k: FourCc) -> Param {
    Param::Text(crate::path::fourcc_text(k))
}

/// `path` suivi de `(kind, 0)` pour chaque type de `kinds` (1res filles de ces types).
pub(crate) fn below(path: &BoxPath, kinds: &[FourCc]) -> BoxPath {
    let mut p = path.clone();
    p.0.extend(kinds.iter().map(|&k| (k, 0)));
    p
}

/// 1re piste du film de chaque `track_ID`.
pub(crate) fn tracks_by_id(movie: &Movie) -> HashMap<u32, &Track> {
    let mut m = HashMap::with_capacity(movie.tracks.len());
    for t in &movie.tracks {
        m.entry(t.track_id).or_insert(t);
    }
    m
}
