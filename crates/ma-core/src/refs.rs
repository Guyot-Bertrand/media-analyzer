//! Ce que dit l'en-tête d'une image de celles que le décodeur doit garder, pour le DPB, et de la durée
//! d'une image MPEG-2, pour le VBV.

/// Opération de gestion des références (H.264 §7.4.3.3, tableau 7-9), telle que codée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mmco {
    /// 1 : `difference_of_pic_nums_minus1`.
    DropShort(u32),
    /// 2 : `long_term_pic_num`.
    DropLong(u32),
    /// 3 : `difference_of_pic_nums_minus1`, `long_term_frame_idx`.
    ToLong(u32, u32),
    /// 4 : `max_long_term_frame_idx_plus1`.
    MaxLong(u32),
    /// 5.
    DropAll,
    /// 6 : `long_term_frame_idx` de l'image elle-même.
    KeepLong(u32),
}

/// Référence que garde une image HEVC (H.265 §8.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeptRef {
    /// `PicOrderCntVal`, ou ses `lsb_bits` derniers bits seulement.
    pub poc: i32,
    /// Longueur de `slice_pic_order_cnt_lsb`, si `delta_poc_msb_present_flag` = 0.
    pub lsb_bits: Option<u8>,
}

/// Ce qu'une image fait des références qui la précèdent, et de la sortie des images en attente.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum Marking {
    /// H.264, image qui n'est pas une référence : rien ne change.
    #[default]
    Unchanged,
    /// IDR (H.264).
    Idr {
        /// `no_output_of_prior_pics_flag`, ou sa valeur déduite d'un changement de taille (§C.2.3).
        no_output_of_prior: bool,
        /// `long_term_reference_flag`.
        long_term: bool,
    },
    /// H.264 : `adaptive_ref_pic_marking_mode_flag` = 0 (§8.2.5.3).
    Sliding,
    /// H.264 : opérations dans l'ordre, sans la fin (0).
    Adaptive(Vec<Mmco>),
    /// HEVC : IRAP de `NoRaslOutputFlag` = 1.
    Irap {
        /// `NoOutputOfPriorPicsFlag` (H.265 §C.3.2).
        no_output_of_prior: bool,
    },
    /// HEVC : les images qui restent des références ; les autres n'en sont plus.
    Keep(Vec<KeptRef>),
}

/// Image codée vue du DPB : une trame, ou un champ.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PictureRefs {
    /// `PicOrderCnt`, après la remise à zéro d'une opération 5.
    pub poc: i32,
    /// `nal_ref_idc` ≠ 0 ; toujours vrai en HEVC, où toute image est gardée.
    pub reference: bool,
    /// H.264, champ seul : vrai pour le champ bas.
    pub bottom: Option<bool>,
    /// Second champ d'une paire complémentaire (H.264 §3.36, §3.37) : il va avec le premier.
    pub second_field: bool,
    /// H.264 : `frame_num`, et `MaxFrameNum`.
    pub frame_num: u32,
    pub max_frame_num: u32,
    /// H.264 : images « non existantes » à déduire avant celle-ci (§8.2.5.2).
    pub missing: u32,
    /// Montrée : `OutputFlag`, `PicOutputFlag`.
    pub shown: bool,
    pub marking: Marking,
}

/// Ce qu'une image MPEG-2 dit de l'intervalle qui la suit dans le VBV (H.262 §C.9 à §C.12).
#[allow(clippy::struct_excessive_bools)] // éléments de syntaxe indépendants
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mpeg2Cadence {
    /// `progressive_sequence`, `low_delay`.
    pub progressive: bool,
    pub low_delay: bool,
    /// Image de champ.
    pub field: bool,
    pub b_picture: bool,
    pub repeat_first_field: bool,
    pub top_field_first: bool,
    pub temporal_reference: u16,
    /// Un en-tête de GOP la précède.
    pub gop: bool,
}
