//! Export du rapport (RPT.EXPORT.01) : CSV machine, stable en toute langue, ou texte lisible
//! rendu par Fluent ; tâche de fond (`JobKind::Export`) qui écrit dans un chemin absolu donné par
//! l'appelant, sans y laisser de fichier partiel.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{JobId, Locale, ReportFilter};

/// Messages lus par page de l'export (curseur sur `seq`) : la mémoire de l'export ne dépend pas
/// du nombre de messages ; l'annulation est consultée à chaque page.
pub const EXPORT_PAGE: u32 = 4_096;

/// Format d'un export.
///
/// `csv` : CSV machine, UTF-8 sans BOM, séparateur `,`, fin de ligne `\n`, point décimal, aucune
/// date ; octet pour octet le même en toute langue. En-tête : `seq`, `run`, `severity`,
/// `family`, `sub_family`, `video`, `decode_idx`, `offset`, `pid`, `packet`, `program`,
/// `arrival_s`, `id`, `params`, `arrival_source` (séparés par `,`). `arrival_s` : toute heure
/// d'arrivée est estimée d'après les PCR. `arrival_source`, ajoutée en dernier : `estimated` si
/// le contrôle du message dépend de cette heure (estimée), vide sinon (voir
/// `ReportRow::arrival_source`). Le texte d'un TS dit l'origine de l'heure d'arrivée dans son
/// en-tête. `severity` et `family` : noms du contrat ;
/// `video` et `decode_idx` : image du message ; `arrival_s` : secondes, 9 décimales. `params` :
/// `nom=valeur` séparés par `;`, noms triés ; les noms sont ceux du catalogue (`[a-z0-9_-]`) ;
/// dans une valeur, `%`, `;` et `=` sont encodés en `%25`, `%3B` et `%3D` (découper sur `;`,
/// puis sur le premier `=`, puis décoder). Champ absent : vide ; champ qui contient `,`, `"`
/// ou un saut de ligne : entre guillemets, guillemet doublé.
///
/// `text` : texte lisible dans la langue `lang` : quatre lignes d'en-tête (fichier, date UTC,
/// filtre, compteurs), une ligne vide, les titres des six colonnes du rapport, puis une ligne
/// par message, colonnes séparées par une tabulation : Type, Famille, Sous-famille, Image
/// (`pres_idx`, numéro de l'image dans l'ordre de présentation, celui de la navigation ; « — »
/// sans image ou tant que l'image n'est pas publiée), Position (octet, « — » si absente),
/// Description rendue (tabulations et sauts de ligne remplacés par des espaces).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// CSV machine, le même en toute langue (voir le type). Format par défaut
    /// (`LogSettings::export_format`).
    #[default]
    Csv,
    /// Texte lisible dans la langue `lang` (voir le type).
    Text,
}

/// Export du rapport demandé à `Engine::export_report`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportExport {
    /// Chemin absolu du fichier à écrire. Il est remplacé une fois l'export réussi, s'il existe :
    /// un fichier (même en lecture seule : seul le droit d'écrire dans le dossier compte) ou un
    /// lien symbolique (le lien est remplacé par le fichier, sa cible n'est pas touchée). Un
    /// dossier est refusé (`Io { kind: "is_directory" }`), le contenu ouvert aussi, par quelque
    /// chemin ou lien que ce soit (`Io { kind: "opened_media" }`). Annulé ou en échec, l'export
    /// ne touche pas ce chemin.
    pub path: String,
    pub format: ExportFormat,
    /// Filtre du rapport (celui de l'écran) ; absent : tous les messages des analyses
    /// courantes.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub filter: ReportFilter,
    /// Langue du texte ; absente : celle des réglages (`ui.language`). Sans effet sur le CSV.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lang: Option<Locale>,
}

/// Réponse de `Engine::export_report` : la tâche de fond qui écrit le fichier (`JobKind::Export`,
/// progression, annulation ; `job_result` de la tâche finie : `JobResult::Unit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExportReport {
    pub job: JobId,
}

