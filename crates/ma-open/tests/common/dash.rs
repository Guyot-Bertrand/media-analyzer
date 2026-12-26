//! MPD d'une fixture servi par le serveur de test local : ouverture, contrôle de fond à l'heure
//! donnée, Representation analysée jusqu'au bout. Aucune requête ne sort de la machine.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::Message;
use ma_dash::{DateTime, parse_datetime};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    ControlEvent, ControlOptions, DashClock, DashControl, DashIndexes, NetResolver, OttManifest,
    VariantRef, open_dash_manifest,
};
use ma_open::{FsResolver, Location, MediaFile, Registry, Resolver, VariantInput};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::http::TestServer;

struct At(DateTime);

impl DashClock for At {
    fn now(&self) -> DateTime {
        self.0
    }
}

pub struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    pub server: TestServer,
    #[allow(dead_code)]
    pub dir: tempfile::TempDir,
    ws: Arc<Workspace>,
    pub cancel: Arc<AtomicBool>,
    resolver: Arc<dyn Resolver>,
    indexes: Arc<DashIndexes>,
}

/// `dir` (MPD : `manifest.mpd`) servi en HTTP.
pub fn env_at(dir: tempfile::TempDir) -> Env {
    let server = TestServer::start(dir.path().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        Arc::new(HttpClient::new(HttpConfig::default()).unwrap()),
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    Env {
        server,
        dir,
        ws: Arc::new(Workspace::temporary().unwrap()),
        cancel,
        resolver,
        indexes: Arc::default(),
    }
}

impl Env {
    pub fn manifest(&self) -> Arc<OttManifest> {
        open_dash_manifest(
            &Location::Url(self.server.url("/manifest.mpd")),
            &self.resolver,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    /// Messages du contrôle de fond à l'heure `now`, que la session garde pour ses ouvertures.
    #[allow(dead_code)]
    pub fn control(&self, m: &OttManifest, now: &str) -> Vec<Message> {
        let mut events = Vec::new();
        DashControl::run_at(
            m,
            &ControlOptions::default(),
            &self.indexes,
            &self.resolver,
            &AtomicBool::new(false),
            &At(parse_datetime(now).unwrap()),
            &mut |e| events.push(e),
        );
        assert!(matches!(events.last(), Some(ControlEvent::Progress(p)) if *p >= 1.0));
        let messages = events.into_iter().filter_map(|e| match e {
            ControlEvent::Message(m) => Some(m),
            _ => None,
        });
        messages.collect()
    }

    /// `which` ouvert, indexation lancée.
    pub fn open(&self, m: &Arc<OttManifest>, which: VariantRef) -> Box<dyn MediaFile> {
        let input = VariantInput {
            resolver: Arc::clone(&self.resolver),
            cache: self.ws.create_seg_cache().unwrap(),
            cancel: Arc::clone(&self.cancel),
            workspace: Arc::clone(&self.ws),
            reconstructed: None,
            dash_indexes: Some(Arc::clone(&self.indexes)),
        };
        let store = self.ws.create_store(StoreOptions::default()).unwrap();
        Registry::mvp()
            .open_variant(m, which, input, store)
            .unwrap()
    }

    /// Variante `n` indexée jusqu'au bout.
    pub fn indexed(&self, m: &Arc<OttManifest>, n: u32) -> Box<dyn MediaFile> {
        let v = self.open(m, VariantRef::Variant(n));
        wait_end(&*v).unwrap();
        v
    }
}

/// Fin de l'indexation (au plus 60 s).
pub fn wait_end(m: &dyn MediaFile) -> Result<(), ma_open::OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "indexation sans fin"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Messages de la base de `m`.
pub fn stored(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}
