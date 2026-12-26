//! Client HTTP synchrone, annulable, avec reprises et plafonds. Voir la documentation de la
//! crate.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ma_io::{IoError, NetErrorKind};
use ureq::Agent;
use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig, TlsProvider};
use url::Url;

/// Copie en mémoire d'une ressource servie sans lecture partielle : plafond.
pub const MAX_UNRANGED_BYTES: u64 = 64 << 20;
/// Playlist ou page d'index HTML : plafond.
pub const MAX_TEXT_BYTES: u64 = 16 << 20;
/// Redirections suivies au plus.
pub const MAX_REDIRECTS: u32 = 5;
/// User-Agent de chaque requête : générique, sans identité.
pub const USER_AGENT: &str = concat!("media-analyzer/", env!("CARGO_PKG_VERSION"));

/// Tranche d'attente de l'appelant (observation du jeton d'annulation).
const SLICE: Duration = Duration::from_millis(50);
/// Débit plancher du corps entier (octets/s) : borne de la vie d'un fil auxiliaire abandonné.
const MIN_BODY_RATE: u64 = 128 << 10;
/// Bloc de lecture du corps.
const CHUNK: usize = 64 << 10;
/// Délai avant la 1re reprise ; doublé à chaque reprise.
const RETRY_BASE: Duration = Duration::from_millis(100);
/// Marge laissée aux délais de `ureq` avant que l'appelant ne constate lui-même le délai
/// dépassé (le diagnostic de `ureq` est plus précis).
const SLACK: Duration = Duration::from_millis(200);

/// Réglages du client.
#[derive(Debug, Clone)]
pub struct HttpConfig {
    /// Délai de connexion (TLS compris). Défaut 3 s.
    pub connect_timeout: Duration,
    /// Délai de chaque lecture : en-têtes de la réponse, puis chaque bloc du corps (pas la
    /// réponse entière). Défaut 10 s.
    pub read_timeout: Duration,
    /// Reprises après une erreur réseau ou un 5xx, jamais un 4xx. Défaut 2.
    pub retries: u8,
    /// PEM : autorités ou certificat de serveur, ajoutés à ceux du système.
    pub ca_file: Option<PathBuf>,
    /// Ignorer les erreurs de certificat (pour tout le client) ; les hôtes ouverts malgré une
    /// erreur sont retenus ([`HttpClient::insecure_hosts`]).
    pub insecure: bool,
}

impl Default for HttpConfig {
    fn default() -> HttpConfig {
        HttpConfig {
            connect_timeout: Duration::from_secs(3),
            read_timeout: Duration::from_secs(10),
            retries: 2,
            ca_file: None,
            insecure: false,
        }
    }
}

/// En-têtes utiles d'une ressource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpMeta {
    /// `Content-Length` (de la réponse entière pour `HEAD`).
    pub len: Option<u64>,
    /// `Accept-Ranges: bytes`.
    pub accept_ranges: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// URL après les redirections.
    pub final_url: Url,
    /// Longueur entière de la ressource lue dans `Content-Range` (`bytes a-b/n`) d'une
    /// réponse `206` ; `None` sans plage ou si le serveur ne la donne pas (`*`).
    pub total: Option<u64>,
    /// En-tête `Content-Disposition` brut (nom proposé d'un téléchargement).
    pub content_disposition: Option<String>,
    /// Ni `Content-Length` ni découpage en blocs (`Transfer-Encoding`) : le corps finit à la
    /// fermeture de la connexion, une coupure ne se distingue pas d'une fin.
    pub until_close: bool,
}

/// Échec d'une requête : genre, URL demandée, diagnostic technique (non traduit ; pour
/// `TooLarge`, le plafond en octets), genre d'une écriture locale impossible. `url` et `detail` sont montrés tels quels, identifiants
/// (`user:pass@`) et chaîne de requête compris (décision du porteur du 2026-12-22) ; les formes
/// de journal (`Debug`, `Display`) les masquent ([`ma_core::mask_userinfo`]).
#[derive(Clone, thiserror::Error)]
#[error(
    "réseau : {kind:?} ({}) : {}",
    ma_core::mask_userinfo(url),
    ma_core::mask_userinfo(detail)
)]
pub struct NetError {
    pub kind: NetErrorKind,
    pub url: String,
    pub detail: String,
    /// Écriture locale impossible autrement que faute de place ([`HttpClient::get_to`]) : genre
    /// de l'erreur d'entrée/sortie ; `None` pour toute autre erreur (revue N4 de M8c).
    pub write: Option<std::io::ErrorKind>,
}

impl NetError {
    /// `TooLarge` d'une écriture impossible faute de place ([`HttpClient::get_to`]), et non
    /// d'un corps au-delà du plafond de l'appel.
    #[must_use]
    pub fn is_disk_full(&self) -> bool {
        self.kind == NetErrorKind::TooLarge && self.detail.starts_with(DISK_FULL)
    }

    /// `TooLarge` d'un appel arrêté par son appelant (`on_block` a rendu `false` :
    /// place refusée), et non d'un corps au-delà du plafond de l'appel.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        self.kind == NetErrorKind::TooLarge && self.detail.starts_with(REFUSED)
    }

    /// Écriture locale impossible autrement que faute de place ([`HttpClient::get_to`] :
    /// droits, système de fichiers en lecture seule, erreur d'entrée/sortie…) : son genre.
    /// `None` pour toute autre erreur (réseau, protocole). Lu dans [`NetError::write`], jamais
    /// dans le texte du détail (qui reste pour les journaux).
    #[must_use]
    pub fn local_write(&self) -> Option<std::io::ErrorKind> {
        self.write
    }
}

/// Forme de journal : identifiants d'URL masqués.
impl std::fmt::Debug for NetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetError")
            .field("kind", &self.kind)
            .field("url", &ma_core::mask_userinfo(&self.url))
            .field("detail", &ma_core::mask_userinfo(&self.detail))
            .field("write", &self.write)
            .finish()
    }
}

impl From<NetError> for IoError {
    fn from(e: NetError) -> IoError {
        IoError::Net {
            kind: e.kind,
            url: e.url,
        }
    }
}