/// Vue dont le contenu est exporté par `Engine::export_view` : les données de la requête de la
/// vue (`structure`, `syntax_frame`, `frame_data`, `tr_dashboard`, `bitrate_stats`), mêmes
/// paramètres, mêmes erreurs.
///
/// `csv` : mêmes règles d'écriture que l'export du rapport (voir `ExportFormat`) ; nombres
/// entiers en décimal ; énumérations par leur nom du contrat ; champ absent : vide. Colonnes :
/// - `structure` : `depth`, `id`, `kind`, `pid`, `program`, `stream_type`, `codec`, `state`,
///   `errors`, `warnings` ; un nœud par ligne, parent avant enfants (`depth` 0 : racine).
///   `kind` : nature du nœud (`NodeKind` : `transport_stream`, `pat`, `program`…), pour un
///   flux sa nature (`StreamKindName` : `video`, `audio`…) ; les deux ensembles de noms sont
///   disjoints, `kind` dit donc à lui seul de quelle sorte est la ligne. `pid` : PID du flux,
///   PID de la PMT d'un programme ; `program` : numéro du programme, hérité par ses flux ;
///   `codec` : `CodecName`, ou `AudioCodecName` d'un flux audio.
/// - `syntax_tree` : `tree`, `unit`, `depth`, `name`, `idx`, `bit_offset`, `bit_len`, `value`,
///   `interp`, `fault_id`, `fault_clause` ; un nœud par ligne, arbre de gauche puis arbre de
///   droite. `tree` : `active` (jeux en vigueur) ou `picture` (unités de l'image) ; `unit` : rang
///   de l'unité dans son arbre ; `idx` : indices de l'élément (`[2][0]`) ; `value` : entier
///   (drapeau `0` ou `1`), `opaque`, vide pour un groupe ; `interp` : nom normatif, ou identifiant
///   du message suivi de `;nom=valeur` (valeurs encodées comme `params`) ; `fault_id`,
///   `fault_clause` : identifiant et clause de la règle violée.
/// - `frame_data` : `scope`, `key`, `value`. `key` : chemin du champ dans `FrameData`, `.`
///   entre deux noms ; `scope` : `picture` (clés `video`, `entry.*`, `size`, `poc`, `pic.*`) ou
///   `sequence` (clés `sequence.*`, si la séquence est connue). Rapports `num:den` ; code
///   temporel `HH:MM:SS:FF` (`;` avant les images en sautant des images) ; listes séparées par
///   `;` ; `entry.rap` : étiquette de `RapName` (`none`, `idr`, `cra`, `bla`, `recovery`,
///   `intra`), suivie pour `intra` de la ligne `entry.rap.closed_gop` (`0` ou `1`). Grilles des
///   tranches et tiles non exportées.
/// - `tr_summary` : `indicator`, `pid`, `program`, `state`, `checks`, `total`, `first_packet`,
///   `first_offset`, `last_packet`, `last_offset` ; une ligne par état d'indicateur, avec le
///   résumé de son couple (indicateur, PID), puis les résumés sans état (`program` : celui
///   d'un état du même PID, vide s'il n'y en a pas).
/// - `bitrates` : `pid`, `packets`, `share`, `mean_bps`, `min_bps`, `max_bps` ; 1re ligne : le
///   multiplex (`pid` vide, `share` 1, débit du multiplex), puis un PID par ligne. `share` :
///   6 décimales ; débits : 3 décimales ; point décimal.
/// - `timing` : `decode_index`, `picture_type`, `arrival_ms`, `dts_ms`, `pts_ms`, `margin_ms`,
///   `cadence_gap_ms`, `av_gap_ms`, puis une colonne par buffer ; une ligne par image de la fenêtre,
///   en ordre de décodage. `arrival_ms` (dernier octet), `dts_ms` (le PTS, si l'image ne porte pas de
///   DTS) et `pts_ms` : repère des horodatages du flux (`PictureTiming`) ; écarts : ceux des courbes,
///   même là où aucune règle ne juge. `arrival_ms` et `margin_ms` sont vides là où l'arrivée n'est
///   qu'estimée : avant le premier PCR, après le dernier, à travers une perte ou un saut non annoncé ; et
///   là où un saut d'horloge ou une perte sépare le DTS du dernier octet : ils n'ont plus la même base.
///   Millisecondes, 6 décimales. Buffers : remplissage que le modèle donne juste avant le retrait de
///   l'image, jamais interpolé ; vide pour une image qu'il n'a pas simulée, ou qu'il ne retire pas à
///   son instant de décodage (image en retard d'un TS ou d'un VBV à faible délai, ou sans instant sûr),
///   et tant que le contenu du buffer est inconnu : VBV sans `vbv_delay` (0xFFFF) pris en route, au début
///   d'un TS, après une perte ou après un intervalle inconnu (ainsi après la première image), jusqu'à ce
///   qu'il soit forcément plein. `tb_bits`, `mb_bits`, `eb_bits`, `cpb_nal_0_bits` (HRD NAL ou VCL, rang
///   du CPB), `vbv_bits`, `dpb_pictures` ; suffixe `_estimated` d'une estimation : `cpb_bits_estimated` (sans HRD), et `cpb_nal_0_bits_estimated` d'un MP4, qui ne
///   garde pas la taille d'origine des images (le CPB VCL, lui, n'en dépend pas).
///   Champ vide : sans objet ou inconnu, jamais 0 ; ainsi des buffers que la passe n'a pas simulés.
///
/// `text` : les mêmes lignes dans la langue `lang` : deux lignes d'en-tête (vue et fichier, date
/// UTC), une ligne vide, les titres des colonnes, puis une ligne par ligne du CSV, colonnes
/// séparées par une tabulation ; titres et valeurs d'énumération rendus par Fluent, noms
/// d'éléments de norme non traduits, arbres indentés de deux espaces par niveau (sans colonne
/// `depth`), nombres décimaux avec le séparateur de la langue, valeur absente « — ».
///
/// Le texte de `timing` fait exception : ce sont les défauts de la vidéo entière, un par ligne, chacun avec son
/// message et sa piste de solution. Son en-tête dit aussi ce qui n'a pas été contrôlé, et pourquoi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExportedView {
    /// Arbre de structure (`Engine::structure`).
    Structure,
    /// Arbres syntaxiques de l'image `decode_idx` de la piste `video` (`Engine::syntax_frame`).
    SyntaxTree { video: u32, decode_idx: u32 },
    /// Données Séquence et Image de l'image `decode_idx` de la piste `video`
    /// (`Engine::frame_data`).
    FrameData { video: u32, decode_idx: u32 },
    /// Résumé TR 101 290 (`Engine::tr_dashboard`) des PID `pids` (vide : tous).
    TrSummary {
        #[serde(default)]
        #[ts(optional = nullable)]
        pids: Vec<u16>,
    },
    /// Débits (`Engine::bitrate_stats`), extrêmes sur une fenêtre glissante de `window_ms`.
    Bitrates { window_ms: u32 },
    /// Onglet Timing de la piste `video` (`Engine::timing_view`). La tâche attend l'index, et, pour le CSV, une
    /// passe des buffers déjà demandée.
    Timing {
        video: u32,
        /// Piste audio de `av_gap_ms` ; absente : celle de l'analyse.
        #[serde(default)]
        #[ts(optional = nullable)]
        audio: Option<u32>,
        /// Fenêtre de l'axe du CSV, en ticks de 27 MHz : début compris, fin exclue ; absents : tout.
        #[serde(default)]
        #[ts(optional = nullable, type = "number | null")]
        from: Option<i64>,
        #[serde(default)]
        #[ts(optional = nullable, type = "number | null")]
        to: Option<i64>,
    },
}

