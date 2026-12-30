//! Présence des fichiers d'une Representation dans une copie locale (`NET.DL.03`) : règle unique
//! du contrôle de fond, de l'ouverture d'une Representation et de la variante ouverte d'office.
//! Seule la présence compte : un fichier vide ou illisible est là, et son défaut est dit ailleurs.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_dash::RepRef;
use url::Url;

use super::control::MAX_PROBES;
use super::{DashModel, DashSegments, representation_chain};
use crate::ott::copy::open::{LocalCopy, State};
use crate::ott::manifest::OttManifest;

/// Ce qu'une copie locale a des segments d'une Representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InCopy {
    /// Un fichier au moins, init compris (ou trop de fichiers à chercher) : ceux qui manquent sont
    /// des erreurs.
    Present,
    /// Toutes les adresses désignent encore le serveur.
    Online,
    /// Aucun fichier ; `local` : aucune adresse ne désigne le serveur ni n'est refusée.
    Absent { local: bool },
}

/// Cherche les fichiers de `segs`, au plus `left` (décompté). `copy` : la copie est ouverte par sa
/// table, qui dit seule ce qui est copié ; un segment qu'elle dit absent avec sa cause a été demandé.
/// `None` : annulé.
pub(super) fn in_copy(
    segs: &DashSegments,
    copy: Option<&LocalCopy>,
    left: &mut u64,
    cancel: &AtomicBool,
) -> Option<InCopy> {
    let is_file = |u: &Url| u.to_file_path().is_ok_and(|p| p.is_file());
    let whole = segs.file();
    let count = if whole.is_some() { 1 } else { segs.len() };
    let (mut online, mut local) = (true, true);
    for k in 0..count {
        if k % 256 == 0 && cancel.load(Ordering::SeqCst) {
            return None;
        }
        let Some(rest) = left.checked_sub(1) else {
            return Some(InCopy::Present);
        };
        *left = rest;
        let url = whole.clone().or_else(|| segs.get(k).map(|s| s.uri));
        if let Some(copy) = copy {
            match url.as_ref().map(|u| copy.state(u)) {
                Some(State::Local(..) | State::Absent(_)) => return Some(InCopy::Present),
                Some(State::Remote) => local = false,
                Some(State::NotCopied(_)) | None => online = false,
            }
            continue;
        }
        match url.as_ref().map(|u| (u.scheme(), u)) {
            Some(("http" | "https", _)) => local = false,
            Some(("file", u)) if is_file(u) => return Some(InCopy::Present),
            Some(("file", _)) => online = false,
            _ => (online, local) = (false, false),
        }
    }
    let init = || {
        // Un init peut être partagé avec une Representation copiée : la table ne le compte pas.
        copy.is_none()
            && segs
                .init()
                .is_some_and(|(u, _)| u.scheme() == "file" && is_file(&u))
    };
    Some(if count == 0 {
        InCopy::Present
    } else if online {
        InCopy::Online
    } else if init() {
        InCopy::Present
    } else {
        InCopy::Absent { local }
    })
}

/// Representations de `m` dont un segment au moins, ou l'init, n'a pas son contenu dans `copy` ; direct :
/// ceux de la fenêtre à l'heure de la copie.
pub(crate) fn lacking(m: &DashModel, copy: &LocalCopy) -> HashSet<RepRef> {
    let now = m.is_live().then_some(copy.head.at);
    let mut sg = m.segmenter();
    let mut left = MAX_PROBES;
    let mut out = HashSet::new();
    let all = m.variant_reps.iter().chain(&m.rendition_reps);
    for &r in all.chain(&m.other_reps) {
        // Adressage incalculable : une erreur le dit.
        let Ok((segs, _)) = m.segments_at(&mut sg, r, now) else {
            continue;
        };
        let init = segs.init().map(|(u, _)| u);
        let without = |u: Url| copy.is_without(&u);
        let lacks = match segs.file() {
            Some(file) => without(file),
            // Trop de segments à chercher : ils ne sont pas tous contrôlés non plus.
            None if segs.len() > left => true,
            None => {
                left -= segs.len();
                (0..segs.len()).any(|k| segs.get(k).is_some_and(|s| without(s.uri)))
            }
        };
        if lacks || init.is_some_and(without) {
            out.insert(r);
        }
    }
    out
}

/// Vrai si `manifest` est une copie locale où aucune Period de la suite de `start` n'a de fichier,
/// toutes leurs adresses étant locales. Direct : segments de la fenêtre à l'heure de la copie, ceux
/// qu'elle a cherchés ; heure inconnue, rien n'est jugé (faux). `None` : annulé.
pub(super) fn not_copied(
    manifest: &OttManifest,
    m: &DashModel,
    start: RepRef,
    cancel: &AtomicBool,
) -> Option<bool> {
    let Some(copy) = &manifest.local_copy else {
        return Some(false);
    };
    let now = copy.at.filter(|_| m.is_live());
    if m.is_live() && now.is_none() {
        return Some(false);
    }
    let mut sg = m.segmenter();
    let mut left = MAX_PROBES;
    let mut absent = false;
    for (r, _) in representation_chain(m, start).0 {
        // Adressage incalculable : la suite s'arrête là, comme son plan ; une Period sans segment
        // ne dit rien.
        let Ok((segs, _)) = m.segments_at(&mut sg, r, now) else {
            break;
        };
        if segs.file().is_none() && segs.is_empty() {
            continue;
        }
        match in_copy(&segs, manifest.copy.as_deref(), &mut left, cancel)? {
            InCopy::Absent { local: true } => absent = true,
            _ => return Some(false),
        }
    }
    Some(absent)
}
