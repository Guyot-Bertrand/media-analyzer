//! Répartiteur du contrat (feature `dispatch`) : traduit « nom de méthode + requête JSON » en
//! appel d'[`Engine`], pour le pont local de M6a et l'adaptateur Tauri de M6b. Aucune logique
//! métier : la requête est relue dans son type ([`EngineRequest`]), la méthode appelée par
//! [`EngineRequest::call`], la réponse réécrite en JSON. Les méthodes viennent des listes
//! uniques de [`super::methods`] (`with_json_methods!`, `with_byte_methods!`), celles des tables
//! `EngineMethods` et `EngineByteMethods` du TypeScript : un nom du contrat est toujours servi.

use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::methods::{
    EngineRequest, FramePixelsRequest, SyntaxBytesRequest, with_byte_methods, with_json_methods,
};
use super::{ApiError, Event, FramePixels};
use crate::Engine;

/// Échec d'un appel par le répartiteur.
#[derive(Debug, Clone, PartialEq)]
pub enum DispatchError {
    /// Méthode absente de la table de la voie appelée (`EngineMethods` pour [`call_json`],
    /// `EngineByteMethods` pour [`call_bytes`]).
    UnknownMethod(String),
    /// Méthode d'octets appelée par la voie JSON ([`call_json`]).
    BytesMethod(&'static str),
    /// Requête qui ne se relit pas dans le type de la méthode ; `detail` : chemin du champ en
    /// cause puis message de `serde` (`limit: invalid type: …`).
    BadRequest {
        method: &'static str,
        detail: String,
    },
    /// Erreur rendue par la méthode du moteur.
    Api(ApiError),
}

impl std::fmt::Display for DispatchError {
    /// Phrase courte, en français, reprise telle quelle dans les erreurs du pont.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownMethod(m) => write!(f, "méthode inconnue : « {m} »"),
            Self::BytesMethod(m) => {
                write!(f, "« {m} » rend des octets : elle ne s'appelle pas en JSON")
            }
            Self::BadRequest { method, detail } => {
                write!(f, "requête de « {method} » mal formée : {detail}")
            }
            Self::Api(e) => write!(f, "erreur du moteur : {e:?}"),
        }
    }
}

impl std::error::Error for DispatchError {}

/// Corps d'une méthode d'octets, sans copie.
#[derive(Debug, Clone)]
pub enum ByteBody {
    /// Pixels d'une image (`frame_pixels`), plans bout à bout dans l'ordre de
    /// [`FramePixels::planes`].
    Pixels(Arc<FramePixels>),
    /// Octets d'une entrée (`syntax_bytes`).
    Au(Arc<[u8]>),
}

impl ByteBody {
    /// Taille du corps en octets.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Pixels(p) => p.byte_len(),
            Self::Au(b) => b.len(),
        }
    }

    /// Corps vide.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Ajoute le corps à `out` (plans bout à bout pour des pixels).
    pub fn write_to(&self, out: &mut Vec<u8>) {
        match self {
            Self::Pixels(p) => {
                out.reserve(p.byte_len());
                for plane in p.planes() {
                    out.extend_from_slice(plane);
                }
            }
            Self::Au(b) => out.extend_from_slice(b),
        }
    }
}

/// Relit `request` dans `R`, en nommant la méthode en cas d'échec.
fn parse<R: EngineRequest + DeserializeOwned>(request: Value) -> Result<R, DispatchError> {
    serde_path_to_error::deserialize(request).map_err(|e| DispatchError::BadRequest {
        method: R::METHOD,
        detail: e.to_string(),
    })
}

/// Appelle la méthode de `R` et réécrit sa réponse en JSON.
fn run<R>(engine: &Engine, request: Value) -> Result<Value, DispatchError>
where
    R: EngineRequest + DeserializeOwned,
    R::Response: Serialize,
{
    let response = parse::<R>(request)?
        .call(engine)
        .map_err(DispatchError::Api)?;
    Ok(to_json(&response))
}

/// Les types du contrat se sérialisent toujours (clés de chaînes, aucun `Serialize` faillible) ;
/// garanti par les tests de fraîcheur des enregistrements.
fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("type du contrat sérialisable en JSON")
}

/// Noms des méthodes d'une liste de requêtes.
macro_rules! names {
    ($($r:ty),* $(,)?) => {
        [$(<$r as EngineRequest>::METHOD),*]
    };
}

/// Appelle la méthode JSON nommée, si elle figure dans la liste ; `None` sinon.
macro_rules! call_listed {
    ($($r:ty),* $(,)?) => {
        |engine: &Engine, method: &str, request: Value| -> Option<Result<Value, DispatchError>> {
            $(if method == <$r as EngineRequest>::METHOD {
                return Some(run::<$r>(engine, request));
            })*
            None
        }
    };
}

const JSON_NAMES: &[&str] = &with_json_methods!(names);
const BYTE_NAMES: &[&str] = &with_byte_methods!(names);

/// Méthodes à réponse JSON, dans l'ordre de `EngineMethods`.
pub fn json_methods() -> impl Iterator<Item = &'static str> {
    JSON_NAMES.iter().copied()
}

/// Méthodes à octets hors JSON, dans l'ordre de `EngineByteMethods`.
pub fn byte_methods() -> impl Iterator<Item = &'static str> {
    BYTE_NAMES.iter().copied()
}

/// Appelle la méthode JSON `method` avec `request` ; rend sa réponse en JSON.
///
/// # Errors
/// [`DispatchError::UnknownMethod`] hors de `EngineMethods`, [`DispatchError::BytesMethod`]
/// pour une méthode de `EngineByteMethods`, [`DispatchError::BadRequest`] si la requête ne se
/// relit pas, [`DispatchError::Api`] pour l'erreur de la méthode.
pub fn call_json(engine: &Engine, method: &str, request: Value) -> Result<Value, DispatchError> {
    let call = with_json_methods!(call_listed);
    if let Some(result) = call(engine, method, request) {
        return result;
    }
    match byte_methods().find(|m| *m == method) {
        Some(m) => Err(DispatchError::BytesMethod(m)),
        None => Err(DispatchError::UnknownMethod(method.to_owned())),
    }
}

/// Appelle la méthode d'octets `method` avec `request`. `frame_pixels` rend `None` quand les
/// pixels du ticket ne sont plus gardés ; `syntax_bytes` rend toujours un corps.
///
/// # Errors
/// [`DispatchError::UnknownMethod`] hors de `EngineByteMethods` (méthodes JSON comprises),
/// [`DispatchError::BadRequest`] si la requête ne se relit pas, [`DispatchError::Api`] pour
/// l'erreur de la méthode.
pub fn call_bytes(
    engine: &Engine,
    method: &str,
    request: Value,
) -> Result<Option<ByteBody>, DispatchError> {
    if method == FramePixelsRequest::METHOD {
        let pixels = parse::<FramePixelsRequest>(request)?
            .call(engine)
            .map_err(DispatchError::Api)?;
        Ok(pixels.map(ByteBody::Pixels))
    } else if method == SyntaxBytesRequest::METHOD {
        let bytes = parse::<SyntaxBytesRequest>(request)?
            .call(engine)
            .map_err(DispatchError::Api)?;
        Ok(Some(ByteBody::Au(bytes)))
    } else {
        Err(DispatchError::UnknownMethod(method.to_owned()))
    }
}

/// Événement en JSON (étiqueté par `type`, comme dans `Event` du contrat).
#[must_use]
pub fn event_json(event: &Event) -> Value {
    to_json(event)
}