/// Échec d'un essai : genre, diagnostic, et si l'essai peut être rejoué.
#[derive(Debug)]
struct Failure {
    kind: NetErrorKind,
    detail: String,
    retry: bool,
    /// Écriture locale impossible ([`write_failure`]) : son genre.
    write: Option<std::io::ErrorKind>,
}

impl Failure {
    fn new(kind: NetErrorKind, detail: impl Into<String>, retry: bool) -> Failure {
        Failure {
            kind,
            detail: detail.into(),
            retry,
            write: None,
        }
    }
}

/// Décision sur le début d'un corps ([`HttpClient::get_if`]) : `None`, à revoir avec plus
/// d'octets ; `Some(true)`, la ressource est voulue entière ; `Some(false)`, corps abandonné.
pub type Want = fn(&[u8]) -> Option<bool>;

#[derive(Debug, Clone, Copy)]
enum Method {
    Head,
    Get,
    /// `GET Range` ; une réponse `200` (serveur qui ignore `Range`) est lue entière, jusqu'à ce
    /// plafond, au lieu d'être une erreur. `prefix` : au-delà du plafond, le corps est coupé
    /// (la connexion abandonnée) au lieu d'être refusé (`TooLarge`) — début de la ressource.
    GetOrWhole {
        whole_cap: u64,
        prefix: bool,
    },
    /// `GET Range` d'une ressource entière dont le début décide si elle est lue jusqu'au bout.
    GetIf(Want),
    /// Corps écrit dans un fichier par [`HttpClient::get_to`] : les en-têtes puis chaque bloc
    /// sont passés à l'appelant ([`Msg`]) ; `Range: bytes=<from>-` pour une reprise.
    Stream {
        from: Option<u64>,
    },
}

/// Message du fil auxiliaire à l'appelant.
enum Msg {
    /// En-têtes d'une réponse 2xx (`Method::Stream`) : statut, début de `Content-Range`.
    Head(HttpMeta, u16, Option<u64>),
    /// Bloc du corps (`Method::Stream`).
    Block(Vec<u8>),
    /// Fin de l'essai.
    Done(Result<Outcome, Failure>),
}

/// État d'un téléchargement dans un fichier ([`HttpClient::get_to`]), d'un essai à l'autre.
struct Stream<'a> {
    out: &'a mut File,
    max_bytes: u64,
    on_block: &'a mut dyn FnMut(u64, Option<u64>) -> bool,
    /// Octets écrits dans `out` (sa longueur).
    written: u64,
    /// Longueur entière attendue, si connue.
    total: Option<u64>,
    /// `ETag` et `Last-Modified` de la réponse dont `out` tient le début.
    validators: Option<(Option<String>, Option<String>)>,
}

impl Stream<'_> {
    /// Vide le fichier : la réponse suivante est écrite depuis le début. Si des octets avaient
    /// été écrits, l'appelant en est prévenu par `on_block(0, None)` (sa progression repart de
    /// zéro).
    fn restart(&mut self) -> Result<(), Failure> {
        self.out.set_len(0).map_err(|e| write_failure(&e))?;
        self.out
            .seek(SeekFrom::Start(0))
            .map_err(|e| write_failure(&e))?;
        let had = self.written > 0;
        self.written = 0;
        self.total = None;
        self.validators = None;
        if had {
            // Moins d'octets qu'avant : jamais refusé.
            let _ = (self.on_block)(0, None);
        }
        Ok(())
    }

    /// En-têtes d'une réponse : reprise à la suite, ou réécriture depuis le début.
    fn head(&mut self, meta: &HttpMeta, status: u16, start: Option<u64>) -> Result<(), Failure> {
        let validators = (meta.etag.clone(), meta.last_modified.clone());
        let append = status == 206
            && self.written > 0
            && start == Some(self.written)
            && self.validators.as_ref() == Some(&validators)
            // Sans validateur, seule la longueur entière peut dire que la ressource a changé.
            && (meta.total.is_none() || self.total.is_none() || meta.total == self.total);
        if status == 206 && !append {
            // Plage décalée ou ressource changée : la suite ne se raccorde pas ; la reprise
            // suivante redemande la ressource entière.
            self.restart()?;
            return Err(Failure::new(
                NetErrorKind::Protocol,
                "reprise refusée : ressource changée ou plage décalée",
                true,
            ));
        }
        if !append {
            // `200` (première réponse, ou serveur qui ignore `Range`) : tout est réécrit.
            self.restart()?;
            self.validators = Some(validators);
        }
        let total = if append {
            meta.total.or(meta.len.map(|l| self.written + l))
        } else {
            meta.len
        };
        if total.is_some_and(|t| t > self.max_bytes) {
            return Err(too_large(self.max_bytes));
        }
        self.total = total;
        Ok(())
    }

    fn block(&mut self, b: &[u8]) -> Result<(), Failure> {
        let n = b.len() as u64;
        if self.written + n > self.max_bytes {
            return Err(too_large(self.max_bytes));
        }
        self.out.write_all(b).map_err(|e| write_failure(&e))?;
        self.written += n;
        if !(self.on_block)(self.written, self.total) {
            return Err(Failure::new(
                NetErrorKind::TooLarge,
                format!("{REFUSED} par l'appelant)"),
                false,
            ));
        }
        Ok(())
    }
}

/// Début du détail d'un `TooLarge` dû à une écriture impossible faute de place (disque plein),
/// et non à un plafond ([`NetError::is_disk_full`]). `limit` y vaut 0.
const DISK_FULL: &str = "0 (disque plein";

/// Début du détail d'un `TooLarge` d'un appel arrêté par son appelant
/// ([`NetError::is_refused`]).
const REFUSED: &str = "0 (place refusée";

/// Début du détail d'une écriture locale impossible, suivi du genre de l'erreur (`Debug` de
/// `std::io::ErrorKind`) : pour les journaux seulement, le genre est porté par
/// [`NetError::write`].
const WRITE: &str = "écriture locale : ";

/// Écriture du fichier impossible : place qui manque (`TooLarge`), sinon `Protocol` marqué
/// écriture locale ([`NetError::local_write`]).
fn write_failure(e: &std::io::Error) -> Failure {
    if matches!(
        e.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    ) {
        Failure::new(NetErrorKind::TooLarge, format!("{DISK_FULL} : {e})"), false)
    } else {
        Failure {
            write: Some(e.kind()),
            ..Failure::new(
                NetErrorKind::Protocol,
                format!("{WRITE}{:?} ({e})", e.kind()),
                false,
            )
        }
    }
}

