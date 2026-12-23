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
/// `sample-entries`, `parameter-sets`, `track-fragments` (`traf` d'un `moof`), `child-boxes`
/// (filles d'un `moof` ou d'un `traf`), `emsg`, `sidx`
/// (d'un fragment), `pssh` (d'un film) ou `event-boxes` (boîtes d'un échantillon d'événement,
/// [`crate::EventBoxes::truncated`]) ; `limit` : éléments gardés) ; les suivants sont
/// ignorés. `chunks` : morceaux gardés pour le contrôle de recouvrement des échantillons
/// ([`crate::check_movie`]) ; les suivants ne sont pas comparés. `sidx-references` : références
/// de `sidx` en attente de leurs fragments ([`crate::FragmentChecker`]) ; les `sidx` suivants ne
/// sont pas contrôlés. `emsg-events` : événements `emsg` distincts retenus pour le contrôle des
/// conflits ; les suivants ne sont pas comparés.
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
/// Avertissement (`Samples`) : entrée `entry` de vitesse `rate` (`media_rate` 16.16 en texte
/// décimal, point comme séparateur, par exemple « 0.5 ») autre que 1 : lue à vitesse 1.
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

// ------------------------------------------------------ contrôles des fragments (`FragmentChecker`)
//
// `fragment` : numéro du fragment (à partir de 1) ; `segment` (contexte) : segment de la variante.

