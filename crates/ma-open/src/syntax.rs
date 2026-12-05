//! Arbres syntaxiques d'une image à la demande ([`SyntaxAccess`]), pour un TS et pour un ES brut.
//!
//! [`SyntaxAccess::frame`] relit l'entrée d'index (`AuSource::read_au`), les jeux de paramètres
//! en vigueur à cette image (`Store::param_sets_at`, D3) et rend [`ma_es::au_syntax`]. Rien
//! n'est gardé entre deux appels : un saut avant ou arrière donne les jeux de l'image demandée,
//! jamais « le dernier lu ».
//!
//! Correspondance avec le fichier : en ES brut, octet du fichier = début de l'entrée +
//! `AuUnit::offset` + octet dans l'unité. En TS, la vue hexadécimale montre les octets de l'ES
//! ([`FrameSyntax::au`]) ; la position de chaque octet dans les paquets relève de la fenêtre de
//! paquets (M10).

use ma_core::{AuSource, Codec, FrameEntry};
use ma_es::{AuSyntax, StoredParam, au_syntax};
use ma_store::{Store, StoreError};
use ma_ts::TsAuSource;
use std::sync::Arc;

use crate::es_file::EsAuSource;

/// Échec de [`SyntaxAccess::frame`].
#[derive(Debug, thiserror::Error)]
pub enum SyntaxError {
    #[error("image hors de l'index")]
    UnknownFrame,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Syntaxe d'une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSyntax {
    pub entry: FrameEntry,
    /// Des octets de l'entrée ont été perdus (TS : rupture de continuité, TEI, brouillage).
    pub damaged: bool,
    /// Octets de l'entrée (vue hexadécimale).
    pub au: Vec<u8>,
    pub syntax: AuSyntax,
}

/// Source d'AU de la piste.
enum Source {
    Ts(TsAuSource),
    Es(EsAuSource),
}

impl Source {
    fn au(&self) -> &dyn AuSource {
        match self {
            Source::Ts(s) => s,
            Source::Es(s) => s,
        }
    }
}

/// Accès à la syntaxe d'une piste vidéo : codec, piste de la base, source d'AU, base.
pub struct SyntaxAccess {
    codec: Codec,
    track: u16,
    source: Source,
    store: Arc<Store>,
}

impl SyntaxAccess {
    /// Piste vidéo `source` d'un TS (piste de la base : son PID).
    pub(crate) fn ts(source: TsAuSource, store: Arc<Store>) -> SyntaxAccess {
        SyntaxAccess {
            codec: source.codec(),
            track: source.pid(),
            source: Source::Ts(source),
            store,
        }
    }

    /// Piste `track` d'un ES brut.
    pub(crate) fn es(source: EsAuSource, track: u16, store: Arc<Store>) -> SyntaxAccess {
        SyntaxAccess {
            codec: source.codec(),
            track,
            source: Source::Es(source),
            store,
        }
    }

    #[must_use]
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// Syntaxe de l'image `decode_idx` : octets de l'entrée, jeux en vigueur, unités.
    ///
    /// # Errors
    /// `UnknownFrame` (image non publiée), `Io` (lecture de l'AU), `Store`.
    pub fn frame(&self, decode_idx: u32) -> Result<FrameSyntax, SyntaxError> {
        let au_source = self.source.au();
        let entry = au_source
            .entry(decode_idx)
            .ok_or(SyntaxError::UnknownFrame)?;
        let damaged = match &self.source {
            Source::Ts(s) => s.au_info(decode_idx)?.is_some_and(|a| a.damaged),
            Source::Es(_) => false,
        };
        let mut au = Vec::new();
        au_source.read_au(decode_idx, &mut au)?;
        let rows = self.store.param_sets_at(self.track, decode_idx)?;
        let params: Vec<StoredParam<'_>> = rows
            .iter()
            .map(|r| StoredParam {
                kind: r.kind,
                id: r.id,
                serial: r.serial,
                dep: r.dep,
                decode_idx: r.decode_idx,
                offset: r.offset,
                bytes: &r.bytes,
            })
            .collect();
        let syntax = au_syntax(self.codec, &au, &params);
        Ok(FrameSyntax {
            entry,
            damaged,
            au,
            syntax,
        })
    }
}
