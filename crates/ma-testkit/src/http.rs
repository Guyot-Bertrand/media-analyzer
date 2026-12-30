//! Serveur HTTP/1.1 local des tests réseau (feature `http`) : fichiers d'un dossier, lectures
//! `Range`, `HEAD`, et fautes injectables par chemin ([`Fault`]). HTTPS avec un certificat
//! généré à la volée (autorité de test et certificat de serveur pour `127.0.0.1` et `localhost`).
//!
//! Le serveur écoute sur un port éphémère de `127.0.0.1`, un fil par connexion. Il s'arrête dans
//! `Drop`, en un temps borné : chaque fil observe l'arrêt par tranches d'au plus 50 ms, une
//! écriture bloquée abandonne au bout d'une seconde. Aucun fil ne survit au [`TestServer`].

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use url::Url;

/// Tranche d'attente des fils du serveur (observation de l'arrêt).
const SLICE: Duration = Duration::from_millis(50);
/// Plus longue attente d'une faute `Stall` (le serveur s'arrête avant, en général).
const STALL_MAX: Duration = Duration::from_secs(60);
/// Taille maximale d'un en-tête de requête.
const HEAD_MAX: usize = 64 << 10;

/// Faute injectée sur un chemin ([`TestServer::fault`]). Plusieurs fautes se cumulent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Réponse 404, même si le fichier existe.
    NotFound,
    /// Réponse de ce statut, sans corps, à chaque requête.
    Status(u16),
    /// Réponse de ce statut, sans corps, à la 1re requête seulement (reprise après un 5xx).
    StatusOnce(u16),
    /// Aucune réponse : la connexion reste ouverte jusqu'à l'arrêt du serveur.
    Stall,
    /// Aucune réponse tant que la faute reste posée sur le chemin : la requête est servie (avec
    /// les fautes alors posées) dès que [`TestServer::clear_faults`] la retire. Retient un
    /// travail de fond sans dépendre d'un délai (au plus `STALL_MAX`, puis connexion fermée).
    Hold,
    /// En-têtes et n octets de corps, puis plus rien jusqu'à l'arrêt du serveur (serveur figé
    /// pendant un téléchargement).
    StallAfter(usize),
    /// Chaque réponse annonce sa longueur entière mais la connexion est coupée après n octets
    /// de corps.
    CutAfter(usize),
    /// Comme `CutAfter`, pour la 1re réponse `GET` seulement.
    CutOnce(usize),
    /// Pas de lecture partielle : `Range` ignoré, ni `Accept-Ranges` ni `206`.
    NoRange,
    /// `Range` servi (`206`) sans être annoncé : aucun `Accept-Ranges` (serveur qui lit les
    /// plages sans le dire).
    NoAcceptRanges,
    /// Comme `NoAcceptRanges`, et la longueur entière tue dans `Content-Range`
    /// (`bytes a-b/*`).
    NoTotal,
    /// `HEAD` refusé (`405`).
    NoHead,
    /// Pas de `Content-Length` : le corps se termine à la fermeture de la connexion.
    NoLength,
    /// Ni `ETag` ni `Last-Modified` : rien ne dit qu'une ressource a changé.
    NoValidators,
    /// Délai avant chaque réponse.
    Latency(Duration),
    /// Débit du corps bridé, en octets par seconde (mesure `PERF.OTT.SEEK.01`).
    Rate(u64),
    /// Redirection `302` vers ce chemin ou cette URL.
    Redirect(String),
    /// La faute donnée, pour les seules requêtes `GET` (`HEAD` servi normalement) : ressource
    /// dimensionnée par `HEAD` puis perdue, ou figée, à la lecture.
    OnGet(Box<Fault>),
    /// La faute donnée, pour les seules requêtes `GET` sans `Range` : le corps entier, pas le sondage
    /// de sa tête.
    OnWhole(Box<Fault>),
    /// La faute donnée, pour les seules requêtes `HEAD` (`GET` servi normalement) : sondage figé
    /// ou refusé d'une ressource lisible.
    OnHead(Box<Fault>),
}

/// Une requête reçue : méthode, chemin (sans requête), en-tête `Range`.
type Logged = (String, String, Option<String>);

