//! Messages de la lecture ISO BMFF et des contrôles de conformité (identifiants Fluent, jamais
//! de phrase), famille `MP4` ; la sous-famille est celle du constat ([`crate::SubFamily`]). Le
//! chemin de la boîte en cause est le paramètre de contexte `box` (`ma_core::CONTEXT_PARAMS`),
//! non déclaré ici : le type d'une boîte citée par la phrase est `kind`.
//!
//! Gravités (Ruling 13 de M8b) : une faute du fichier est une erreur (ou un avertissement pour
//! un écart toléré : version, drapeaux, liste d'édition) ; une **limite de l'analyseur**
//! (`mp4-box-limit`, `mp4-sample-limit`, `mp4-box-read-limit`, `mp4-count-limit`) est toujours
//! un avertissement.

use ma_core::MsgDef;

/// Erreur : la boîte dépasse la fin du fichier (ou de la plage lue). `size` : taille annoncée,
/// `available` : octets présents.
pub const MP4_BOX_TRUNCATED: MsgDef = MsgDef {
    id: "mp4-box-truncated",
    params: &["size", "available"],
};
/// Erreur : la boîte dépasse de son parent (`parent` : chemin du parent).
pub const MP4_BOX_OVERFLOW: MsgDef = MsgDef {
    id: "mp4-box-overflow",
    params: &["parent"],
};
/// Erreur : taille annoncée (`size`) inférieure à l'en-tête ; la boîte, étendue jusqu'à la fin
/// du parent, est [`crate::BoxState::Invalid`] et la lecture du parent s'arrête là.
pub const MP4_BOX_SIZE_INVALID: MsgDef = MsgDef {
    id: "mp4-box-size-invalid",
    params: &["size"],
};
/// Erreur : l'en-tête d'une boîte est coupé par la fin du fichier (`needed` : longueur d'en-tête
/// attendue, 8, 16 ou plus ; `available` : octets présents). Le reste forme une boîte
/// [`crate::BoxState::Invalid`].
pub const MP4_BOX_HEADER_TRUNCATED: MsgDef = MsgDef {
    id: "mp4-box-header-truncated",
    params: &["needed", "available"],
};
/// Erreur : moins de 8 octets restent avant la fin du parent, trop peu pour une boîte (`size` :
/// octets restants). Ils forment une boîte [`crate::BoxState::Invalid`].
pub const MP4_BOX_REMNANT: MsgDef = MsgDef {
    id: "mp4-box-remnant",
    params: &["size"],
};
/// Avertissement (limite de l'analyseur, Ruling 13) : limite de lecture atteinte (`kind` :
/// `depth` ou `boxes`, `limit` : sa valeur) ; la branche (ou, pour `boxes`, le reste du fichier)
/// n'est pas lue (ni contrôlée : aucune boîte n'y est dite absente).
pub const MP4_BOX_LIMIT: MsgDef = MsgDef {
    id: "mp4-box-limit",
    params: &["kind", "limit"],
};
/// Avertissement : limite de lecture de l'analyseur atteinte sur les échantillons d'une piste
/// (`track` : `track_ID`, `limit` : échantillons gardés, `announced` : échantillons annoncés par
/// `stsz`/`stz2`) ; la liste est coupée ([`crate::SampleList::truncated`]).
pub const MP4_SAMPLE_LIMIT: MsgDef = MsgDef {
    id: "mp4-sample-limit",
    params: &["track", "limit", "announced"],
};
/// Avertissement : boîte trop grande pour être lue en entier par l'analyseur (`size` : octets de
/// sa charge, `limit` : octets lus) ; seul le début est exploité.
pub const MP4_BOX_READ_LIMIT: MsgDef = MsgDef {
    id: "mp4-box-read-limit",
    params: &["size", "limit"],
};
/// Avertissement : nombre d'éléments au-delà de la limite de l'analyseur (`kind` : `tracks`,
/// `sample-entries`, `parameter-sets`, `track-fragments` (`traf` d'un `moof`), `emsg`, `sidx`
/// (d'un fragment), `pssh` (d'un film) ou `event-boxes` (boîtes d'un échantillon d'événement,
/// [`crate::EventBoxes::truncated`]) ; `limit` : éléments gardés) ; les suivants sont
/// ignorés. `chunks` : morceaux gardés pour le contrôle de recouvrement des échantillons
/// ([`crate::check_movie`]) ; les suivants ne sont pas comparés.
pub const MP4_COUNT_LIMIT: MsgDef = MsgDef {
    id: "mp4-count-limit",
    params: &["kind", "limit"],
};

// ---------------------------------------------------------------- contrôles (`check_movie`)