/// Client HTTP(S) synchrone. Partageable entre fils (`Arc<HttpClient>`).
pub struct HttpClient {
    cfg: HttpConfig,
    /// Agent qui vérifie les certificats.
    strict: Agent,
    /// Agent sans vérification (`insecure`), pour les hôtes dont le certificat a été refusé.
    lax: Option<Agent>,
    /// Origines (schéma, hôte, port) dont le certificat a réellement été refusé : elles seules
    /// passent par l'agent sans vérification.
    lax_origins: Mutex<BTreeSet<(String, String, u16)>>,
    /// Trace des connexions non vérifiées : hôte → raisons (certificat refusé, redirection de
    /// HTTPS vers HTTP), sans doublon, dans l'ordre d'arrivée.
    insecure: Mutex<BTreeMap<String, Vec<String>>>,
}

impl std::fmt::Debug for HttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpClient")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl HttpClient {
    /// Client selon `cfg`. Les autorités du système sont chargées ici.
    ///
    /// # Errors
    /// `ca_file` illisible ou sans certificat : `NetErrorKind::Certificate`.
    pub fn new(cfg: HttpConfig) -> Result<HttpClient, NetError> {
        let mut roots: Vec<Certificate<'static>> = rustls_native_certs::load_native_certs()
            .certs
            .iter()
            .map(|c| Certificate::from_der(c.as_ref()).to_owned())
            .collect();
        if let Some(path) = &cfg.ca_file {
            roots.extend(read_ca_file(path)?);
        }
        let roots = Arc::new(roots);
        let strict = agent(&cfg, &roots, false);
        let lax = cfg.insecure.then(|| agent(&cfg, &roots, true));
        Ok(HttpClient {
            cfg,
            strict,
            lax,
            lax_origins: Mutex::new(BTreeSet::new()),
            insecure: Mutex::new(BTreeMap::new()),
        })
    }

    /// Réglages du client.
    #[must_use]
    pub fn config(&self) -> &HttpConfig {
        &self.cfg
    }

    /// En-têtes de `url` (`HEAD`, redirections suivies).
    ///
    /// # Errors
    /// Voir [`NetErrorKind`] ; `Cancelled` moins de 50 ms après la levée de `cancel`.
    pub fn head(&self, url: &Url, cancel: &AtomicBool) -> Result<HttpMeta, NetError> {
        self.call(Method::Head, url, None, 0, cancel, None)
            .map(|(meta, _, _)| meta)
    }

    /// Corps de `url` écrit dans `out` (vidé d'abord) par blocs de 64 Kio, sans le garder en
    /// mémoire ; `on_block(reçus, total)` après chaque bloc (`false` : arrêt, `TooLarge`
    /// [`NetError::is_refused`] — place refusée par l'appelant) ; `max_bytes` : plafond (place
    /// libre), `TooLarge` au-delà (dès les en-têtes si `Content-Length` le dépasse) ; délai de
    /// lecture entre deux blocs ; redirections, CA, `insecure` et identifiants d'URL comme
    /// [`HttpClient::get`].
    ///
    /// Reprises (au plus [`HttpConfig::retries`], pauses de `get`) : une erreur reprenable avant
    /// le 1er octet du corps rejoue la requête ; après, `Range: bytes=<octets écrits>-`. Une
    /// réponse `206` qui commence à cette longueur, aux mêmes `ETag`/`Last-Modified` et à la même
    /// longueur entière que la 1re, est écrite à la suite ; une réponse `200` (serveur qui ignore `Range`) vide `out`
    /// et tout est réécrit ; tout autre `206` vide `out` et la reprise suivante redemande la
    /// ressource entière. Jamais d'octets ajoutés en double. Corps encore court, reprises
    /// épuisées : `Protocol`. Rend les en-têtes de la dernière réponse, `len` et `total` étant
    /// la longueur entière écrite.
    ///
    /// # Errors
    /// Voir [`NetErrorKind`] ; `Cancelled` moins de 50 ms après la levée de `cancel` ; une
    /// écriture impossible faute de place est `TooLarge`. `out` garde alors ce qui a été écrit :
    /// à l'appelant de le supprimer.
    pub fn get_to(
        &self,
        url: &Url,
        out: &mut File,
        max_bytes: u64,
        cancel: &AtomicBool,
        on_block: &mut dyn FnMut(u64, Option<u64>) -> bool,
    ) -> Result<HttpMeta, NetError> {
        let mut st = Stream {
            out,
            max_bytes,
            on_block,
            written: 0,
            total: None,
            validators: None,
        };
        st.restart().map_err(|f| Self::error(url, f))?;
        let (mut meta, _, _) = self.call(
            Method::Stream { from: None },
            url,
            None,
            u64::MAX,
            cancel,
            Some(&mut st),
        )?;
        if let Some(t) = st.total
            && t != st.written
        {
            let f = Failure::new(
                NetErrorKind::Protocol,
                format!("corps tronqué : {} octets sur {t}", st.written),
                false,
            );
            return Err(Self::error(&meta.final_url, f));
        }
        meta.len = Some(st.written);
        meta.total = Some(st.written);
        Ok(meta)
    }

    /// Corps de `url`, ou de la plage `range` (`Range: bytes=…`, réponse `206` attendue).
    /// `max_bytes` : plafond du corps ; au-delà, `NetErrorKind::TooLarge` sans lire la suite.
    ///
    /// # Errors
    /// Voir [`NetErrorKind`] ; `Cancelled` moins de 50 ms après la levée de `cancel`, reprises
    /// comprises.
    // Signature fixée par le plan M8a (Tâche 4) : la plage est passée par valeur.
    #[allow(clippy::needless_pass_by_value)]
    pub fn get(
        &self,
        url: &Url,
        range: Option<Range<u64>>,
        max_bytes: u64,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>, NetError> {
        self.call(Method::Get, url, range.as_ref(), max_bytes, cancel, None)
            .map(|(_, body, _)| body)
    }

    /// Comme [`HttpClient::get`], avec l'URL finale (après les redirections).
    ///
    /// # Errors
    /// Voir [`HttpClient::get`].
    #[allow(clippy::needless_pass_by_value)]
    pub fn get_final(
        &self,
        url: &Url,
        range: Option<Range<u64>>,
        max_bytes: u64,
        cancel: &AtomicBool,
    ) -> Result<(Url, Vec<u8>), NetError> {
        self.call(Method::Get, url, range.as_ref(), max_bytes, cancel, None)
            .map(|(meta, body, _)| (meta.final_url, body))
    }

    /// Plage `range` de `url` en une seule requête : `GET Range` (réponse `206`, au plus
    /// `range.end - range.start` octets) ; un serveur qui ignore `Range` et répond `200` voit son
    /// corps lu entier, jusqu'à `whole_cap` octets. Rend le corps et `true` s'il s'agit de la
    /// ressource entière (la plage reste à extraire). Toute autre réponse non conforme (corps
    /// coupé, `Content-Range` erroné) reste une erreur.
    ///
    /// # Errors
    /// Comme [`HttpClient::get`].
    pub fn get_range_or_whole(
        &self,
        url: &Url,
        range: Range<u64>,
        whole_cap: u64,
        cancel: &AtomicBool,
    ) -> Result<(Vec<u8>, bool), NetError> {
        self.get_range_or_whole_meta(url, range, whole_cap, cancel)
            .map(|(_, body, whole)| (body, whole))
    }

    /// Comme [`HttpClient::get_range_or_whole`], avec les en-têtes de la réponse (longueur
    /// entière de `Content-Range` dans [`HttpMeta::total`]).
    ///
    /// # Errors
    /// Comme [`HttpClient::get`].
    pub fn get_range_or_whole_meta(
        &self,
        url: &Url,
        range: Range<u64>,
        whole_cap: u64,
        cancel: &AtomicBool,
    ) -> Result<(HttpMeta, Vec<u8>, bool), NetError> {
        let len = range.end.saturating_sub(range.start);
        self.call(
            Method::GetOrWhole {
                whole_cap,
                prefix: false,
            },
            url,
            Some(&range),
            len,
            cancel,
            None,
        )
    }

    /// Tête de `url` jusqu'à `range.end` : `GET Range` (réponse `206`, la plage) ; un serveur qui
    /// ignore `Range` et répond `200` voit son corps lu jusqu'à `range.end` octets puis
    /// abandonné (jamais `TooLarge` pour une ressource plus longue). Rend le corps et `true`
    /// s'il commence à l'octet 0 de la ressource (la plage reste à extraire).
    ///
    /// # Errors
    /// Comme [`HttpClient::get`].
    pub fn get_range_or_prefix(
        &self,
        url: &Url,
        range: Range<u64>,
        cancel: &AtomicBool,
    ) -> Result<(Vec<u8>, bool), NetError> {
        self.get_range_or_prefix_meta(url, range, cancel)
            .map(|(_, body, whole)| (body, whole))
    }

    /// Comme [`HttpClient::get_range_or_prefix`], avec les en-têtes de la réponse (longueur
    /// entière de `Content-Range` dans [`HttpMeta::total`]) : sonde de `Range` sans lire une
    /// ressource entière d'un serveur qui l'ignore.
    ///
    /// # Errors
    /// Comme [`HttpClient::get`].
    pub fn get_range_or_prefix_meta(
        &self,
        url: &Url,
        range: Range<u64>,
        cancel: &AtomicBool,
    ) -> Result<(HttpMeta, Vec<u8>, bool), NetError> {
        let len = range.end.saturating_sub(range.start);
        self.call(
            Method::GetOrWhole {
                whole_cap: range.end,
                prefix: true,
            },
            url,
            Some(&range),
            len,
            cancel,
            None,
        )
    }

    /// Ressource lue en **une seule requête**, dont le début décide de la suite : `want` juge le
    /// corps qui grandit (dès 64 octets, puis à chaque doublement, et à la fin) ; un refus abandonne la
    /// connexion et rend ce qui est lu. Rend le corps et `true` s'il est entier. Le serveur peut
    /// ignorer `Range`.
    ///
    /// # Errors
    /// Comme [`HttpClient::get`] ; `TooLarge` pour une ressource voulue (ou jamais jugée) de plus
    /// de `max_bytes` octets.
    pub fn get_if(
        &self,
        url: &Url,
        max_bytes: u64,
        want: Want,
        cancel: &AtomicBool,
    ) -> Result<(HttpMeta, Vec<u8>, bool), NetError> {
        // Un octet de plus que le plafond : une ressource trop longue se voit sans sa taille.
        let range = 0..max_bytes.saturating_add(1);
        self.call(
            Method::GetIf(want),
            url,
            Some(&range),
            max_bytes,
            cancel,
            None,
        )
    }

    /// Hôtes dont une connexion n'a pas été vérifiée (option `insecure`) : certificat refusé
    /// puis ignoré, ou hôte atteint en clair par une redirection depuis HTTPS. Triés ; détail
    /// dans [`HttpClient::insecure_events`].
    ///
    /// # Panics
    /// Si le verrou est empoisonné.
    #[must_use]
    pub fn insecure_hosts(&self) -> Vec<String> {
        self.insecure.lock().unwrap().keys().cloned().collect()
    }

    /// Connexions non vérifiées, triées par hôte : `(hôte, raison)`, une entrée par raison
    /// distincte. Raisons : erreur de certificat ignorée (préfixée de l'origine
    /// `https://hôte:port`), ou redirection de HTTPS vers HTTP suivie grâce à l'option (au nom
    /// de l'hôte atteint en clair).
    ///
    /// # Panics
    /// Si le verrou est empoisonné.
    #[must_use]
    pub fn insecure_events(&self) -> Vec<(String, String)> {
        self.insecure
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(h, rs)| rs.iter().map(move |r| (h.clone(), r.clone())))
            .collect()
    }

    fn record_insecure(&self, host: &str, reason: String) {
        let mut map = self.insecure.lock().unwrap();
        let reasons = map.entry(host.to_string()).or_default();
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    }

    fn error(url: &Url, f: Failure) -> NetError {
        NetError {
            kind: f.kind,
            url: url.to_string(),
            detail: f.detail,
            write: f.write,
        }
    }

    /// Requête et redirections, suivies ici (et non par `ureq`) : chaque saut choisit son agent
    /// (vérification ou non) d'après l'hôte qu'il atteint, et c'est cet hôte qui est retenu.
    fn call(
        &self,
        method: Method,
        url: &Url,
        range: Option<&Range<u64>>,
        max_bytes: u64,
        cancel: &AtomicBool,
        mut stream: Option<&mut Stream<'_>>,
    ) -> Result<(HttpMeta, Vec<u8>, bool), NetError> {
        let mut cur = url.clone();
        let mut hops = 0u32;
        let mut retried = 0u8;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(Self::error(&cur, cancelled()));
            }
            let host = cur.host_str().unwrap_or_default().to_string();
            let origin = (
                cur.scheme().to_string(),
                host.clone(),
                cur.port_or_known_default().unwrap_or(0),
            );
            let known_insecure = self.lax_origins.lock().unwrap().contains(&origin);
            let agent = match &self.lax {
                Some(lax) if known_insecure => lax,
                _ => &self.strict,
            };
            let method = resume_from(method, stream.as_deref());
            let attempt = self.attempt(
                agent,
                method,
                &cur,
                range.cloned(),
                max_bytes,
                cancel,
                stream.as_deref_mut(),
            );
            match attempt {
                Ok(Outcome::Done(mut meta, body, whole)) => {
                    meta.final_url = cur;
                    return Ok((meta, body, whole));
                }
                Ok(Outcome::Redirect(location)) => {
                    hops += 1;
                    if hops > MAX_REDIRECTS {
                        let f = Failure::new(
                            NetErrorKind::Protocol,
                            format!("plus de {MAX_REDIRECTS} redirections"),
                            false,
                        );
                        return Err(Self::error(url, f));
                    }
                    let mut next = cur.join(&location).map_err(|e| {
                        Self::error(
                            &cur,
                            Failure::new(
                                NetErrorKind::Protocol,
                                format!("redirection illisible ({e})"),
                                false,
                            ),
                        )
                    })?;
                    if !matches!(next.scheme(), "http" | "https") {
                        return Err(Self::error(
                            &cur,
                            Failure::new(
                                NetErrorKind::Protocol,
                                format!("redirection vers un schéma refusé ({})", next.scheme()),
                                false,
                            ),
                        ));
                    }
                    keep_credentials(&cur, &mut next);
                    if cur.scheme() == "https" && next.scheme() == "http" {
                        let detail = format!(
                            "redirection de HTTPS vers {} ({} → {})",
                            next.scheme().to_uppercase(),
                            cur,
                            next
                        );
                        if self.lax.is_none() {
                            return Err(Self::error(
                                &cur,
                                Failure::new(NetErrorKind::Protocol, detail, false),
                            ));
                        }
                        // Trace seulement : l'hôte en clair ne passe pas pour autant à l'agent
                        // sans vérification.
                        self.record_insecure(next.host_str().unwrap_or_default(), detail);
                    }
                    cur = next;
                }
                Err(f) if f.kind == NetErrorKind::Certificate && self.lax.is_some() => {
                    if known_insecure {
                        return Err(Self::error(&cur, f));
                    }
                    // Certificat refusé, option `insecure` : l'hôte atteint est retenu avec
                    // l'erreur, l'essai rejoué sans vérification (ce n'est pas une reprise).
                    let reason = format!("https://{}:{} : {}", origin.1, origin.2, f.detail);
                    self.lax_origins.lock().unwrap().insert(origin);
                    self.record_insecure(&host, reason);
                }
                Err(f) if f.retry && retried < self.cfg.retries => {
                    let pause = RETRY_BASE * (1u32 << retried.min(4));
                    retried += 1;
                    if !pause_unless_cancelled(pause, cancel) {
                        return Err(Self::error(&cur, cancelled()));
                    }
                }
                Err(f) => return Err(Self::error(&cur, f)),
            }
        }
    }

    /// Un essai, sur un fil auxiliaire ; l'appelant observe `cancel` et la progression.
    // `stream` : état du téléchargement de `get_to` (en-têtes et blocs reçus ici).
    #[allow(clippy::too_many_arguments)]
    fn attempt(
        &self,
        agent: &Agent,
        method: Method,
        url: &Url,
        range: Option<Range<u64>>,
        max_bytes: u64,
        cancel: &AtomicBool,
        mut stream: Option<&mut Stream<'_>>,
    ) -> Result<Outcome, Failure> {
        let (tx, rx) = mpsc::sync_channel(4);
        let job = Job {
            agent: agent.clone(),
            method,
            url: url.clone(),
            range,
            max_bytes,
            // Téléchargement dans un fichier : sans borne du corps entier (taille quelconque) ;
            // le fil s'arrête au bloc suivant quand l'appelant n'attend plus, ou au délai de
            // lecture.
            body_limit: match method {
                Method::Stream { .. } => None,
                _ => Some(
                    self.cfg.read_timeout
                        + Duration::from_secs(
                            match method {
                                Method::GetOrWhole { whole_cap, .. } => whole_cap.max(max_bytes),
                                _ => max_bytes,
                            } / MIN_BODY_RATE
                                + 1,
                        ),
                ),
            },
            progress: Arc::new(AtomicU64::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            sink: matches!(method, Method::Stream { .. }).then(|| tx.clone()),
        };
        let progress = Arc::clone(&job.progress);
        let stop = Arc::clone(&job.stop);
        std::thread::Builder::new()
            .name("ma-net-http".into())
            .spawn(move || {
                let _ = tx.send(Msg::Done(job.run()));
            })
            .map_err(|e| Failure::new(NetErrorKind::Protocol, e.to_string(), false))?;
        let first_limit = self.cfg.connect_timeout + self.cfg.read_timeout + SLACK;
        let mut seen = 0u64;
        let mut since = Instant::now();
        loop {
            let handled = match rx.recv_timeout(SLICE) {
                Ok(Msg::Done(r)) => return r,
                Ok(Msg::Head(meta, status, start)) => stream
                    .as_deref_mut()
                    .map_or(Ok(()), |s| s.head(&meta, status, start)),
                Ok(Msg::Block(b)) => stream.as_deref_mut().map_or(Ok(()), |s| s.block(&b)),
                Err(RecvTimeoutError::Timeout) => Ok(()),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Failure::new(
                        NetErrorKind::Protocol,
                        "fil de la requête interrompu",
                        false,
                    ));
                }
            };
            if let Err(f) = handled {
                stop.store(true, Ordering::SeqCst);
                return Err(f);
            }
            if cancel.load(Ordering::SeqCst) {
                stop.store(true, Ordering::SeqCst);
                return Err(cancelled());
            }
            let p = progress.load(Ordering::SeqCst);
            if p != seen {
                seen = p;
                since = Instant::now();
            }
            let limit = if p == 0 {
                first_limit
            } else {
                self.cfg.read_timeout + SLACK
            };
            if since.elapsed() > limit {
                stop.store(true, Ordering::SeqCst);
                return Err(Failure::new(
                    NetErrorKind::Timeout,
                    format!("aucune donnée depuis {} ms", limit.as_millis()),
                    false,
                ));
            }
        }
    }
}