struct State {
    root: PathBuf,
    faults: Mutex<HashMap<String, Vec<Fault>>>,
    log: Mutex<Vec<Logged>>,
    agents: Mutex<Vec<Option<String>>>,
    /// En-tête `Authorization` de chaque requête.
    auths: Mutex<Vec<Option<String>>>,
    /// Requêtes en cours de réponse, et leur plus grand nombre simultané.
    in_flight: AtomicUsize,
    max_in_flight: AtomicUsize,
    shutdown: AtomicBool,
    conns: Mutex<Vec<JoinHandle<()>>>,
    tls: Option<Arc<rustls::ServerConfig>>,
}

/// Serveur HTTP(S) de test. Voir le module.
pub struct TestServer {
    addr: SocketAddr,
    state: Arc<State>,
    accept: Option<JoinHandle<()>>,
    /// Dossier temporaire propre au serveur (PEM de l'autorité de test, HTTPS), supprimé à
    /// l'arrêt.
    ca_dir: Option<tempfile::TempDir>,
}

impl TestServer {
    /// Serveur HTTP sur `root`.
    ///
    /// # Panics
    /// Si aucun port local n'est disponible.
    #[must_use]
    pub fn start(root: PathBuf) -> TestServer {
        TestServer::spawn(root, None, None)
    }

    /// Serveur HTTPS sur `root`, certificat signé par une autorité de test générée ; rend aussi
    /// le chemin du PEM de cette autorité (supprimé à l'arrêt du serveur).
    ///
    /// # Panics
    /// Si la génération du certificat échoue ou si aucun port local n'est disponible.
    #[must_use]
    pub fn start_tls(root: PathBuf) -> (TestServer, PathBuf) {
        let (config, ca_pem) = tls_config();
        // Dossier au nom imprévisible, créé pour ce serveur seul.
        let dir = tempfile::Builder::new()
            .prefix("ma-test-http-")
            .tempdir()
            .expect("dossier temporaire du serveur de test");
        let ca_file = dir.path().join("ca.pem");
        std::fs::write(&ca_file, ca_pem).expect("écriture du PEM de l'autorité de test");
        let server = TestServer::spawn(root, Some(Arc::new(config)), Some(dir));
        (server, ca_file)
    }

