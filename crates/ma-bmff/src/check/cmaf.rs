//! Contraintes CMAF (MP4.CHECK.06, ISO/IEC 23000-19 §7.3) d'un fragment et du segment
//! d'initialisation, vues seulement quand les marques annoncent CMAF (voir
//! [`super::fragments`]) : une piste par fragment, 1er échantillon du segment synchrone, `tfdt`
//! présent, init sans échantillon ; un segment de plusieurs fragments ou morceaux est décrit
//! (information, Ruling 26). L'`emsg` après le `moof` est vu par
//! [`super::emsg`] (`mp4-cmaf-emsg-after-moof` sous marque CMAF, `mp4-emsg-misplaced` sinon).

use ma_core::{MsgDef, Param, Severity};

use super::fragments::{FragmentChecker, Out, Segment};
use crate::finding::{Finding, SubFamily};
use crate::fragment::Fragment;
use crate::messages::{
    MP4_CMAF_INIT_HAS_SAMPLES, MP4_CMAF_MULTIPLE_FRAGMENTS, MP4_CMAF_MULTIPLE_TRACKS,
    MP4_CMAF_NOT_SAP, MP4_CMAF_TFDT_MISSING,
};
use crate::path::BoxPath;
use crate::tables::SampleTables;
use crate::tree::BoxTree;

pub(super) fn cmaf(def: &'static MsgDef) -> (&'static MsgDef, Severity, SubFamily) {
    (def, Severity::Error, SubFamily::Cmaf)
}

fn traf_path(f: &Fragment, i: usize, child: Option<[u8; 4]>) -> BoxPath {
    let mut p = vec![
        (*b"moof", f.index),
        (*b"traf", u32::try_from(i).unwrap_or(u32::MAX)),
    ];
    p.extend(child.map(|k| (k, 0)));
    BoxPath(p)
}

/// Contraintes du fragment `f` ; `new` : il ouvre le segment `seg` (fragments déjà vus avant
/// lui).
pub(super) fn fragment(f: &Fragment, new: bool, seg: Segment, o: &mut Out) {
    let moof = BoxPath(vec![(*b"moof", f.index)]);
    if f.trafs.len() > 1 {
        o.push(
            cmaf(&MP4_CMAF_MULTIPLE_TRACKS),
            (f.moof_offset, moof.clone()),
            None,
            vec![("count", Param::UInt(f.trafs.len() as u64))],
        );
    }
    // Une fois par segment, au 2e fragment : description du découpage, admis par ISO/IEC
    // 23000-19 (Ruling 26).
    if !new && seg.fragments == 1 {
        o.push(
            (
                &MP4_CMAF_MULTIPLE_FRAGMENTS,
                Severity::Info,
                SubFamily::Cmaf,
            ),
            (f.moof_offset, moof),
            None,
            Vec::new(),
        );
    }
    if new
        && let Some((i, t)) = f
            .trafs
            .iter()
            .enumerate()
            .find(|(_, t)| t.samples.first().is_some_and(|s| !s.sync))
    {
        o.push(
            cmaf(&MP4_CMAF_NOT_SAP),
            (f.moof_offset, traf_path(f, i, Some(*b"trun"))),
            Some(t.track_id),
            vec![("track", Param::UInt(u64::from(t.track_id)))],
        );
    }
    if let Some((i, t)) = f.trafs.iter().enumerate().find(|(_, t)| t.tfdt.is_none()) {
        o.push(
            cmaf(&MP4_CMAF_TFDT_MISSING),
            (f.moof_offset, traf_path(f, i, None)),
            Some(t.track_id),
            vec![("track", Param::UInt(u64::from(t.track_id)))],
        );
    }
}

impl FragmentChecker {
    /// Segment d'initialisation CMAF sans échantillon : `tables` (`(track_ID, tables)` lues par
    /// l'appelant dans l'arbre `tree` du film) ; un constat par piste du film dont les tables
    /// annoncent des échantillons. Rien sans film ou hors CMAF.
    #[must_use]
    pub fn init_samples(
        &mut self,
        tree: &BoxTree,
        tables: &[(u32, &SampleTables)],
    ) -> Vec<Finding> {
        if !self.cmaf || !self.has_movie() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (id, node, path) in &self.init {
            let Some((_, t)) = tables.iter().find(|(t, _)| t == id) else {
                continue;
            };
            if t.announced == 0 {
                continue;
            }
            let offset = tree
                .nodes
                .get(*node as usize)
                .map_or(0, |n| n.header.offset);
            let mut f = Finding::new(
                &MP4_CMAF_INIT_HAS_SAMPLES,
                Severity::Error,
                SubFamily::Cmaf,
                offset,
                path.clone(),
            )
            .param("track", Param::UInt(u64::from(*id)))
            .param("count", Param::UInt(t.announced));
            f.track = Some(*id);
            out.push(f);
        }
        out
    }
}