/// Une cible absolue perd les identifiants de l'URL (`Url::join` ne les garde que pour une cible
/// relative) : ceux de `cur` sont recopiés dans `next`, vers la **même origine** seulement (schéma,
/// hôte, port), et jamais à la place de ceux que la redirection donne.
fn keep_credentials(cur: &Url, next: &mut Url) {
    let bare = next.username().is_empty() && next.password().is_none();
    if bare && cur.origin() == next.origin() {
        // Échec impossible : une URL `http(s)` a un hôte.
        let _ = next.set_username(cur.username());
        let _ = next.set_password(cur.password());
    }
}

/// Reprise d'un téléchargement (`Method::Stream`) : à la suite de ce qui est écrit.
fn resume_from(method: Method, stream: Option<&Stream<'_>>) -> Method {
    match (method, stream) {
        (Method::Stream { .. }, Some(s)) => Method::Stream {
            from: (s.written > 0).then_some(s.written),
        },
        (m, _) => m,
    }
}

fn cancelled() -> Failure {
    Failure::new(NetErrorKind::Cancelled, String::new(), false)
}

/// Attend `d` par tranches ; `false` si `cancel` est levé entre-temps.
fn pause_unless_cancelled(d: Duration, cancel: &AtomicBool) -> bool {
    let end = Instant::now() + d;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        let now = Instant::now();
        if now >= end {
            return true;
        }
        std::thread::sleep(SLICE.min(end - now));
    }
}

