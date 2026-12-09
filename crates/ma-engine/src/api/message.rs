//! Messages à traduire par l'appelant : le moteur n'émet aucun texte.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Valeur d'un paramètre de message.
///
/// Étiquette et contenu séparés (`{"type":"int","value":3}`) : serde refuse une variante tuple
/// d'entier ou de chaîne sous une étiquette interne. `Int` et `UInt` portent 64 bits côté Rust
/// mais sont des `number` en TypeScript (règle du module) : exacts sous 2^53, ce que respectent
/// les valeurs du moteur (offsets, compteurs, numéros) ; une valeur lue d'un flux hostile au-delà
/// (champ de syntaxe de 64 bits, rendu `UInt`) y perd sa précision, comme `NodeValue::U`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ParamValue {
    Int(#[ts(type = "number")] i64),
    #[serde(rename = "uint")]
    UInt(#[ts(type = "number")] u64),
    Pid(u16),
    Text(String),
}

/// Message à traduire par l'appelant : identifiant Fluent et paramètres nommés.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct MsgRef {
    pub id: String,
    pub params: Vec<(String, ParamValue)>,
}

impl MsgRef {
    /// Message du catalogue du moteur, sans paramètre.
    pub(crate) fn plain(def: ma_core::MsgDef) -> Self {
        Self::with(def, Vec::new())
    }

    /// Message du catalogue du moteur et ses paramètres.
    pub(crate) fn with(def: ma_core::MsgDef, params: Vec<(&str, ParamValue)>) -> Self {
        Self {
            id: def.id.to_owned(),
            params: params.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        }
    }
}

/// Gravité d'un message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Info,
}
