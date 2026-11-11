//! Ouverture d'un fichier média, hors de tout conteneur supposé.
//!
//! - [`EsFile`] : flux élémentaire vidéo brut (H.264, HEVC, MPEG-2 sans conteneur,
//!   STRUCT.OPEN.03, détecté par `ma_es::detect_es`) indexé sur sa base de travail ; sa source
//!   ([`EsAuSource`]) est en **ordre de décodage, sans horodatage** (`PtsOrder::Decode`,
//!   spec M2b §10.2).
//! - Les erreurs d'indexation sont celles de `ma-ts` ([`IndexError`], réexportée).

mod es_file;

pub use es_file::{ES_PTS_STEP, ES_RECORD_BYTES, ES_TRACK, EsAuInfo, EsAuSource, EsFile, EsIndex};
pub use ma_ts::IndexError;