fn read_ca_file(path: &std::path::Path) -> Result<Vec<Certificate<'static>>, NetError> {
    let err = |detail: String| NetError {
        kind: NetErrorKind::Certificate,
        url: path.display().to_string(),
        detail,
        write: None,
    };
    let pem = std::fs::read(path).map_err(|e| err(e.to_string()))?;
    let mut certs = Vec::new();
    for item in ureq::tls::parse_pem(&pem) {
        match item {
            Ok(PemItem::Certificate(c)) => certs.push(c),
            Ok(_) => {}
            Err(e) => return Err(err(e.to_string())),
        }
    }
    if certs.is_empty() {
        return Err(err("aucun certificat PEM".into()));
    }
    Ok(certs)
}

fn agent(cfg: &HttpConfig, roots: &Arc<Vec<Certificate<'static>>>, lax: bool) -> Agent {
    // Fournisseur `ring` passé explicitement (décision du plan M8a) : rustls 0.23.48 le marque
    // obsolète, faute d'algorithmes post-quantiques.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(provider)
        .root_certs(RootCerts::Specific(Arc::clone(roots)))
        .disable_verification(lax)
        .build();
    Agent::config_builder()
        .http_status_as_error(false)
        // Redirections suivies par `HttpClient::call`, saut par saut.
        .max_redirects(0)
        .user_agent(USER_AGENT)
        .timeout_connect(Some(cfg.connect_timeout))
        .timeout_send_request(Some(cfg.read_timeout))
        .timeout_recv_response(Some(cfg.read_timeout))
        // Chaque lecture de socket : un fil bloqué se termine au plus `read_timeout` après le
        // dernier octet reçu, même abandonné par l'appelant.
        .timeout_per_read(Some(cfg.read_timeout))
        .tls_config(tls)
        .build()
        .into()
}