/// Erreur (`Structure`) : boîte obligatoire absente : `kind` (type), `parent` (chemin du parent,
/// `top` au premier niveau). Chemin du constat : le parent (vide au premier niveau).
pub const MP4_BOX_MISSING: MsgDef = MsgDef {
    id: "mp4-box-missing",
    params: &["kind", "parent"],
};
/// Erreur (`Structure`) : `count` boîte(s) `kind` en trop là où une seule est permise (un
/// constat par conteneur et par groupe ; chemin du constat : la 1re boîte en trop) ; la 1re seule
/// est lue.
pub const MP4_BOX_DUPLICATE: MsgDef = MsgDef {
    id: "mp4-box-duplicate",
    params: &["kind", "count"],
};
/// Avertissement (`Structure`) : version `version` de la boîte `kind` inconnue ; la boîte est
/// lue comme la version connue la plus proche.
pub const MP4_BOX_VERSION_UNKNOWN: MsgDef = MsgDef {
    id: "mp4-box-version-unknown",
    params: &["kind", "version"],
};
/// Avertissement (`Structure`) : drapeaux `flags` de la boîte `kind` hors de ceux que définit la
/// norme ; ignorés.
pub const MP4_BOX_FLAGS_UNKNOWN: MsgDef = MsgDef {
    id: "mp4-box-flags-unknown",
    params: &["kind", "flags"],
};
/// Erreur (`Samples`) : la table `table` (`stts`, `ctts` ou `stsc`) compte `count` échantillons,
/// `stsz`/`stz2` en annonce `expected`.
pub const MP4_SAMPLE_COUNT_MISMATCH: MsgDef = MsgDef {
    id: "mp4-sample-count-mismatch",
    params: &["track", "table", "count", "expected"],
};
/// Erreur (`Samples`) : l'échantillon `sample` (à partir de 1) de la piste `track` dépasse la fin
/// du fichier (1er de la piste ; `count` échantillons de la piste en tout, sur `announced`
/// annoncés).
pub const MP4_SAMPLE_OUT_OF_FILE: MsgDef = MsgDef {
    id: "mp4-sample-out-of-file",
    params: &["track", "sample", "announced", "count"],
};
/// Erreur (`Samples`) : l'échantillon `sample` de la piste `track` n'est pas (en entier) dans un
/// `mdat` (1er de la piste ; `count` en tout).
pub const MP4_SAMPLE_OUTSIDE_MDAT: MsgDef = MsgDef {
    id: "mp4-sample-outside-mdat",
    params: &["track", "sample", "count"],
};
/// Erreur (`Samples`) : l'échantillon `sample` de la piste `track` recouvre l'échantillon
/// `other_sample` de la piste `other_track` (1er recouvrement de la piste ; `count` morceaux de
/// la piste en recouvrement).
pub const MP4_SAMPLE_OVERLAP: MsgDef = MsgDef {
    id: "mp4-sample-overlap",
    params: &["track", "sample", "other_track", "other_sample", "count"],
};
/// Erreur (`Samples`) : `stss` cite l'échantillon `sample`, au-delà des `samples` échantillons de
/// la piste `track` (ou 0) ; `count` entrées hors bornes en tout.
pub const MP4_STSS_OUT_OF_RANGE: MsgDef = MsgDef {
    id: "mp4-stss-out-of-range",
    params: &["track", "sample", "samples", "count"],
};
/// Erreur (`Samples`) : temps de décodage de l'échantillon `sample` non supérieur à celui du
/// précédent (durée nulle dans `stts` avant la fin de la piste) ; `count` en tout.
pub const MP4_DTS_NOT_INCREASING: MsgDef = MsgDef {
    id: "mp4-dts-not-increasing",
    params: &["track", "sample", "count"],
};
/// Erreur (`Samples`) : instant de présentation négatif de l'échantillon `sample` (décalage de
/// composition), sans liste d'édition qui le compense ; `count` en tout.
pub const MP4_NEGATIVE_PTS: MsgDef = MsgDef {
    id: "mp4-negative-pts",
    params: &["track", "sample", "count"],
};
/// Information (`Samples`) : les échantillons de la piste `track` sont dans un autre fichier
/// (`dref` : entrée non auto-contenue) ; leur emplacement n'est pas contrôlé.
pub const MP4_DATA_EXTERNAL: MsgDef = MsgDef {
    id: "mp4-data-external",
    params: &["track"],
};
/// Avertissement (`Samples`) : l'entrée `entry` (à partir de 1) de la liste d'édition de la piste
/// `track` va au-delà de la fin de son média.
pub const MP4_ELST_BEYOND_TRACK: MsgDef = MsgDef {
    id: "mp4-elst-beyond-track",
    params: &["track", "entry"],
};
/// Avertissement (`Samples`) : entrée `entry` de vitesse `rate` (partie entière de
/// `media_rate`) autre que 1 : lue à vitesse 1.
pub const MP4_ELST_RATE_UNSUPPORTED: MsgDef = MsgDef {
    id: "mp4-elst-rate-unsupported",
    params: &["track", "entry", "rate"],
};
/// Information (`Samples`) : liste d'édition de la piste `track` prise en charge en partie :
/// `entries` entrées non vides (0 : liste vide ou d'entrées vides seulement ; plus d'une :
/// seule la 1re est appliquée), ou entrée vide après une entrée normale.
pub const MP4_ELST_PARTIAL: MsgDef = MsgDef {
    id: "mp4-elst-partial",
    params: &["track", "entries"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    MP4_BOX_TRUNCATED,
    MP4_BOX_OVERFLOW,
    MP4_BOX_SIZE_INVALID,
    MP4_BOX_HEADER_TRUNCATED,
    MP4_BOX_REMNANT,
    MP4_BOX_LIMIT,
    MP4_SAMPLE_LIMIT,
    MP4_BOX_READ_LIMIT,
    MP4_COUNT_LIMIT,
    MP4_BOX_MISSING,
    MP4_BOX_DUPLICATE,
    MP4_BOX_VERSION_UNKNOWN,
    MP4_BOX_FLAGS_UNKNOWN,
    MP4_SAMPLE_COUNT_MISMATCH,
    MP4_SAMPLE_OUT_OF_FILE,
    MP4_SAMPLE_OUTSIDE_MDAT,
    MP4_SAMPLE_OVERLAP,
    MP4_STSS_OUT_OF_RANGE,
    MP4_DTS_NOT_INCREASING,
    MP4_NEGATIVE_PTS,
    MP4_DATA_EXTERNAL,
    MP4_ELST_BEYOND_TRACK,
    MP4_ELST_RATE_UNSUPPORTED,
    MP4_ELST_PARTIAL,
];