    fn spawn(
        root: PathBuf,
        tls: Option<Arc<rustls::ServerConfig>>,
        ca_dir: Option<tempfile::TempDir>,
    ) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("port local");
        listener
            .set_nonblocking(true)
            .expect("écoute non bloquante");
        let addr = listener.local_addr().expect("adresse locale");
        let state = Arc::new(State {
            root,
            faults: Mutex::new(HashMap::new()),
            log: Mutex::new(Vec::new()),
            agents: Mutex::new(Vec::new()),
            auths: Mutex::new(Vec::new()),
            in_flight: AtomicUsize::new(0),
            max_in_flight: AtomicUsize::new(0),
            shutdown: AtomicBool::new(false),
            conns: Mutex::new(Vec::new()),
            tls,
        });
        let st = Arc::clone(&state);
        let accept = std::thread::Builder::new()
            .name("test-http-accept".into())
            .spawn(move || accept_loop(&listener, &st))
            .expect("fil d'écoute");
        TestServer {
            addr,
            state,
            accept: Some(accept),
            ca_dir,
        }
    }

    /// Port d'écoute.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// URL de `path` sur ce serveur (`http` ou `https`).
    ///
    /// # Panics
    /// Si `path` ne forme pas une URL.
    #[must_use]
    pub fn url(&self, path: &str) -> Url {
        let scheme = if self.state.tls.is_some() {
            "https"
        } else {
            "http"
        };
        let path = path.trim_start_matches('/');
        Url::parse(&format!("{scheme}://127.0.0.1:{}/{path}", self.addr.port())).expect("URL")
    }

    /// Ajoute une faute sur `path` (chemin absolu, sans requête) ; sur `*`, la faute vaut pour
    /// toutes les requêtes (latence d'un réseau, mesures).
    ///
    /// # Panics
    /// Si un verrou est empoisonné.
    pub fn fault(&self, path: &str, f: Fault) {
        self.state
            .faults
            .lock()
            .unwrap()
            .entry(norm_path(path))
            .or_default()
            .push(f);
    }

    /// Retire les fautes de `path`.
    ///
    /// # Panics
    /// Si un verrou est empoisonné.
    pub fn clear_faults(&self, path: &str) {
        self.state.faults.lock().unwrap().remove(&norm_path(path));
    }

    /// Requêtes reçues, dans l'ordre : méthode, chemin, en-tête `Range`.
    ///
    /// # Panics
    /// Si un verrou est empoisonné.
    #[must_use]
    pub fn requests(&self) -> Vec<(String, String, Option<String>)> {
        self.state.log.lock().unwrap().clone()
    }

    /// En-tête `User-Agent` de chaque requête reçue, dans l'ordre.
    ///
    /// # Panics
    /// Si un verrou est empoisonné.
    #[must_use]
    pub fn user_agents(&self) -> Vec<Option<String>> {
        self.state.agents.lock().unwrap().clone()
    }

    /// En-tête `Authorization` de chaque requête reçue, dans l'ordre.
    ///
    /// # Panics
    /// Si un verrou est empoisonné.
    #[must_use]
    pub fn authorizations(&self) -> Vec<Option<String>> {
        self.state.auths.lock().unwrap().clone()
    }

    /// Plus grand nombre de requêtes servies en même temps (de la réception de l'en-tête à la
    /// fin de la réponse, toutes connexions confondues) depuis le démarrage.
    #[must_use]
    pub fn max_in_flight(&self) -> usize {
        self.state.max_in_flight.load(Ordering::SeqCst)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.state.shutdown.store(true, Ordering::SeqCst);
        if let Some(h) = self.accept.take() {
            let _ = h.join();
        }
        let conns = std::mem::take(&mut *self.state.conns.lock().unwrap());
        for h in conns {
            let _ = h.join();
        }
        if let Some(d) = self.ca_dir.take() {
            let _ = d.close();
        }
    }
}

fn norm_path(path: &str) -> String {
    format!("/{}", path.trim_start_matches('/'))
}

fn accept_loop(listener: &TcpListener, st: &Arc<State>) {
    while !st.shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                let st2 = Arc::clone(st);
                let h = std::thread::Builder::new()
                    .name("test-http-conn".into())
                    .spawn(move || serve_conn(stream, &st2));
                if let Ok(h) = h {
                    let mut conns = st.conns.lock().unwrap();
                    conns.retain(|h| !h.is_finished());
                    conns.push(h);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => std::thread::sleep(SLICE),
        }
    }
}

fn serve_conn(stream: TcpStream, st: &State) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(SLICE));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
    let _ = stream.set_nodelay(true);
    let tcp = stream.try_clone();
    match &st.tls {
        None => serve_requests(stream, st),
        Some(cfg) => {
            let Ok(conn) = rustls::ServerConnection::new(Arc::clone(cfg)) else {
                return;
            };
            serve_requests(rustls::StreamOwned::new(conn, stream), st);
        }
    }
    if let Ok(t) = tcp {
        let _ = t.shutdown(Shutdown::Both);
    }
}

/// Requête analysée.
struct Request {
    method: String,
    path: String,
    range: Option<String>,
    agent: Option<String>,
    auth: Option<String>,
    close: bool,
}

fn serve_requests<S: Read + Write>(mut s: S, st: &State) {
    let mut pending = Vec::new();
    loop {
        let Some(req) = read_request(&mut s, &mut pending, st) else {
            return;
        };
        st.log
            .lock()
            .unwrap()
            .push((req.method.clone(), req.path.clone(), req.range.clone()));
        st.agents.lock().unwrap().push(req.agent.clone());
        st.auths.lock().unwrap().push(req.auth.clone());
        let now = st.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        st.max_in_flight.fetch_max(now, Ordering::SeqCst);
        // `Ok(true)` : la connexion reste ouverte.
        let kept = respond(&mut s, &req, st);
        st.in_flight.fetch_sub(1, Ordering::SeqCst);
        match kept {
            Ok(true) if !req.close => {}
            _ => {
                let _ = s.flush();
                return;
            }
        }
    }
}