/// Issue d'un essai réussi.
// Une valeur par requête, rendue aussitôt : la différence de taille est sans effet.
#[allow(clippy::large_enum_variant)]
enum Outcome {
    /// En-têtes, corps, et vrai si le corps est la ressource entière en réponse à une plage
    /// (`Method::GetOrWhole`).
    Done(HttpMeta, Vec<u8>, bool),
    /// Réponse 3xx : cible (`Location`, éventuellement relative).
    Redirect(String),
}

/// Un essai, exécuté sur le fil auxiliaire.
struct Job {
    agent: Agent,
    method: Method,
    url: Url,
    range: Option<Range<u64>>,
    max_bytes: u64,
    /// Borne du corps entier (`ureq`) ; aucune pour `Method::Stream`.
    body_limit: Option<Duration>,
    /// Compteur de progression (en-têtes reçus, puis chaque bloc du corps).
    progress: Arc<AtomicU64>,
    /// Levé par l'appelant qui n'attend plus : le fil s'arrête au bloc suivant.
    stop: Arc<AtomicBool>,
    /// `Method::Stream` : en-têtes et blocs passés à l'appelant.
    sink: Option<SyncSender<Msg>>,
}

fn header(resp: &ureq::http::Response<ureq::Body>, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// En-têtes utiles de `resp`, reçue de `url` ; `len` : son `Content-Length`.
fn meta_of(
    resp: &ureq::http::Response<ureq::Body>,
    status: u16,
    len: Option<u64>,
    url: &Url,
) -> HttpMeta {
    let total = (status == 206)
        .then(|| header(resp, "content-range"))
        .flatten()
        .and_then(|v| v.rsplit_once('/')?.1.trim().parse::<u64>().ok());
    HttpMeta {
        len,
        accept_ranges: header(resp, "accept-ranges")
            .is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case("bytes"))),
        etag: header(resp, "etag"),
        last_modified: header(resp, "last-modified"),
        // Posée par `HttpClient::call`, qui suit les redirections.
        final_url: url.clone(),
        total,
        content_disposition: header(resp, "content-disposition"),
        until_close: len.is_none() && header(resp, "transfer-encoding").is_none(),
    }
}

