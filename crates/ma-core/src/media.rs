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
    /// Type jamais lu : le début de l'image est perdu ([`FrameEntry::start_lost`]). Un découpeur ne
    /// le rend pas.
    Unknown,
}

/// Point d'accès aléatoire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RapKind {
    None,
    Idr,
    Cra,
    Bla,
    /// Point de reprise (SEI « recovery point » H.264 ou HEVC).
    ///
    /// `pres_span` : nombre d'images, en ordre de présentation à partir du RAP, qui ne sont pas
    /// encore correctes ; la source le calcule à partir de `recovery_frame_cnt` ou `recovery_poc_cnt`.
    ///
    /// `broken_link` : `broken_link_flag` du SEI (les images précédant le point dans l'ordre de
    /// décodage ne sont pas reconstructibles ; la navigation en tire parti, Tâche 2).
    ///
    /// `exact` : `exact_match_flag` du SEI HEVC. À 0, les images que donne un décodage commencé ici
    /// ne sont qu'approchées, même après la fenêtre (H.265 §D.3.8) : le point est relevé mais n'est
    /// jamais un départ ([`RapKind::is_start`]). H.264 : vrai, le drapeau n'est pas consulté.
    Recovery {
        pres_span: u32,
        broken_link: bool,
        exact: bool,
    },
    Intra {
        closed_gop: bool,
    },
}

impl RapKind {
    /// Un décodage peut commencer à ce point et rendre des images identiques à celles d'un décodage
    /// continu (après sa fenêtre, pour un point de reprise).
    #[must_use]
    pub fn is_start(self) -> bool {
        !matches!(self, RapKind::None | RapKind::Recovery { exact: false, .. })
    }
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
///
/// `Debug` n'écrit `start_lost` que s'il est vrai : le texte d'une entrée ordinaire, dont des tests
/// gardent l'empreinte, ne change pas.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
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
    /// Le début de l'image est perdu ([`crate::Integrity::StartLost`]) : l'entrée la représente, mais
    /// elle ne se décode pas.
    pub start_lost: bool,
}

impl FrameEntry {
    /// Un décodage peut commencer à cette image : [`RapKind::is_start`], et son début est lu.
    #[must_use]
    pub fn is_start(&self) -> bool {
        self.rap.is_start() && !self.start_lost
    }

    /// Image de tête sautable de `access`, le dernier point d'accès lu avant elle ; `lost` : le début
    /// d'une image est perdu entre les deux. Le type de NAL d'une RASL dit qu'elle est de tête, pas de
    /// qui : si elle est présentée après `access`, c'est la tête d'une CRA perdue. Sans perte, le rang ne
    /// dit rien : il suit le décodage quand le flux n'a pas d'horodatage.
    #[must_use]
    pub fn leads(&self, access: &FrameEntry, lost: bool) -> bool {
        self.leading == Leading::Skippable && (!lost || self.pres_idx < access.pres_idx)
    }
}

impl std::fmt::Debug for FrameEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("FrameEntry");
        d.field("decode_idx", &self.decode_idx)
            .field("pres_idx", &self.pres_idx)
            .field("pts", &self.pts)
            .field("picture", &self.picture)
            .field("rap", &self.rap)
            .field("leading", &self.leading);
        if self.start_lost {
            d.field("start_lost", &true);
        }
        d.finish()
    }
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

/// Échec de [`AuSource::read_au`], typé pour que l'appelant distingue un fichier changé, une base
/// supprimée et une autre erreur.
///
/// `Display` et `Error` sont écrits à la main : `ma-core` reste sans dépendance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuReadError {
    /// Le fichier est plus court que lors de l'ouverture : l'AU dépasse la coupure.
    Truncated { expected_len: u64, actual_len: u64 },
    /// Le fichier a été modifié ou remplacé depuis l'ouverture (définitif).
    Modified,
    /// Base de travail supprimée.
    Discarded,
    /// Lecture annulée (requête réseau interrompue par la fermeture du média ou le changement de
    /// variante) : un arrêt voulu, jamais un échec.
    Cancelled,
    /// Autre erreur : genre d'entrée-sortie et détail (non traduit, pour le diagnostic).
    Other {
        kind: std::io::ErrorKind,
        detail: String,
    },
}

impl std::fmt::Display for AuReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuReadError::Truncated {
                expected_len,
                actual_len,
            } => write!(
                f,
                "fichier tronqué : {expected_len} octets attendus, {actual_len} présents"
            ),
            AuReadError::Modified => f.write_str("fichier modifié depuis l'ouverture"),
            AuReadError::Discarded => f.write_str("base supprimée"),
            AuReadError::Cancelled => f.write_str("lecture annulée"),
            AuReadError::Other { kind, detail } => write!(f, "lecture ({kind}) : {detail}"),
        }
    }
}

impl std::error::Error for AuReadError {}

/// Source d'unités d'accès (une AU par image), indexée en ordre de décodage.
pub trait AuSource: Send + Sync {
    fn codec(&self) -> Codec;
    /// Codec de l'image `decode_idx` ; celui de la source par défaut. Seule une source dont le codec
    /// change en route (nouvel init d'une variante MP4) en rend plusieurs ; une source qui en
    /// enveloppe une autre doit déléguer cette fonction comme `codec`.
    fn codec_at(&self, _decode_idx: u32) -> Codec {
        self.codec()
    }
    /// Nombre d'images (ordre de décodage).
    fn len(&self) -> u32;
    fn entry(&self, decode_idx: u32) -> Option<FrameEntry>;
    fn decode_idx_of(&self, pres_idx: u32) -> Option<u32>;
    /// Remplace le contenu de `buf` par l'AU demandée.
    ///
    /// # Errors
    /// [`AuReadError`] : fichier tronqué ou modifié, base supprimée, ou autre erreur (dont
    /// `Other { kind: InvalidInput, .. }` pour une AU hors de l'index).
    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError>;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Ordre des PTS de l'index à la sortie du décodeur ([`PtsOrder`]).
    fn pts_order(&self) -> PtsOrder {
        PtsOrder::Presentation
    }
}
