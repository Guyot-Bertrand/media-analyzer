//! Types de base partagés : codec, entrées d'index et source d'unités d'accès.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    Hevc,
    Mpeg2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PictureType {
    I,
    P,
    B,
}

/// Point d'accès aléatoire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RapKind {
    None,
    Idr,
    Cra,
    Bla,
    /// Point de reprise (SEI « recovery point » H.264, par exemple).
    ///
    /// `pres_span` : nombre d'images, en ordre de présentation à partir du RAP, qui ne sont pas
    /// encore correctes ; la source le calcule à partir de `recovery_frame_cnt` (Tâche 10).
    Recovery {
        pres_span: u32,
    },
    Intra {
        closed_gop: bool,
    },
}

/// Image précédant son RAP en ordre de présentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Leading {
    None,
    /// RASL ou équivalent : dépend du RAP précédent.
    Skippable,
    /// RADL : décodable seule.
    Decodable,
}

/// Entrée d'index d'une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameEntry {
    pub decode_idx: u32,
    pub pres_idx: u32,
    /// PTS **de l'index** (90 kHz), clé d'identification d'une image sortie du décodeur.
    ///
    /// Contrat (R20) : unique dans une source et strictement croissant avec `pres_idx`. Ce n'est
    /// pas forcément le PTS du flux : une source peut décaler les segments séparés par une
    /// discontinuité, ou départager des PTS répétés ou estimés. Le PTS à afficher est celui que
    /// la source expose à part (pour `ma-ts` : `AuInfo::pts_raw`).
    pub pts: i64,
    pub picture: PictureType,
    pub rap: RapKind,
    pub leading: Leading,
}

/// Ordre que suivent les PTS de l'index ([`FrameEntry::pts`]) à la sortie du décodeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PtsOrder {
    /// PTS de l'index uniques et croissants avec `pres_idx` : le décodeur sort les images par PTS
    /// croissant (R20). Cas d'un conteneur horodaté (TS).
    #[default]
    Presentation,
    /// Aucun horodatage (flux élémentaire brut, spec M2b §10.2) : les entrées sont rangées en
    /// **ordre de décodage** (`pres_idx = decode_idx`) et leur PTS est une clé d'identification
    /// interne, unique et strictement croissante avec `decode_idx`, jamais un horodatage à
    /// présenter. Le décodeur sort les images dans un ordre qui n'est pas celui de ces clés.
    /// Cet indicateur dit à l'appelant « ordre de décodage, pas d'horodatage ».
    Decode,
}

/// Source d'unités d'accès (une AU par image), indexée en ordre de décodage.
pub trait AuSource: Send + Sync {
    fn codec(&self) -> Codec;
    /// Nombre d'images (ordre de décodage).
    fn len(&self) -> u32;
    fn entry(&self, decode_idx: u32) -> Option<FrameEntry>;
    fn decode_idx_of(&self, pres_idx: u32) -> Option<u32>;
    /// Remplace le contenu de `buf` par l'AU demandée.
    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> std::io::Result<()>;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Ordre des PTS de l'index à la sortie du décodeur ([`PtsOrder`]).
    fn pts_order(&self) -> PtsOrder {
        PtsOrder::Presentation
    }
}