impl Job {
    fn run(self) -> Result<Outcome, Failure> {
        let url = self.url.as_str();
        let builder = match self.method {
            Method::Head => self.agent.head(url),
            Method::Get | Method::GetOrWhole { .. } | Method::GetIf(_) | Method::Stream { .. } => {
                self.agent.get(url)
            }
        };
        let builder = match (&self.range, self.method) {
            (Some(r), _) => builder.header(
                "Range",
                format!("bytes={}-{}", r.start, r.end.saturating_sub(1)),
            ),
            (None, Method::Stream { from: Some(a) }) => {
                builder.header("Range", format!("bytes={a}-"))
            }
            (None, _) => builder,
        };
        let resp = builder
            .config()
            .timeout_recv_body(self.body_limit)
            .build()
            .call()
            .map_err(|e| map_ureq(&e))?;
        self.progress.fetch_add(1, Ordering::SeqCst);
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            return match header(&resp, "location") {
                Some(l) if !l.trim().is_empty() => Ok(Outcome::Redirect(l.trim().to_string())),
                _ => Err(Failure::new(
                    NetErrorKind::Protocol,
                    format!("redirection {status} sans Location lisible"),
                    false,
                )),
            };
        }
        if !(200..300).contains(&status) {
            return Err(Failure::new(
                NetErrorKind::Status(status),
                resp.status().canonical_reason().unwrap_or_default(),
                status >= 500,
            ));
        }
        let len = header(&resp, "content-length").and_then(|v| v.trim().parse::<u64>().ok());
        let meta = meta_of(&resp, status, len, &self.url);
        if matches!(self.method, Method::Head) {
            return Ok(Outcome::Done(meta, Vec::new(), false));
        }
        if let Some(sink) = &self.sink {
            let start = header(&resp, "content-range").and_then(|v| {
                let v = v.trim().strip_prefix("bytes")?.trim_start();
                v.split('-').next()?.trim().parse::<u64>().ok()
            });
            if sink.send(Msg::Head(meta.clone(), status, start)).is_err() {
                return Err(cancelled());
            }
            let reader = resp.into_body().into_with_config().limit(u64::MAX).reader();
            self.stream_body(reader, sink, len)?;
            return Ok(Outcome::Done(meta, Vec::new(), false));
        }
        if let Method::GetIf(want) = self.method {
            if let Some(r) = self.range.as_ref().filter(|_| status != 200) {
                check_partial(&resp, status, r)?;
            }
            // Longueur entière annoncée : `Content-Range`, ou `Content-Length` sans plage.
            let full = if status == 200 { len } else { meta.total };
            let reader = resp.into_body().into_with_config().limit(u64::MAX).reader();
            let (out, whole) = self.read_judged(reader, full, want)?;
            return Ok(Outcome::Done(meta, out, whole));
        }
        let mut max_bytes = self.max_bytes;
        let mut whole = false;
        // Corps coupé au plafond plutôt que refusé (tête d'une ressource servie sans plage).
        let mut cut = false;
        if let Some(r) = &self.range {
            match self.method {
                // Serveur qui ignore `Range` : ressource entière, sous son propre plafond.
                Method::GetOrWhole { whole_cap, prefix } if status == 200 => {
                    max_bytes = whole_cap;
                    whole = true;
                    cut = prefix;
                }
                _ => check_partial(&resp, status, r)?,
            }
        }
        if let Some(n) = len
            && n > max_bytes
            && !cut
        {
            return Err(too_large(max_bytes));
        }
        let reader = resp.into_body().into_with_config().limit(u64::MAX).reader();
        let out = self.read_body(reader, len, max_bytes, cut)?;
        Ok(Outcome::Done(meta, out, whole))
    }

    /// Corps de la réponse passé bloc par bloc à l'appelant (`Method::Stream`) ; un corps plus
    /// court que `len` (`Content-Length`) est une erreur de protocole, reprenable.
    fn stream_body(
        &self,
        mut reader: impl Read,
        sink: &SyncSender<Msg>,
        len: Option<u64>,
    ) -> Result<(), Failure> {
        let mut buf = vec![0u8; CHUNK];
        let mut got = 0u64;
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(cancelled());
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(map_io(&e)),
            };
            got += n as u64;
            self.progress.fetch_add(1, Ordering::SeqCst);
            if sink.send(Msg::Block(buf[..n].to_vec())).is_err() {
                return Err(cancelled());
            }
        }
        if let Some(n) = len
            && got < n
        {
            return Err(Failure::new(
                NetErrorKind::Protocol,
                format!("corps tronqué : {got} octets sur {n}"),
                true,
            ));
        }
        Ok(())
    }

    /// Corps jugé par `want` au fil de l'eau ([`HttpClient::get_if`]) ; vrai s'il est entier.
    /// `full` : longueur entière annoncée.
    fn read_judged(
        &self,
        mut reader: impl Read,
        full: Option<u64>,
        want: Want,
    ) -> Result<(Vec<u8>, bool), Failure> {
        let max = self.max_bytes;
        let mut out = Vec::new();
        let mut buf = vec![0u8; CHUNK];
        let mut wanted = None;
        let mut judge_at = 64;
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(cancelled());
            }
            let n = match reader.read(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(map_io(&e)),
            };
            out.extend_from_slice(&buf[..n]);
            self.progress.fetch_add(1, Ordering::SeqCst);
            let over = out.len() as u64 > max;
            if wanted.is_none() && (n == 0 || over || out.len() >= judge_at) {
                wanted = want(&out);
                judge_at = out.len().saturating_mul(2);
            }
            if wanted == Some(false) {
                return Ok((out, false));
            }
            if over || (wanted == Some(true) && full.is_some_and(|f| f > max)) {
                return Err(too_large(max));
            }
            if n == 0 {
                break;
            }
        }
        if let Some(f) = full
            && (out.len() as u64) < f
        {
            return Err(Failure::new(
                NetErrorKind::Protocol,
                format!("corps tronqué : {} octets sur {f}", out.len()),
                true,
            ));
        }
        Ok((out, true))
    }

    /// Corps de la réponse, au plus `max_bytes` octets : au-delà, `TooLarge`, ou corps coupé à
    /// `max_bytes` si `cut` (tête d'une ressource ; la suite n'est pas attendue). Un corps plus
    /// court que `len` (`Content-Length`) est une erreur de protocole.
    fn read_body(
        &self,
        mut reader: impl Read,
        len: Option<u64>,
        max_bytes: u64,
        cut: bool,
    ) -> Result<Vec<u8>, Failure> {
        // `Content-Length` vient du serveur : réservation initiale bornée, le tampon grandit
        // au fil des octets reçus.
        let cap = usize::try_from(len.unwrap_or(0).min(max_bytes).min(CHUNK as u64)).unwrap_or(0);
        let mut out = Vec::with_capacity(cap);
        let mut buf = vec![0u8; CHUNK];
        loop {
            if self.stop.load(Ordering::SeqCst) {
                return Err(cancelled());
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(map_io(&e)),
            };
            if out.len() as u64 + n as u64 > max_bytes {
                if !cut {
                    return Err(too_large(max_bytes));
                }
                // Tête lue : la suite n'est pas attendue (connexion abandonnée).
                let room = usize::try_from(max_bytes - out.len() as u64).unwrap_or(n);
                out.extend_from_slice(&buf[..room.min(n)]);
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n]);
            self.progress.fetch_add(1, Ordering::SeqCst);
        }
        if let Some(n) = len
            && (out.len() as u64) < n
        {
            return Err(Failure::new(
                NetErrorKind::Protocol,
                format!("corps tronqué : {} octets sur {n}", out.len()),
                true,
            ));
        }
        Ok(out)
    }
}

