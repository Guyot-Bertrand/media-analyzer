//! Constats typés de la lecture : un message (`MsgDef`), sa gravité, sa position, jamais de
//! phrase. Famille `MP4` (`ma_core::Family::Mp4`) ; la conversion en `ma_core::Message` est
//! faite par le lecteur (`ma-open`).

use ma_core::{MsgDef, Param, Severity};

use crate::path::BoxPath;

/// Sous-famille d'un constat de la famille `MP4`. Libellé de l'interface : clé
/// `report-sub-mp4-` suivie de [`SubFamily::name`] en minuscules (`locales/*/ui.ftl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubFamily {
    /// Arbre des boîtes : tailles, imbrication, boîtes obligatoires.
    Structure,
    /// Tables d'échantillons.
    Samples,
    /// Fragments (`moof`, `traf`, `trun`).
    Fragments,
    /// Contraintes CMAF.
    Cmaf,
    /// Comparaison de ce que le fichier déclare avec ce que le flux mesure (M8c).
    Declared,
}

impl SubFamily {
    /// Nom de la sous-famille (`Message::sub_family`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            SubFamily::Structure => "Structure",
            SubFamily::Samples => "Samples",
            SubFamily::Fragments => "Fragments",
            SubFamily::Cmaf => "Cmaf",
            SubFamily::Declared => "Declared",
        }
    }
}

/// Constat : message, gravité, sous-famille, offset de la boîte en cause et son chemin (renvoi :
/// paramètre de contexte `box` du message), piste, échantillon, fragment (rang à partir de 0) et
/// segment de variante (paramètre de contexte `segment`) éventuels, paramètres déclarés du
/// message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub def: &'static MsgDef,
    pub severity: Severity,
    pub sub: SubFamily,
    pub offset: u64,
    pub path: BoxPath,
    pub track: Option<u32>,
    pub sample: Option<u64>,
    pub fragment: Option<u32>,
    pub segment: Option<u32>,
    pub params: Vec<(&'static str, Param)>,
}

impl Finding {
    /// Constat sans piste, échantillon, fragment ni segment.
    #[must_use]
    pub fn new(
        def: &'static MsgDef,
        severity: Severity,
        sub: SubFamily,
        offset: u64,
        path: BoxPath,
    ) -> Finding {
        Finding {
            def,
            severity,
            sub,
            offset,
            path,
            track: None,
            sample: None,
            fragment: None,
            segment: None,
            params: Vec::new(),
        }
    }

    /// Ajoute un paramètre déclaré dans `def.params` (vérifié en debug).
    #[must_use]
    pub fn param(mut self, name: &'static str, v: Param) -> Finding {
        debug_assert!(
            self.def.params.contains(&name),
            "paramètre `{name}` non déclaré pour le message `{}`",
            self.def.id
        );
        self.params.push((name, v));
        self
    }
}