/// Lit une requête (en-tête seul : `GET` et `HEAD` n'ont pas de corps) ; `None` si la
/// connexion est fermée, illisible, ou si le serveur s'arrête.
fn read_request<S: Read>(s: &mut S, pending: &mut Vec<u8>, st: &State) -> Option<Request> {
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(p) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
        if pending.len() > HEAD_MAX || st.shutdown.load(Ordering::SeqCst) {
            return None;
        }
        match s.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => pending.extend_from_slice(&chunk[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(_) => return None,
        }
    };
    let head: Vec<u8> = pending.drain(..end).collect();
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let target = first.next()?;
    let path = target.split('?').next().unwrap_or("/").to_string();
    let mut req = Request {
        method,
        path,
        range: None,
        agent: None,
        auth: None,
        close: false,
    };
    for l in lines {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let v = v.trim().to_string();
        match k.trim().to_ascii_lowercase().as_str() {
            "range" => req.range = Some(v),
            "user-agent" => req.agent = Some(v),
            "authorization" => req.auth = Some(v),
            "connection" => req.close = v.eq_ignore_ascii_case("close"),
            _ => {}
        }
    }
    Some(req)
}

/// Fautes actives pour une requête ; les fautes « une fois » sont consommées.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
struct Active {
    not_found: bool,
    status: Option<u16>,
    stall: bool,
    hold: bool,
    cut: Option<usize>,
    stall_after: Option<usize>,
    no_range: bool,
    no_accept_ranges: bool,
    no_total: bool,
    no_head: bool,
    no_length: bool,
    no_validators: bool,
    latency: Option<Duration>,
    rate: Option<u64>,
    redirect: Option<String>,
}

/// Chemin des fautes qui valent pour toutes les requêtes ([`TestServer::fault`] sur `*`).
const ALL_PATHS: &str = "/*";

fn active_faults(st: &State, req: &Request) -> Active {
    let mut a = Active::default();
    let mut faults = st.faults.lock().unwrap();
    for key in [req.path.as_str(), ALL_PATHS] {
        if key == ALL_PATHS && req.path == ALL_PATHS {
            continue;
        }
        if let Some(list) = faults.get_mut(key) {
            apply_faults(&mut a, list, req);
        }
    }
    a
}

/// Ajoute à `a` les fautes de `list` ; les fautes « une fois » sont consommées.
fn apply_faults(a: &mut Active, list: &mut Vec<Fault>, req: &Request) {
    let mut consumed = Vec::new();
    for (i, f) in list.iter().enumerate() {
        let f = match f {
            Fault::OnGet(inner) if req.method == "GET" => &**inner,
            Fault::OnHead(inner) if req.method == "HEAD" => &**inner,
            Fault::OnWhole(inner) if req.method == "GET" && req.range.is_none() => &**inner,
            Fault::OnGet(_) | Fault::OnHead(_) | Fault::OnWhole(_) => continue,
            f => f,
        };
        match f {
            Fault::NotFound => a.not_found = true,
            Fault::Status(s) => a.status = Some(*s),
            Fault::StatusOnce(s) => {
                a.status = Some(*s);
                consumed.push(i);
            }
            Fault::Stall => a.stall = true,
            Fault::Hold => a.hold = true,
            Fault::StallAfter(n) => a.stall_after = Some(*n),
            Fault::CutAfter(n) => a.cut = Some(*n),
            Fault::CutOnce(n) => {
                if req.method == "GET" {
                    a.cut = Some(*n);
                    consumed.push(i);
                }
            }
            Fault::NoRange => a.no_range = true,
            Fault::NoAcceptRanges => a.no_accept_ranges = true,
            Fault::NoTotal => {
                a.no_accept_ranges = true;
                a.no_total = true;
            }
            Fault::NoHead => a.no_head = true,
            Fault::NoLength => a.no_length = true,
            Fault::NoValidators => a.no_validators = true,
            Fault::Latency(d) => a.latency = Some(*d),
            Fault::Rate(r) => a.rate = Some(*r),
            Fault::Redirect(to) => a.redirect = Some(to.clone()),
            // Imbriquée : sans effet.
            Fault::OnGet(_) | Fault::OnHead(_) | Fault::OnWhole(_) => {}
        }
    }
    for i in consumed.into_iter().rev() {
        list.remove(i);
    }
}