fn too_large(max: u64) -> Failure {
    Failure::new(NetErrorKind::TooLarge, max.to_string(), false)
}

/// Une plage demandée attend `206` et un `Content-Range` qui commence au bon octet.
fn check_partial(
    resp: &ureq::http::Response<ureq::Body>,
    status: u16,
    r: &Range<u64>,
) -> Result<(), Failure> {
    if status != 206 {
        return Err(Failure::new(
            NetErrorKind::Protocol,
            format!("statut {status} à une requête Range"),
            false,
        ));
    }
    let start = header(resp, "content-range").and_then(|v| {
        let v = v.trim().strip_prefix("bytes")?.trim_start();
        v.split('-').next()?.trim().parse::<u64>().ok()
    });
    if start != Some(r.start) {
        return Err(Failure::new(
            NetErrorKind::Protocol,
            format!("Content-Range ne commence pas à l'octet {}", r.start),
            false,
        ));
    }
    Ok(())
}

fn map_ureq(e: &ureq::Error) -> Failure {
    use NetErrorKind as K;
    use ureq::Error as E;
    // Texte de `ureq` : peut citer l'URL (`BadUri`), montré tel quel.
    let d = e.to_string();
    match e {
        E::StatusCode(c) => Failure::new(K::Status(*c), d, *c >= 500),
        E::Timeout(_) => Failure::new(K::Timeout, d, false),
        E::HostNotFound | E::ConnectionFailed => Failure::new(K::Unreachable, d, true),
        E::Io(io) => map_io(io),
        E::Rustls(r) => map_rustls(r, d),
        E::BodyExceedsLimit(n) => too_large(*n),
        E::Protocol(_) | E::BodyStalled => Failure::new(K::Protocol, d, true),
        // Boucle de redirections (`TooManyRedirects`, `RedirectFailed`), URL ou en-tête
        // invalides : rejouer n'y changerait rien.
        _ => Failure::new(K::Protocol, d, false),
    }
}

fn map_rustls(r: &rustls::Error, d: String) -> Failure {
    match r {
        rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented => {
            Failure::new(NetErrorKind::Certificate, d, false)
        }
        _ => Failure::new(NetErrorKind::Protocol, d, false),
    }
}

fn map_io(e: &std::io::Error) -> Failure {
    use NetErrorKind as K;
    use std::io::ErrorKind as I;
    if let Some(inner) = e.get_ref() {
        if let Some(u) = inner.downcast_ref::<ureq::Error>() {
            return map_ureq(u);
        }
        if let Some(r) = inner.downcast_ref::<rustls::Error>() {
            return map_rustls(r, e.to_string());
        }
    }
    let d = e.to_string();
    match e.kind() {
        I::ConnectionRefused | I::HostUnreachable | I::NetworkUnreachable | I::AddrNotAvailable => {
            Failure::new(K::Unreachable, d, true)
        }
        I::TimedOut | I::WouldBlock => Failure::new(K::Timeout, d, false),
        _ => Failure::new(K::Protocol, d, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Revue N4 (Ruling 38 de M8c) : le genre d'une écriture locale impossible est un champ
    /// typé, et non lu dans le texte du détail.
    #[ma_trace::covers("NET.DL.02")]
    #[test]
    fn local_write_is_typed() {
        use std::io::ErrorKind as K;
        let url = Url::parse("http://h.test/a.ts").unwrap();
        let e = HttpClient::error(
            &url,
            write_failure(&std::io::Error::from(K::PermissionDenied)),
        );
        assert_eq!(e.kind, NetErrorKind::Protocol);
        assert_eq!(e.write, Some(K::PermissionDenied));
        assert_eq!(e.local_write(), Some(K::PermissionDenied));
        // Le texte du détail ne décide plus : sans le champ, pas d'écriture locale.
        let forged = NetError {
            kind: NetErrorKind::Protocol,
            url: url.to_string(),
            detail: format!("{WRITE}PermissionDenied (x)"),
            write: None,
        };
        assert!(forged.detail.starts_with("écriture locale : "));
        assert_eq!(forged.local_write(), None);
        // Disque plein : `TooLarge`, jamais une écriture locale.
        let full = HttpClient::error(&url, write_failure(&std::io::Error::from(K::StorageFull)));
        assert!(full.is_disk_full());
        assert_eq!(full.write, None);
        assert_eq!(full.local_write(), None);
    }
}