/// Erreur (`Fragments`) : `mfhd.sequence_number` (`sequence`) non supérieur à celui du fragment
/// précédent (`previous`).
pub const MP4_MFHD_NOT_INCREASING: MsgDef = MsgDef {
    id: "mp4-mfhd-not-increasing",
    params: &["fragment", "sequence", "previous"],
};
/// Erreur (`Fragments`) : le `tfdt` de la piste `track` (`found`) ne suit pas la fin du fragment
/// précédent de la piste (`expected`) : trou (`delta` > 0) ou recouvrement (`delta` < 0) au-delà
/// de [`crate::TFDT_TOLERANCE_TICKS`], en ticks de la piste.
pub const MP4_TFDT_GAP: MsgDef = MsgDef {
    id: "mp4-tfdt-gap",
    params: &["fragment", "track", "expected", "found", "delta"],
};
/// Erreur (`Fragments`) : des échantillons du `trun` (`count` dans le fragment, 1re piste en
/// cause `track`) ne sont pas en entier dans le `mdat` qui suit le `moof`.
pub const MP4_TRUN_OUTSIDE_MDAT: MsgDef = MsgDef {
    id: "mp4-trun-outside-mdat",
    params: &["fragment", "track", "count"],
};
/// Erreur (`Fragments`) : le `tfhd` cite la piste `track`, absente du `moov`.
pub const MP4_TFHD_UNKNOWN_TRACK: MsgDef = MsgDef {
    id: "mp4-tfhd-unknown-track",
    params: &["fragment", "track"],
};
/// Erreur (`Fragments`) : la référence `reference` (à partir de 1) du `sidx` ne correspond pas
/// aux fragments qu'elle couvre ; `field` : `size` (ne finit pas à la fin d'un fragment),
/// `duration` (somme des durées de la piste) ou `sap` (SAP de type 1 ou 2 annoncé, 1er
/// échantillon non synchrone). Un constat par `sidx` et par champ.
pub const MP4_SIDX_MISMATCH: MsgDef = MsgDef {
    id: "mp4-sidx-mismatch",
    params: &["fragment", "field", "reference"],
};
/// Erreur (`Cmaf`) : `count` fragments de piste (`traf`) dans un fragment CMAF (un seul permis).
pub const MP4_CMAF_MULTIPLE_TRACKS: MsgDef = MsgDef {
    id: "mp4-cmaf-multiple-tracks",
    params: &["fragment", "count"],
};
/// Information (`Cmaf`) : segment CMAF de plusieurs fragments ou morceaux (chunks), admis par
/// ISO/IEC 23000-19 (Ruling 26) ; constat au 2e, une fois par segment.
pub const MP4_CMAF_MULTIPLE_FRAGMENTS: MsgDef = MsgDef {
    id: "mp4-cmaf-multiple-fragments",
    params: &["fragment"],
};
/// Erreur (`Cmaf`) : le 1er échantillon de la piste `track` du segment n'est pas synchrone.
pub const MP4_CMAF_NOT_SAP: MsgDef = MsgDef {
    id: "mp4-cmaf-not-sap",
    params: &["fragment", "track"],
};
/// Erreur (`Cmaf`) : `traf` de la piste `track` sans `tfdt`.
pub const MP4_CMAF_TFDT_MISSING: MsgDef = MsgDef {
    id: "mp4-cmaf-tfdt-missing",
    params: &["fragment", "track"],
};
/// Erreur (`Cmaf`) : le segment d'initialisation porte `count` échantillons de la piste `track`.
pub const MP4_CMAF_INIT_HAS_SAMPLES: MsgDef = MsgDef {
    id: "mp4-cmaf-init-has-samples",
    params: &["track", "count"],
};
/// Erreur (`Cmaf`) : `emsg` après le 1er `moof` du segment, sous marque CMAF (hors CMAF :
/// [`MP4_EMSG_MISPLACED`], jamais les deux).
pub const MP4_CMAF_EMSG_AFTER_MOOF: MsgDef = MsgDef {
    id: "mp4-cmaf-emsg-after-moof",
    params: &["fragment"],
};
/// Avertissement (`Fragments`) : `emsg` de version `version` inconnue (ni 0 ni 1) ; ses champs
/// ne sont pas lus.
pub const MP4_EMSG_VERSION_UNKNOWN: MsgDef = MsgDef {
    id: "mp4-emsg-version-unknown",
    params: &["fragment", "version"],
};
/// Erreur (`Fragments`) : `emsg` à `scheme_id_uri` vide.
pub const MP4_EMSG_SCHEME_EMPTY: MsgDef = MsgDef {
    id: "mp4-emsg-scheme-empty",
    params: &["fragment"],
};
/// Erreur (`Fragments`) : `emsg` de `timescale` nul (instant et durée sans unité).
pub const MP4_EMSG_TIMESCALE_ZERO: MsgDef = MsgDef {
    id: "mp4-emsg-timescale-zero",
    params: &["fragment"],
};
/// Erreur (`Fragments`) : `emsg` après le 1er `moof` du segment, hors marque CMAF (ISO/IEC
/// 23009-1 : avant le 1er `moof`).
pub const MP4_EMSG_MISPLACED: MsgDef = MsgDef {
    id: "mp4-emsg-misplaced",
    params: &["fragment"],
};
/// Erreur (`Fragments`) : `emsg` de même schéma (`scheme`, coupé à 200 caractères), valeur et
/// identifiant (`id`) qu'un précédent, aux données différentes.
pub const MP4_EMSG_CONFLICT: MsgDef = MsgDef {
    id: "mp4-emsg-conflict",
    params: &["fragment", "scheme", "id"],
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
    MP4_MFHD_NOT_INCREASING,
    MP4_TFDT_GAP,
    MP4_TRUN_OUTSIDE_MDAT,
    MP4_TFHD_UNKNOWN_TRACK,
    MP4_SIDX_MISMATCH,
    MP4_CMAF_MULTIPLE_TRACKS,
    MP4_CMAF_MULTIPLE_FRAGMENTS,
    MP4_CMAF_NOT_SAP,
    MP4_CMAF_TFDT_MISSING,
    MP4_CMAF_INIT_HAS_SAMPLES,
    MP4_CMAF_EMSG_AFTER_MOOF,
    MP4_EMSG_VERSION_UNKNOWN,
    MP4_EMSG_SCHEME_EMPTY,
    MP4_EMSG_TIMESCALE_ZERO,
    MP4_EMSG_MISPLACED,
    MP4_EMSG_CONFLICT,
];
