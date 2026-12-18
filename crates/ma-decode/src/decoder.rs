//! Traits `Decoder` et `DecoderFactory`, et types associés.

use crate::Codec;
use crate::types::{ColorSpec, Planes, Size, Viewport};

/// Mode de décodage effectif, déduit des images produites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecodeMode {
    /// Matériel attaché, pas encore confirmé (aucune image sortie). Un décodeur ouvert sans
    /// périphérique est [`DecodeMode::Software`] dès l'ouverture.
    Unknown,
    Hardware,
    Software,
}

/// Préférence de mode demandée à l'ouverture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModePref {
    Auto,
    SoftwareOnly,
}

/// Catégorie d'erreur de décodage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecodeErrorKind {
    InvalidData,
    Gpu,
    Unsupported,
    Device,
    Internal,
}

/// Erreur de décodage.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("erreur de décodage ({kind:?}) : {detail}")]
pub struct DecodeError {
    pub kind: DecodeErrorKind,
    pub detail: String,
}

/// Résultat d'un appel à [`Decoder::receive`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Received {
    /// Le décodeur attend davantage de données.
    NeedInput,
    /// Le vidage (après `send_eof`) est terminé.
    Drained,
    /// Image décodée puis jetée (`want` a renvoyé `None`) : aucune conversion ni transfert.
    Discarded { pts: i64 },
    /// Image décodée et convertie ; `full` est la taille d'affichage réelle de l'image décodée,
    /// `color` la matrice et la plage à appliquer à ses échantillons.
    Frame {
        pts: i64,
        image: Planes,
        corrupt: bool,
        full: Size,
        color: ColorSpec,
    },
}

/// Chemin de conversion (réduction, recadrage, transfert en RAM) d'une image décodée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ConvertPath {
    /// Aucune image convertie.
    #[default]
    Unknown,
    /// Image logicielle, convertie en RAM.
    Software,
    /// VA-API avec traitement vidéo (VPP) : réduction et recadrage sur le GPU, seule l'image
    /// affichée est transférée en RAM.
    VaapiVpp,
    /// VA-API avec VPP, mais la VPP a refusé ce viewport : surface entière projetée en lecture
    /// (ou transférée), puis réduite ou recadrée par le CPU.
    VaapiVppRefused,
    /// VA-API sans VPP (pilote qui ne l'offre pas) : surface entière projetée en lecture
    /// (`av_hwframe_map`), réduite ou recadrée par le CPU. Mode dégradé : pas de repli logiciel.
    VaapiMapped,
    /// VA-API sans VPP ni projection : transfert complet de la surface, puis conversion CPU.
    VaapiTransfer,
}

/// Compteurs et diagnostic d'un décodeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DecoderStats {
    /// Images converties vers la sortie demandée.
    pub converted: u64,
    /// Transferts (ou projections) GPU vers RAM d'une image en pleine résolution.
    pub full_res_transfers: u64,
    /// Chemin de conversion de la dernière image convertie.
    pub path: ConvertPath,
}

/// Décodeur d'un flux d'unités d'accès.
pub trait Decoder: Send {
    /// Mode effectif, déduit des images produites.
    fn mode(&self) -> DecodeMode;
    /// Nombre d'images de retard du pipeline.
    fn latency(&self) -> u32;
    /// Repli silencieux : le décodeur a été ouvert avec un périphérique matériel mais sort des
    /// images logicielles (`FFmpeg` repasse seul en logiciel, sur un seul thread, pour un profil
    /// que le GPU refuse). Faux par défaut.
    fn silent_software(&self) -> bool {
        false
    }
    /// Soumet une unité d'accès.
    fn send(&mut self, pts: i64, au: &[u8]) -> Result<(), DecodeError>;
    /// Signale la fin du flux pour vider le pipeline.
    fn send_eof(&mut self) -> Result<(), DecodeError>;
    /// Récupère la prochaine image.
    ///
    /// `want(pts)` renvoie `Some(viewport)` pour convertir l'image (réduite ou recadrée) et `None`
    /// pour la jeter sans conversion ni transfert.
    ///
    /// Les implémentations appellent [`Viewport::normalized`] avec la taille réelle de l'image
    /// décodée, avant la conversion ; le viewport normalisé est celui qui est appliqué.
    fn receive(&mut self, want: &dyn Fn(i64) -> Option<Viewport>) -> Result<Received, DecodeError>;
    /// Vide l'état du décodeur (saut, changement de position).
    fn reset(&mut self);
    /// Compteurs courants.
    fn stats(&self) -> DecoderStats;
}

