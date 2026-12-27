//! Ressource HTTP lue par position : requêtes `Range`, ou copie en mémoire si le serveur ne
//! sait pas lire une partie.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_io::{Cancel, EitherCancel, IoError, Locality, NetErrorKind, ReadAt, SourceImpl};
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
    /// Serveur sans lecture partielle : ressource lue d'un bloc, une fois.
    Memory(Vec<u8>),
}

/// Ressource HTTP vue comme une source lisible par position (`ma_io::Source::Http`).
///
/// `HEAD` complet (longueur, `Accept-Ranges`) : lectures par plage. Longueur annoncée sans
/// `Accept-Ranges` : ressource lue entière une fois, en mémoire, puis servie depuis cette copie.
/// `HEAD` refusé ou sans longueur : un `GET Range` du 1er octet décide (plage servie avec sa
/// longueur entière ⇒ lectures par plage ; serveur qui ignore `Range` ⇒ ce `GET` est la copie
/// en mémoire). Au-delà de [`MAX_UNRANGED_BYTES`], une copie en mémoire échoue avec
/// `NetErrorKind::TooLarge`.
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
    /// ressource de plus de [`MAX_UNRANGED_BYTES`] : refusée sans la lire si sa longueur est
    /// annoncée, après une sonde `Range` d'un octet).
    pub fn open(
        client: Arc<HttpClient>,
        url: Url,
        cancel: Arc<AtomicBool>,
    ) -> Result<HttpSource, IoError> {
        let meta = match client.head(&url, &cancel) {
            Ok(m) => Some(m),
            // `HEAD` refusé ou non pris en charge : repli sur un `GET`. Les autres statuts (404,
            // 5xx après reprises…) valent pour la ressource.
            Err(e) if head_refused(&e) => None,
            Err(e) => return Err(e.into()),
        };
        if let Some(HttpMeta {
            len: Some(len),
            accept_ranges: true,
            etag,
            last_modified,
            final_url,
            ..
        }) = meta
        {
            return Ok(HttpSource {
                client,
                url: final_url,
                cancel,
                len,
                mode: Mode::Ranged {
                    etag,
                    last_modified,
                },
            });
        }
        // Longueur annoncée sans `Accept-Ranges` : lecture d'un bloc (NET.HTTP.02). Au-delà du
        // plafond, un `GET Range` du 1er octet sonde les plages non annoncées (serveur qui sert
        // `Range` sans `Accept-Ranges`) : `206` avec la longueur entière, lectures par plage ;
        // sinon (`200`, corps abandonné après 1 octet) refus `TooLarge`.
        if let Some(m) = &meta
            && let Some(len) = m.len
        {
            if len > MAX_UNRANGED_BYTES {
                return Self::probe_over_cap(client, &m.final_url, len, cancel);
            }
            let (url, data) = client.get_final(&m.final_url, None, MAX_UNRANGED_BYTES, &cancel)?;
            return Ok(HttpSource {
                client,
                url,
                cancel,
                len: data.len() as u64,
                mode: Mode::Memory(data),
            });
        }
        // `HEAD` refusé ou sans `Content-Length` : un `GET Range` du 1er octet. `206` avec la
        // longueur entière (`Content-Range`) : lectures par plage, comme après un `HEAD`
        // complet. `200` : le serveur ignore `Range`, le corps est la ressource entière, gardée
        // en mémoire (plafond [`MAX_UNRANGED_BYTES`]) : une seule requête `GET` en tout.
        let url = meta.map_or(url, |m| m.final_url);
        let probe = match client.get_range_or_whole_meta(&url, 0..1, MAX_UNRANGED_BYTES, &cancel) {
            Ok(p) => Some(p),
            // Ressource vide (aucun octet 0) : lue d'un bloc ci-dessous.
            Err(NetError {
                kind: NetErrorKind::Status(416),
                ..
            }) => None,
            Err(e) => return Err(e.into()),
        };
        match probe {
            Some((m, data, true)) => Ok(HttpSource {
                client,
                url: m.final_url,
                cancel,
                len: data.len() as u64,
                mode: Mode::Memory(data),
            }),
            Some((
                HttpMeta {
                    total: Some(len),
                    etag,
                    last_modified,
                    final_url,
                    ..
                },
                _,
                false,
            )) => Ok(HttpSource {
                client,
                url: final_url,
                cancel,
                len,
                mode: Mode::Ranged {
                    etag,
                    last_modified,
                },
            }),
            // Plage servie sans longueur entière (`bytes 0-0/*`), ou ressource vide : lecture
            // d'un bloc.
            other => {
                let url = other.map_or(url, |(m, _, _)| m.final_url);
                // URL finale du `GET` (redirections suivies) : base des URI relatives.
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

    /// Longueur `head_len` annoncée par `HEAD` au-delà de [`MAX_UNRANGED_BYTES`] sans
    /// `Accept-Ranges` : sonde `GET Range` d'un octet (corps d'un `200` abandonné). `206` :
    /// lectures par plage (serveur qui lit `Range` sans l'annoncer), sur la longueur entière de
    /// `Content-Range`, ou celle du `HEAD` si la réponse la tait (`bytes 0-0/*`). `200` (plage
    /// ignorée) : `TooLarge`, le serveur ne permet pas la lecture partielle.
    fn probe_over_cap(
        client: Arc<HttpClient>,
        url: &Url,
        head_len: u64,
        cancel: Arc<AtomicBool>,
    ) -> Result<HttpSource, IoError> {
        match client.get_range_or_prefix_meta(url, 0..1, &cancel) {
            Ok((
                HttpMeta {
                    total,
                    etag,
                    last_modified,
                    final_url,
                    ..
                },
                _,
                false,
            )) => Ok(HttpSource {
                client,
                url: final_url,
                cancel,
                len: total.unwrap_or(head_len),
                mode: Mode::Ranged {
                    etag,
                    last_modified,
                },
            }),
            Ok(_) => Err(IoError::Net {
                kind: NetErrorKind::TooLarge,
                url: url.to_string(),
            }),
            Err(e) => Err(e.into()),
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

/// `HEAD` refusé ou non pris en charge par le serveur (le `GET` peut encore servir).
fn head_refused(e: &NetError) -> bool {
    matches!(e.kind, NetErrorKind::Status(400 | 403 | 405 | 501))
}

impl ReadAt for HttpSource {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.read(offset, buf, &self.cancel)
    }

    fn read_until(
        &self,
        offset: u64,
        buf: &mut [u8],
        stop: &Arc<AtomicBool>,
    ) -> Result<usize, IoError> {
        self.read(offset, buf, &EitherCancel(&self.cancel, stop))
    }
}

impl HttpSource {
    fn read(&self, offset: u64, buf: &mut [u8], cancel: &dyn Cancel) -> Result<usize, IoError> {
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
                    .get(&self.url, Some(offset..offset + n), n, cancel)?;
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

    fn unchanged(&self, cancel: &dyn Cancel) -> Result<(), IoError> {
        let Mode::Ranged {
            etag,
            last_modified,
        } = &self.mode
        else {
            // La copie en mémoire ne change pas.
            return Ok(());
        };
        let now = match self.client.head(&self.url, cancel) {
            Ok(m) => m,
            // `HEAD` refusé : longueur et validateurs relus sur un `GET` du 1er octet.
            Err(e) if head_refused(&e) => {
                let (mut m, _, _) =
                    self.client
                        .get_range_or_whole_meta(&self.url, 0..1, 1, cancel)?;
                m.len = m.total;
                m
            }
            Err(e) => return Err(e.into()),
        };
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
}

impl SourceImpl for HttpSource {
    fn check_unchanged(&self) -> Result<(), IoError> {
        self.unchanged(&self.cancel)
    }

    fn check_unchanged_until(&self, stop: &AtomicBool) -> Result<(), IoError> {
        self.unchanged(&EitherCancel(&self.cancel, stop))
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
