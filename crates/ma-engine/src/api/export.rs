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
/// `arrival_s`, `id`, `params` (séparés par `,`). `severity` et `family` : noms du contrat ;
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// CSV machine, le même en toute langue (voir le type).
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
    /// dossier est refusé (`Io { kind: "is_directory" }`). Annulé ou en échec, l'export ne
    /// touche pas ce chemin.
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
