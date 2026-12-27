//! Métadonnées HDR, Dolby Vision et données ATSC lues dans une vidéo ou déclarées par son
//! conteneur : valeurs telles que codées, sans jugement.

/// `mastering_display_colour_volume` (H.264 et H.265, annexe D ; SMPTE ST 2086).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mastering {
    /// `(x, y)` de chaque primaire, par pas de 0,00002, dans l'ordre du flux : vert, bleu, rouge
    /// (ordre que les normes recommandent, sans l'imposer).
    pub primaries: [(u16, u16); 3],
    /// Point blanc `(x, y)`, par pas de 0,00002.
    pub white: (u16, u16),
    /// Par pas de 0,0001 cd/m².
    pub max_luminance: u32,
    /// Par pas de 0,0001 cd/m².
    pub min_luminance: u32,
}

impl Mastering {
    /// Luminance maximale, si elle est indiquée : hors de sa plage, la norme la dit inconnue
    /// (H.264 §D.2.29, H.265 §D.3.28).
    #[must_use]
    pub fn known_max_luminance(self) -> Option<u32> {
        Some(self.max_luminance).filter(|l| (50_000..=100_000_000).contains(l))
    }

    /// Une valeur au moins est indiquée (mêmes clauses).
    #[must_use]
    pub fn is_indicated(self) -> bool {
        self.known_max_luminance().is_some()
            || (1..=50_000).contains(&self.min_luminance)
            || self
                .primaries
                .iter()
                .chain([&self.white])
                .any(|(x, y)| (5..=37_000).contains(x) || (5..=42_000).contains(y))
    }
}

/// `content_light_level_info` (H.264 et H.265, annexe D), en cd/m² ; 0 : borne non indiquée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentLight {
    pub max_cll: u16,
    /// Maximum de la moyenne par image (`MaxFALL`).
    pub max_fall: u16,
}

impl ContentLight {
    /// Une borne au moins est indiquée : 0/0 ne dit rien du contenu (H.265 §D.3.35).
    #[must_use]
    pub fn is_indicated(self) -> bool {
        self.max_cll != 0 || self.max_fall != 0
    }
}

/// Configuration Dolby Vision déclarée par le conteneur : boîte `dvcC` ou `dvvC`, descripteur
/// 0xB0 d'un PMT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoviConfig {
    /// `dv_profile` (7 bits).
    pub profile: u8,
    /// `dv_level` (6 bits).
    pub level: u8,
    /// Métadonnées dynamiques (RPU) présentes.
    pub rpu: bool,
    /// Couche d'amélioration présente.
    pub el: bool,
    /// Couche de base présente.
    pub bl: bool,
    /// `dv_bl_signal_compatibility_id` (4 bits) ; 0 : couche de base compatible avec aucune norme,
    /// ou champ absent d'un enregistrement ancien.
    pub compatibility: u8,
}

impl DoviConfig {
    /// `flags` : les 16 bits `dv_profile` (7), `dv_level` (6), `rpu_present_flag`,
    /// `el_present_flag`, `bl_present_flag`, communs à la boîte et au descripteur ; `last` :
    /// l'octet dont les 4 bits de poids fort sont `dv_bl_signal_compatibility_id`.
    #[must_use]
    pub fn from_syntax(flags: u16, last: Option<u8>) -> Self {
        let [hi, lo] = flags.to_be_bytes();
        Self {
            profile: hi >> 1,
            level: (hi & 1) << 5 | lo >> 3,
            rpu: lo & 4 != 0,
            el: lo & 2 != 0,
            bl: lo & 1 != 0,
            compatibility: last.unwrap_or(0) >> 4,
        }
    }
}

/// Paquets d'un `cc_data` (CTA-708).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CcCount {
    /// `cc_count` : paquets annoncés, bourrage compris.
    pub total: u8,
    /// Paquets valides (`cc_valid`) CEA-608 : `cc_type` 0 et 1.
    pub cea608: u8,
    /// Paquets valides (`cc_valid`) DTVCC (CEA-708) : `cc_type` 2 et 3.
    pub dtvcc: u8,
}

/// `bar_data` (ATSC A/53 partie 4, ANSI/SCTE 128-1 §8.2.3) : dernière ligne de la barre du haut,
/// première de celle du bas, dernière colonne de la barre de gauche, première de celle de droite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BarData {
    pub top: Option<u16>,
    pub bottom: Option<u16>,
    pub left: Option<u16>,
    pub right: Option<u16>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dovi_bits() {
        // Profil 8, niveau 6, RPU et couche de base, compatibilité 1.
        let c = DoviConfig::from_syntax(8 << 9 | 6 << 3 | 0b101, Some(0x1F));
        assert_eq!(
            c,
            DoviConfig {
                profile: 8,
                level: 6,
                rpu: true,
                el: false,
                bl: true,
                compatibility: 1,
            }
        );
        // Bornes de chaque champ ; niveau à cheval sur les deux octets.
        let c = DoviConfig::from_syntax(u16::MAX, Some(0xFF));
        assert_eq!((c.profile, c.level, c.compatibility), (127, 63, 15));
        let c = DoviConfig::from_syntax(32 << 3 | 0b010, None);
        assert_eq!((c.profile, c.level, c.compatibility), (0, 32, 0));
        assert_eq!((c.rpu, c.el, c.bl), (false, true, false));
    }
}