/// Export du contenu d'une vue demandé à `Engine::export_view`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ViewExport {
    /// Chemin absolu du fichier à écrire, aux mêmes règles que `ReportExport::path`.
    pub path: String,
    pub format: ExportFormat,
    pub view: ExportedView,
    /// Langue du texte ; absente : celle des réglages (`ui.language`). Sans effet sur le CSV.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lang: Option<Locale>,
}

/// Réponse de `Engine::export_view` : la tâche de fond qui écrit le fichier (`JobKind::Export`,
/// progression, annulation ; `job_result` de la tâche finie : `JobResult::Unit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExportView {
    pub job: JobId,
}

/// Premiers paquets du fichier décrits par `Engine::export_diagnostic`.
pub const DIAG_FIRST_PACKETS: u32 = 500;
/// Paquets décrits avant le premier paquet de l'image choisie, et autant après son dernier.
pub const DIAG_AROUND_PACKETS: u32 = 200;
/// Taille maximale du fichier de diagnostic.
pub const DIAG_MAX_BYTES: u64 = 4 << 20;

/// Image choisie d'un export de diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DiagnosticPicture {
    pub video: u32,
    pub pres_idx: u32,
}

/// Export de diagnostic demandé à `Engine::export_diagnostic` : un texte à envoyer pour étudier un
/// défaut. Aucun nom réel n'y est écrit (fichier, dossier, machine, URL, service…) : des noms
/// fabriqués les remplacent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DiagnosticExport {
    /// Chemin absolu du fichier à écrire, aux mêmes règles que `ReportExport::path`.
    pub path: String,
    /// Image dont les paquets, l'index et le décodage sont décrits, en plus du début du fichier.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub picture: Option<DiagnosticPicture>,
    /// Langue de l'en-tête et des titres ; absente : celle des réglages (`ui.language`). Le reste du
    /// fichier est le même en toute langue.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lang: Option<Locale>,
}

/// Réponse de `Engine::export_diagnostic` : la tâche de fond qui écrit le fichier (`JobKind::Export`,
/// progression, annulation ; `job_result` de la tâche finie : `JobResult::Unit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExportDiagnostic {
    pub job: JobId,
}