/// Attend `d` par tranches ; `false` si le serveur s'arrête entre-temps.
fn wait(st: &State, d: Duration) -> bool {
    let end = Instant::now() + d;
    loop {
        if st.shutdown.load(Ordering::SeqCst) {
            return false;
        }
        let now = Instant::now();
        if now >= end {
            return true;
        }
        std::thread::sleep(SLICE.min(end - now));
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        206 => "Partial Content",
        302 => "Found",
        404 => "Not Found",
        405 => "Method Not Allowed",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

/// Réponse sans corps ; la connexion reste ouverte.
fn empty<S: Write>(s: &mut S, status: u16, extra: &str) -> io::Result<bool> {
    write!(
        s,
        "HTTP/1.1 {status} {}\r\nContent-Length: 0\r\n{extra}\r\n",
        reason(status)
    )?;
    s.flush()?;
    Ok(true)
}

/// Chemin du fichier servi, sans sortir de la racine ; un dossier sert son `index.html` s'il en
/// a un (page d'index d'un serveur web), sinon 404.
fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let rel = Path::new(path.trim_start_matches('/'));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    let p = root.join(rel);
    if p.is_dir() {
        let index = p.join("index.html");
        return index.is_file().then_some(index);
    }
    p.is_file().then_some(p)
}

/// `bytes=a-b` ou `bytes=a-` ⇒ plage inclusive bornée à `len` ; `Some(Err)` si elle n'est pas
/// satisfaisable, `None` si l'en-tête est illisible (ignoré).
fn parse_range(v: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = v.strip_prefix("bytes=")?;
    let (a, b) = spec.split_once('-')?;
    let a: u64 = a.trim().parse().ok()?;
    if a >= len {
        return Some(Err(()));
    }
    let b = match b.trim() {
        "" => len - 1,
        b => b.parse::<u64>().ok()?.min(len - 1),
    };
    if b < a {
        return Some(Err(()));
    }
    Some(Ok((a, b)))
}

/// Répond à une requête ; `Ok(true)` si la connexion peut rester ouverte.
fn respond<S: Write>(s: &mut S, req: &Request, st: &State) -> io::Result<bool> {
    let mut f = active_faults(st, req);
    let since = Instant::now();
    while f.hold {
        if since.elapsed() >= STALL_MAX || !wait(st, SLICE) {
            return Ok(false);
        }
        f = active_faults(st, req);
    }
    if let Some(d) = f.latency
        && !wait(st, d)
    {
        return Ok(false);
    }
    if f.stall {
        let _ = wait(st, STALL_MAX);
        return Ok(false);
    }
    if let Some(to) = &f.redirect {
        return empty(s, 302, &format!("Location: {to}\r\n"));
    }
    if f.not_found {
        return empty(s, 404, "");
    }
    if let Some(status) = f.status {
        return empty(s, status, "");
    }
    let head = match req.method.as_str() {
        "GET" => false,
        "HEAD" if f.no_head => return empty(s, 405, "Allow: GET\r\n"),
        "HEAD" => true,
        _ => return empty(s, 405, "Allow: GET, HEAD\r\n"),
    };
    let Some(path) = resolve(&st.root, &req.path) else {
        return empty(s, 404, "");
    };
    let mut file = File::open(&path)?;
    let meta = file.metadata()?;
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let etag = format!("\"{len:x}-{mtime:x}\"");
    let range = if f.no_range {
        None
    } else {
        req.range.as_deref().and_then(|v| parse_range(v, len))
    };
    let (status, start, count, extra) = match range {
        Some(Err(())) => {
            return empty(s, 416, &format!("Content-Range: bytes */{len}\r\n"));
        }
        Some(Ok((a, b))) => (
            206,
            a,
            b - a + 1,
            if f.no_total {
                format!("Content-Range: bytes {a}-{b}/*\r\n")
            } else {
                format!("Content-Range: bytes {a}-{b}/{len}\r\n")
            },
        ),
        None => (200, 0, len, String::new()),
    };
    let ranges = if f.no_range || f.no_accept_ranges {
        ""
    } else {
        "Accept-Ranges: bytes\r\n"
    };
    let length = if f.no_length {
        "Connection: close\r\n".to_string()
    } else {
        format!("Content-Length: {count}\r\n")
    };
    let etag = if f.no_validators {
        String::new()
    } else {
        format!("ETag: {etag}\r\n")
    };
    write!(
        s,
        "HTTP/1.1 {status} {}\r\n{length}Content-Type: application/octet-stream\r\n{etag}{ranges}{extra}\r\n",
        reason(status)
    )?;
    if head {
        s.flush()?;
        return Ok(!f.no_length);
    }
    file.seek(SeekFrom::Start(start))?;
    let to_send = match f.cut.or(f.stall_after) {
        Some(n) => count.min(n as u64),
        None => count,
    };
    send_body(s, &mut file, to_send, f.rate, st)?;
    s.flush()?;
    if f.stall_after.is_some() {
        let _ = wait(st, STALL_MAX);
        return Ok(false);
    }
    Ok(to_send == count && !f.no_length)
}

fn send_body<S: Write>(
    s: &mut S,
    file: &mut File,
    count: u64,
    rate: Option<u64>,
    st: &State,
) -> io::Result<()> {
    let chunk: u64 = match rate {
        Some(r) => (r / 20).clamp(1, 64 << 10),
        None => 64 << 10,
    };
    let mut buf = vec![0u8; 64 << 10];
    let t0 = Instant::now();
    let mut sent = 0u64;
    while sent < count {
        if st.shutdown.load(Ordering::SeqCst) {
            return Err(io::Error::other("arrêt du serveur"));
        }
        let n = usize::try_from((count - sent).min(chunk)).unwrap_or(64 << 10);
        file.read_exact(&mut buf[..n])?;
        s.write_all(&buf[..n])?;
        sent += n as u64;
        if let Some(r) = rate {
            // Au débit `r`, `sent` octets ne partent pas avant `sent / r` secondes.
            #[allow(clippy::cast_precision_loss)]
            let due = Duration::from_secs_f64(sent as f64 / r.max(1) as f64);
            if let Some(ahead) = due.checked_sub(t0.elapsed()) {
                s.flush()?;
                if !wait(st, ahead) {
                    return Err(io::Error::other("arrêt du serveur"));
                }
            }
        }
    }
    Ok(())
}

/// Configuration TLS du serveur et PEM de l'autorité de test qui a signé son certificat.
fn tls_config() -> (rustls::ServerConfig, String) {
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
    let ca_key = KeyPair::generate().expect("clé de l'autorité de test");
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("paramètres");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "media-analyzer test CA");
    let ca_cert = ca_params.self_signed(&ca_key).expect("autorité de test");
    let issuer = Issuer::new(ca_params, ca_key);
    let leaf_key = KeyPair::generate().expect("clé du serveur");
    let mut leaf_params =
        CertificateParams::new(vec!["127.0.0.1".to_string(), "localhost".to_string()])
            .expect("paramètres");
    leaf_params
        .distinguished_name
        .push(DnType::CommonName, "127.0.0.1");
    let leaf = leaf_params
        .signed_by(&leaf_key, &issuer)
        .expect("certificat du serveur");
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(leaf_key.serialize_der().into());
    // Fournisseur `ring` (décision du plan M8a) : rustls 0.23.48 le marque obsolète, faute
    // d'algorithmes post-quantiques, sans effet sur un serveur de test local.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions TLS")
        .with_no_client_auth()
        .with_single_cert(vec![leaf.der().clone(), ca_cert.der().clone()], key)
        .expect("configuration TLS du serveur");
    (config, ca_cert.pem())
}