/// Fabrique de décodeurs.
pub trait DecoderFactory: Send + Sync {
    fn open(&self, codec: Codec, pref: ModePref) -> Result<Box<dyn Decoder>, DecodeError>;
}

/// Événements gardés en attente de lecture, au plus (`EventQueue`, privé).
pub const MAX_PENDING_EVENTS: usize = 256;

/// Événement notable émis pendant le décodage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeEvent {
    FellBackToSoftware {
        reason: String,
        at_pres: Option<u32>,
    },
    CorruptAu {
        decode_idx: u32,
        detail: String,
    },
    /// Événements `CorruptAu` jetés faute de lecteur.
    Dropped {
        count: u32,
    },
}

/// File bornée des événements non lus : au-delà de [`MAX_PENDING_EVENTS`], le `CorruptAu` le plus
/// ancien est retiré et compté ; [`EventQueue::take`] rend en tête un [`DecodeEvent::Dropped`] si
/// le compte n'est pas nul. `FellBackToSoftware` n'est jamais retiré (il y en a au plus un par
/// navigateur).
#[derive(Debug, Default)]
pub(crate) struct EventQueue {
    events: std::collections::VecDeque<DecodeEvent>,
    dropped: u32,
}

impl EventQueue {
    pub(crate) fn push(&mut self, event: DecodeEvent) {
        if let DecodeEvent::Dropped { count } = event {
            self.dropped = self.dropped.saturating_add(count);
            return;
        }
        self.events.push_back(event);
        if self.events.len() > MAX_PENDING_EVENTS
            && let Some(oldest) = self
                .events
                .iter()
                .position(|e| matches!(e, DecodeEvent::CorruptAu { .. }))
        {
            self.events.remove(oldest);
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    pub(crate) fn extend(&mut self, events: impl IntoIterator<Item = DecodeEvent>) {
        for e in events {
            self.push(e);
        }
    }

    /// Événements en attente, précédés de `Dropped` si des événements ont été jetés.
    pub(crate) fn take(&mut self) -> Vec<DecodeEvent> {
        let dropped = std::mem::take(&mut self.dropped);
        let head = (dropped > 0).then_some(DecodeEvent::Dropped { count: dropped });
        head.into_iter().chain(self.events.drain(..)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_error_displays_kind_and_detail() {
        let e = DecodeError {
            kind: DecodeErrorKind::Gpu,
            detail: "échec".into(),
        };
        assert_eq!(e.to_string(), "erreur de décodage (Gpu) : échec");
    }

    fn corrupt(decode_idx: u32) -> DecodeEvent {
        DecodeEvent::CorruptAu {
            decode_idx,
            detail: String::new(),
        }
    }

    #[test]
    fn event_queue_drops_the_oldest_corrupt_au_and_keeps_fallbacks() {
        let fell_back = DecodeEvent::FellBackToSoftware {
            reason: "Gpu".into(),
            at_pres: Some(1),
        };
        let mut q = EventQueue::default();
        q.push(corrupt(0));
        q.push(fell_back.clone());
        for d in 1..300 {
            q.push(corrupt(d));
        }
        let events = q.take();
        assert_eq!(events.len(), MAX_PENDING_EVENTS + 1);
        assert_eq!(events[0], DecodeEvent::Dropped { count: 45 });
        assert_eq!(events[1], fell_back);
        assert_eq!(events[2], corrupt(45));
        assert_eq!(events[MAX_PENDING_EVENTS], corrupt(299));
        assert_eq!(q.take(), []);
        // Un `Dropped` reçu (d'un navigateur) s'ajoute au compte.
        q.extend([DecodeEvent::Dropped { count: 3 }, corrupt(7)]);
        q.push(DecodeEvent::Dropped { count: u32::MAX });
        assert_eq!(
            q.take(),
            [DecodeEvent::Dropped { count: u32::MAX }, corrupt(7)]
        );
    }

    #[test]
    fn stats_default_is_zero() {
        assert_eq!(DecoderStats::default().converted, 0);
        assert_eq!(DecoderStats::default().full_res_transfers, 0);
        assert_eq!(DecoderStats::default().path, ConvertPath::Unknown);
    }
}
