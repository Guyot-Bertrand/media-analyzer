//! Ressource HTTP lue par position : requêtes `Range`, ou copie en mémoire si le serveur ne
//! sait pas lire une partie.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_io::{IoError, Locality, NetErrorKind, ReadAt, SourceImpl};
use url::Url;

use crate::client::{HttpClient, HttpMeta, MAX_UNRANGED_BYTES, NetError};

/// Mode de lecture.
enum Mode {
    /// Lectures `Range` ; la validité est contrôlée par `HEAD` (longueur, `ETag`,
    /// `Last-Modified`).
    Ranged {
        etag: Option<String>,
        last_modified: Option<String>,
    },
    /// Serveur sans lecture partielle (ou `HEAD` refusé) : ressource lue d'un bloc, une fois.
    Memory(Vec<u8>),
}

/// Ressource HTTP vue comme une source lisible par position (`ma_io::Source::Http`).
///
/// Sans `Accept-Ranges` ou si `HEAD` est refusé, la ressource est lue entière une fois, en
/// mémoire, puis servie depuis cette copie ; au-delà de [`MAX_UNRANGED_BYTES`],
/// l'ouverture échoue avec `NetErrorKind::TooLarge`.
pub struct HttpSource {
    client: Arc<HttpClient>,
    /// URL après les redirections de l'ouverture.
    url: Url,
    cancel: Arc<AtomicBool>,
    len: u64,
    mode: Mode,
}

impl std::fmt::Debug for HttpSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpSource")
            // Forme de journal : identifiants d'URL masqués.
            .field("url", &ma_core::mask_userinfo(self.url.as_str()))
            .field("len", &self.len)
            .field(
                "mode",
                &match self.mode {
                    Mode::Ranged { .. } => "range",
                    Mode::Memory(_) => "mémoire",
                },
            )
            .finish_non_exhaustive()
    }
}

impl HttpSource {
    /// Ouvre `url`. `cancel` est gardé par la source : chaque lecture différée l'observe
    /// (attente par tranches de 50 ms). C'est le jeton de la session, levé par la fermeture et
    /// par le changement de variante.
    ///
    /// # Errors
    /// `IoError::Net` : échec de la requête, ou `TooLarge` (serveur sans lecture partielle et
    /// ressource de plus de [`MAX_UNRANGED_BYTES`], refusée avant le `GET` si sa longueur est
    /// annoncée).
    pub fn open(
        client: Arc<HttpClient>,
        url: Url,
        cancel: Arc<AtomicBool>,
    ) -> Result<HttpSource, IoError> {
        let meta = match client.head(&url, &cancel) {
            Ok(m) => Some(m),
            // `HEAD` refusé ou non pris en charge : repli sur une lecture entière. Les autres
            // statuts (404, 5xx après reprises…) valent pour la ressource.
            Err(NetError {
                kind: NetErrorKind::Status(400 | 403 | 405 | 501),
                ..
            }) => None,
            Err(e) => return Err(e.into()),
        };
        match meta {
            Some(HttpMeta {
                len: Some(len),
                accept_ranges: true,
                etag,
                last_modified,
                final_url,
            }) => Ok(HttpSource {
                client,
                url: final_url,
                cancel,
                len,
                mode: Mode::Ranged {
                    etag,
                    last_modified,
                },
            }),
            other => {
                let url = match other {
                    Some(m) if m.len.is_some_and(|n| n > MAX_UNRANGED_BYTES) => {
                        return Err(IoError::Net {
                            kind: NetErrorKind::TooLarge,
                            url: m.final_url.to_string(),
                        });
                    }
                    Some(m) => m.final_url,
                    None => url,
                };
                // URL finale du `GET` (redirections suivies sans `HEAD`) : base des URI relatives.
                let (url, data) = client.get_final(&url, None, MAX_UNRANGED_BYTES, &cancel)?;
                Ok(HttpSource {
                    client,
                    url,
                    cancel,
                    len: data.len() as u64,
                    mode: Mode::Memory(data),
                })
            }
        }
    }

    /// URL lue (après les redirections de l'ouverture).
    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// La ressource est servie depuis une copie en mémoire (serveur sans lecture partielle).
    #[must_use]
    pub fn is_in_memory(&self) -> bool {
        matches!(self.mode, Mode::Memory(_))
    }
}

impl ReadAt for HttpSource {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        if offset >= self.len || buf.is_empty() {
            return Ok(0);
        }
        let n = (self.len - offset).min(buf.len() as u64);
        let n_usize = usize::try_from(n).unwrap_or(buf.len());
        match &self.mode {
            Mode::Memory(data) => {
                let start = usize::try_from(offset).unwrap_or(data.len());
                buf[..n_usize].copy_from_slice(&data[start..start + n_usize]);
                Ok(n_usize)
            }
            Mode::Ranged { .. } => {
                let body = self
                    .client
                    .get(&self.url, Some(offset..offset + n), n, &self.cancel)?;
                if body.len() < n_usize {
                    return Err(IoError::Truncated {
                        expected_len: self.len,
                        actual_len: offset + body.len() as u64,
                    });
                }
                buf[..n_usize].copy_from_slice(&body);
                Ok(n_usize)
            }
        }
    }
}

impl SourceImpl for HttpSource {
    fn check_unchanged(&self) -> Result<(), IoError> {
        let Mode::Ranged {
            etag,
            last_modified,
        } = &self.mode
        else {
            // La copie en mémoire ne change pas.
            return Ok(());
        };
        let now = self.client.head(&self.url, &self.cancel)?;
        match now.len {
            Some(n) if n < self.len => {
                return Err(IoError::Truncated {
                    expected_len: self.len,
                    actual_len: n,
                });
            }
            Some(n) if n != self.len => return Err(IoError::Modified),
            _ => {}
        }
        let changed = |was: &Option<String>, is: &Option<String>| matches!((was, is), (Some(a), Some(b)) if a != b);
        if changed(etag, &now.etag) || changed(last_modified, &now.last_modified) {
            return Err(IoError::Modified);
        }
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Remote
    }

    fn is_in_memory(&self) -> bool {
        HttpSource::is_in_memory(self)
    }

    fn final_location(&self) -> Option<String> {
        Some(self.url.to_string())
    }
}