/// Faute écrite en ligne de commande (`test-http-server --fault <chemin>=<faute>`) : `404`,
/// `status:<n>`, `status-once:<n>`, `stall`, `hold`, `stall-after:<n>`, `cut:<n>`, `cut-once:<n>`,
/// `no-range`, `no-accept-ranges`, `no-head`, `no-length`, `no-validators`, `latency:<ms>`, `rate:<octets/s>`, `redirect:<cible>`,
/// `get:<faute>`, `head:<faute>` (la faute pour les seules requêtes `GET`, ou `HEAD`).
///
/// # Errors
/// Faute inconnue ou valeur illisible.
pub fn parse_fault(s: &str) -> Result<Fault, String> {
    let (name, arg) = s.split_once(':').unwrap_or((s, ""));
    let num = |a: &str| {
        a.parse::<u64>()
            .map_err(|_| format!("valeur illisible : {s}"))
    };
    let small = |a: &str| -> Result<u16, String> {
        u16::try_from(num(a)?).map_err(|_| format!("valeur hors bornes : {s}"))
    };
    let size = |a: &str| -> Result<usize, String> {
        usize::try_from(num(a)?).map_err(|_| format!("valeur hors bornes : {s}"))
    };
    Ok(match name {
        "404" | "not-found" => Fault::NotFound,
        "status" => Fault::Status(small(arg)?),
        "status-once" => Fault::StatusOnce(small(arg)?),
        "stall" => Fault::Stall,
        "hold" => Fault::Hold,
        "stall-after" => Fault::StallAfter(size(arg)?),
        "cut" => Fault::CutAfter(size(arg)?),
        "cut-once" => Fault::CutOnce(size(arg)?),
        "no-range" => Fault::NoRange,
        "no-accept-ranges" => Fault::NoAcceptRanges,
        "no-total" => Fault::NoTotal,
        "no-head" => Fault::NoHead,
        "no-length" => Fault::NoLength,
        "no-validators" => Fault::NoValidators,
        "latency" => Fault::Latency(Duration::from_millis(num(arg)?)),
        "rate" => Fault::Rate(num(arg)?),
        "redirect" if !arg.is_empty() => Fault::Redirect(arg.to_string()),
        "get" if !arg.is_empty() => Fault::OnGet(Box::new(parse_fault(arg)?)),
        "head" if !arg.is_empty() => Fault::OnHead(Box::new(parse_fault(arg)?)),
        _ => return Err(format!("faute inconnue : {s}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faults_parse() {
        assert_eq!(parse_fault("404").unwrap(), Fault::NotFound);
        assert_eq!(parse_fault("hold").unwrap(), Fault::Hold);
        assert_eq!(
            parse_fault("head:stall").unwrap(),
            Fault::OnHead(Box::new(Fault::Stall))
        );
        assert_eq!(
            parse_fault("no-accept-ranges").unwrap(),
            Fault::NoAcceptRanges
        );
        assert_eq!(parse_fault("no-total").unwrap(), Fault::NoTotal);
        assert_eq!(parse_fault("status:503").unwrap(), Fault::Status(503));
        assert_eq!(parse_fault("cut-once:1000").unwrap(), Fault::CutOnce(1000));
        assert_eq!(
            parse_fault("stall-after:10").unwrap(),
            Fault::StallAfter(10)
        );
        assert_eq!(
            parse_fault("latency:20").unwrap(),
            Fault::Latency(Duration::from_millis(20))
        );
        assert_eq!(
            parse_fault("redirect:/b.ts").unwrap(),
            Fault::Redirect("/b.ts".into())
        );
        assert_eq!(
            parse_fault("get:404").unwrap(),
            Fault::OnGet(Box::new(Fault::NotFound))
        );
        assert!(parse_fault("bogus").is_err());
        assert!(parse_fault("rate:x").is_err());
        assert!(parse_fault("status:70000").is_err());
    }

    #[test]
    fn ranges_parse() {
        assert_eq!(parse_range("bytes=10-19", 100), Some(Ok((10, 19))));
        assert_eq!(parse_range("bytes=90-", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=90-200", 100), Some(Ok((90, 99))));
        assert_eq!(parse_range("bytes=100-", 100), Some(Err(())));
        assert_eq!(parse_range("items=1-2", 100), None);
    }

    #[test]
    fn paths_stay_under_root() {
        let dir = std::env::temp_dir();
        assert!(resolve(&dir, "/../etc/passwd").is_none());
    }
}
