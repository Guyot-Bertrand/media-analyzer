//! État de manifeste partagé (H4 du pré-vol M8a) : un manifeste OTT ouvert, et ce que son
//! contrôle de fond (`ma_open::ott::ManifestControl`, Tâche 12) produit au fil de l'eau.
//!
//! - **Durée de vie** : créé à l'ouverture d'un manifeste (`open`, `open_url`), tenu par `Arc`
//!   par chaque session ouverte sur ce manifeste (le manifeste seul, puis les variantes
//!   successives : `analyze_variant`, `analyze_rendition`, `reconstruct`). Aucune playlist
//!   n'est relue au changement de variante (H3).
//! - **Contrôle** : lancé une fois par ouverture, sur un fil `ma-manifest` rattaché à cet état
//!   (pas à une base ni à une session). Son jeton (`control_cancel`) est levé à l'ouverture
//!   d'un autre contenu ou à la fermeture, jamais par un changement de variante : un contrôle
//!   en cours continue et alimente la nouvelle session. Annulé, il rend la main en moins de
//!   500 ms (`ManifestControl::run`, NET.CANCEL.01).
//! - **Messages** : constats de lecture du manifeste, puis messages du contrôle, gardés ici
//!   (`messages`) et recopiés dans la base de chaque session vivante (`sinks`), dans son
//!   analyse `RunKind::Manifest` : ceux déjà produits à son rattachement, puis les suivants.
//!   L'analyse est ouverte au rattachement, avant toute indexation (la cohérence des événements,
//!   écrite à la fin de l'indexation, y va donc aussi) ; une analyse `Manifest` déjà ouverte
//!   dans la base est reprise telle quelle (jamais remplacée : ses messages resteraient perdus).
//! - **Mémoire** : messages bornés par ceux du contrôle (plafonds de `ma-open`, par variante et
//!   en tout),
//!   alignement par séquence (une ligne par segment de la base), segments reconstitués par
//!   variante (`RECONSTRUCT_MAX` au plus chacun).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use ma_core::{Message, MessageSink, Param, Severity, Signal};
use ma_open::Resolver;
use ma_open::ott::{
    AlignmentTable, ControlEvent, ControlOptions, DashControl, Lacking, ManifestControl,
    OttManifest, Reconstructed, VariantRef,
};
use ma_store::{RunId, RunKind, RunStatus, Store};

use crate::ott_dash::DashState;

/// Messages du contrôle gardés avant d'être recopiés dans les bases (ou au plus tard après
/// [`DELIVER_EVERY`]).
const DELIVER_BATCH: usize = 64;
/// Délai au plus avant la recopie des messages en attente.
const DELIVER_EVERY: Duration = Duration::from_millis(100);

/// Issue du contrôle de fond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlEnd {
    /// Fini (progression 1).
    Complete,
    /// Annulé (autre contenu ouvert, fermeture).
    Cancelled,
    /// Arrêté sans conclure ni être annulé (aucun fil de sondage, jeton du résolveur levé).
    Aborted,
}

impl ControlEnd {
    fn status(self) -> RunStatus {
        match self {
            ControlEnd::Complete => RunStatus::Complete,
            ControlEnd::Cancelled => RunStatus::Cancelled,
            ControlEnd::Aborted => RunStatus::Failed,
        }
    }
}

/// Avancement du contrôle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ControlProgress {
    pub fraction: f32,
    pub end: Option<ControlEnd>,
}

/// Base d'une session vivante et son analyse `Manifest`.
struct Sink {
    store: Weak<Store>,
    run: RunId,
    /// Rang du premier message pas encore recopié dans cette base (numéro de livraison).
    sent: usize,
    /// Analyse close (fin du contrôle recopiée).
    ended: bool,
}

/// Ce que le verrou des messages protège : les messages, les bases qui les reçoivent et leur
/// rang de livraison. Les requêtes (`counts`, `messages`) ne prennent que ce verrou ; les
/// recopies dans les bases (files bornées, qui peuvent attendre) se font hors de lui, sous
/// `send` qui garde leur ordre.
struct Delivery {
    messages: Vec<Message>,
    sinks: Vec<Sink>,
    progress: ControlProgress,
}

/// Recopie à faire dans une base, préparée sous le verrou des messages.
struct Batch {
    store: Weak<Store>,
    run: RunId,
    messages: Vec<Message>,
    end: Option<RunStatus>,
}

/// État de manifeste partagé (voir le module).
pub(crate) struct ManifestState {
    pub manifest: Arc<OttManifest>,
    /// Partie DASH ; `None` pour une playlist HLS.
    pub dash: Option<DashState>,
    /// Relevé à la 1re demande.
    lacking: OnceLock<Lacking>,
    delivery: Mutex<Delivery>,
    /// Sérialise les recopies dans les bases (ordre des messages gardé, hors du verrou des
    /// messages).
    send: Mutex<()>,
    /// Fin de la 1re phase du contrôle (reconstitutions).
    phase1_done: AtomicBool,
    pub alignment: Mutex<AlignmentTable>,
    pub reconstructed: Mutex<HashMap<u32, Arc<Reconstructed>>>,
    /// Variantes dont la 1re phase du contrôle est réglée (reconstituées, ou sans rien à
    /// reconstituer).
    settled: Mutex<HashSet<u32>>,
    pub control_cancel: Arc<AtomicBool>,
    pub control_done: Signal,
    /// Tolérance de l'alignement des segments en vigueur au lancement du contrôle (ms ; 0 :
    /// automatique), celle de ses messages `hls-segment-misaligned`.
    pub control_tolerance_ms: f64,
    /// Client réseau du contrôle : ajouté aux clients de chaque session du manifeste (ses
    /// connexions non vérifiées y sont signalées, NET.TLS.02).
    pub control_client: Arc<ma_net::HttpClient>,
    /// Appelé à chaque avancée du contrôle et à sa fin (relevé TLS de la session courante du
    /// manifeste, indépendant de son indexation).
    tick: Mutex<Option<Tick>>,
}

/// Rappel d'avancée du contrôle.
pub(crate) type Tick = Arc<dyn Fn() + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Variante citée par un message (paramètre `variant`).
pub(crate) fn variant_of(m: &Message) -> Option<u32> {
    m.params.iter().find_map(|(k, v)| match (*k, v) {
        ("variant", Param::UInt(n)) => u32::try_from(*n).ok(),
        _ => None,
    })
}

/// Messages qui règlent la 1re phase du contrôle pour une variante.
const RECONSTRUCT_IDS: [&str; 3] = [
    "hls-reconstructed",
    "hls-reconstruct-no-pattern",
    "hls-reconstruct-byterange",
];

impl ManifestState {
    /// État du manifeste `manifest`, ses constats de lecture déjà gardés ; contrôle pas encore
    /// lancé ([`ManifestState::start_control`]).
    pub(crate) fn new(
        manifest: Arc<OttManifest>,
        tolerance_ms: f64,
        control_client: Arc<ma_net::HttpClient>,
        dash: Option<DashState>,
    ) -> Arc<ManifestState> {
        // DASH : table formée par les groupes que rend le contrôle.
        let alignment = match dash {
            Some(_) => AlignmentTable::default(),
            None => AlignmentTable::from_manifest(&manifest).unwrap_or_default(),
        };
        let state = Arc::new(ManifestState {
            dash,
            lacking: OnceLock::new(),
            delivery: Mutex::new(Delivery {
                messages: manifest.finding_messages(),
                sinks: Vec::new(),
                progress: ControlProgress {
                    fraction: 0.0,
                    end: None,
                },
            }),
            manifest,
            send: Mutex::new(()),
            phase1_done: AtomicBool::new(false),
            alignment: Mutex::new(alignment),
            reconstructed: Mutex::new(HashMap::new()),
            settled: Mutex::new(HashSet::new()),
            control_cancel: Arc::new(AtomicBool::new(false)),
            control_done: Signal::new(),
            control_tolerance_ms: tolerance_ms,
            control_client,
            tick: Mutex::new(None),
        });
        if let Some(d) = &state.dash {
            // Constats d'index : une fois par session, trouvés par l'ouverture d'une Representation
            // ou par le contrôle.
            let to = Arc::downgrade(&state);
            d.indexes.on_finding(Arc::new(move |m| {
                if let Some(s) = to.upgrade() {
                    s.push(vec![m]);
                }
            }));
        }
        state
    }

    /// Rappel d'avancée du contrôle (celui de la dernière session ouverte sur ce manifeste).
    pub(crate) fn set_tick(&self, tick: Tick) {
        *lock(&self.tick) = Some(tick);
    }

    /// Appelle le rappel d'avancée, hors de tout verrou de l'état.
    fn tick(&self) {
        let t = lock(&self.tick).clone();
        if let Some(t) = t {
            t();
        }
    }

    /// Lance le contrôle sur un fil `ma-manifest` (`resolver` : son jeton est
    /// [`ManifestState::control_cancel`]). DASH : la suite de la variante `first` est lue avant les
    /// autres. Fil impossible à créer : contrôle arrêté sans conclure.
    pub(crate) fn start_control(
        self: &Arc<Self>,
        resolver: Arc<dyn Resolver>,
        reconstruct: bool,
        first: Option<u32>,
    ) {
        let state = Arc::clone(self);
        let opts = ControlOptions {
            reconstruct_live: reconstruct,
            only: None,
            first,
            align_tolerance_ms: self.control_tolerance_ms,
        };
        let spawned = thread::Builder::new()
            .name("ma-manifest".into())
            .spawn(move || state.run_control(&opts, &resolver));
        if spawned.is_err() {
            self.finish(ControlEnd::Aborted);
        }
    }

    fn run_control(&self, opts: &ControlOptions, resolver: &Arc<dyn Resolver>) {
        let mut pending: Vec<Message> = Vec::new();
        let mut last = Instant::now();
        let mut complete = false;
        {
            let mut sink = |e| match e {
                ControlEvent::Message(m) => {
                    if RECONSTRUCT_IDS.contains(&m.id)
                        && let Some(v) = variant_of(&m)
                    {
                        lock(&self.settled).insert(v);
                        self.control_done.notify();
                    }
                    pending.push(m);
                    if pending.len() >= DELIVER_BATCH || last.elapsed() >= DELIVER_EVERY {
                        self.push(std::mem::take(&mut pending));
                        last = Instant::now();
                    }
                }
                ControlEvent::Reconstructed { variant, result } => {
                    lock(&self.reconstructed).insert(variant, result);
                    if self.dash.is_some() {
                        lock(&self.settled).insert(variant);
                        self.control_done.notify();
                    }
                }
                e @ (ControlEvent::Alignment { .. }
                | ControlEvent::AlignmentGroups(_)
                | ControlEvent::AlignmentBase { .. }
                | ControlEvent::AlignmentShift { .. }) => lock(&self.alignment).apply(e),
                ControlEvent::Indexed { rep, index } => {
                    if let Some(d) = &self.dash {
                        d.indexed(rep, &index);
                    }
                }
                ControlEvent::ReconstructionDone => {
                    self.phase1_done.store(true, Ordering::SeqCst);
                    self.control_done.notify();
                }
                ControlEvent::Progress(p) => {
                    self.push(std::mem::take(&mut pending));
                    last = Instant::now();
                    complete |= p >= 1.0;
                    lock(&self.delivery).progress.fraction = p;
                    self.tick();
                }
            };
            let cancel = &*self.control_cancel;
            match &self.dash {
                Some(d) => DashControl::run_at(
                    &self.manifest,
                    opts,
                    &d.indexes,
                    resolver,
                    cancel,
                    d.clock.as_ref(),
                    &mut sink,
                ),
                None => ManifestControl::run(&self.manifest, opts, resolver, cancel, &mut sink),
            }
        }
        self.push(pending);
        let end = if complete {
            ControlEnd::Complete
        } else if self.control_cancel.load(Ordering::SeqCst) {
            ControlEnd::Cancelled
        } else {
            ControlEnd::Aborted
        };
        self.finish(end);
        // Hôtes contactés par le contrôle seul, même après la fin de l'indexation.
        self.tick();
    }

    /// Fin du contrôle : analyses `Manifest` des bases closes, attentes réveillées.
    fn finish(&self, end: ControlEnd) {
        lock(&self.delivery).progress.end = Some(end);
        self.flush();
        self.control_done.notify();
    }

    /// Ajoute des messages et les recopie dans les bases vivantes.
    pub(crate) fn push(&self, msgs: Vec<Message>) {
        if msgs.is_empty() {
            return;
        }
        // Seule entrée des messages du manifeste (constats, contrôle) : paramètres gardés tels
        // quels, identifiants d'URL compris (décision du porteur du 2026-12-22).
        lock(&self.delivery).messages.extend(msgs);
        self.flush();
    }

    /// Recopie dans chaque base vivante les messages qu'elle n'a pas encore (puis la fin du
    /// contrôle) : préparé sous le verrou des messages, envoyé hors de lui (une file bornée
    /// qui attend ne bloque jamais les requêtes), dans l'ordre (`send`). Oublie les bases
    /// fermées.
    fn flush(&self) {
        let _order = lock(&self.send);
        let batches: Vec<Batch> = {
            let mut d = lock(&self.delivery);
            let total = d.messages.len();
            let end = d.progress.end.map(ControlEnd::status);
            d.sinks.retain(|s| s.store.strong_count() > 0);
            let mut out = Vec::new();
            let Delivery {
                messages, sinks, ..
            } = &mut *d;
            for s in sinks.iter_mut() {
                let end = end.filter(|_| !s.ended);
                if s.sent == total && end.is_none() {
                    continue;
                }
                out.push(Batch {
                    store: s.store.clone(),
                    run: s.run,
                    messages: messages[s.sent..total].to_vec(),
                    end,
                });
                s.sent = total;
                s.ended |= end.is_some();
            }
            out
        };
        for b in batches {
            let Some(store) = b.store.upgrade() else {
                continue;
            };
            if store.is_discarded() {
                continue;
            }
            {
                let mut sink = store.message_sink_in(b.run);
                for m in b.messages {
                    sink.push(m);
                }
            }
            if let Some(status) = b.end {
                let _ = store.end_run(b.run, status);
            }
        }
    }

    /// Rattache la base d'une session : analyse `Manifest` ouverte (ou reprise), messages déjà
    /// produits recopiés, puis les suivants au fil de l'eau ; close aussitôt si le contrôle est
    /// fini.
    ///
    /// # Errors
    /// Celles de la base (`Discarded`, `WriterStopped`, `WriterFailed`).
    pub(crate) fn attach(&self, store: &Arc<Store>) -> Result<(), ma_store::StoreError> {
        let run = match store.current_run(RunKind::Manifest) {
            Some(run) => run,
            None => store.begin_run(RunKind::Manifest, "manifest".to_owned(), 0)?,
        };
        lock(&self.delivery).sinks.push(Sink {
            store: Arc::downgrade(store),
            run,
            sent: 0,
            ended: false,
        });
        self.flush();
        Ok(())
    }

    /// Attend que la 1re phase du contrôle soit réglée pour `variant` (reconstituée, sans rien
    /// à reconstituer, phase finie ou contrôle fini), ou `cancel` levé. Bornée par le contrôle
    /// lui-même (ses propres bornes de temps et d'annulation). `true` : réglée.
    pub(crate) fn wait_settled(&self, variant: u32, cancel: &AtomicBool) -> bool {
        loop {
            let ready = self.control_done.wait_while(Duration::from_millis(50), || {
                !self.is_settled(variant) && !cancel.load(Ordering::SeqCst)
            });
            if ready {
                return !cancel.load(Ordering::SeqCst);
            }
        }
    }

    /// 1re phase réglée pour `variant`.
    pub(crate) fn is_settled(&self, variant: u32) -> bool {
        self.phase1_done.load(Ordering::SeqCst)
            || self.control_ended()
            || lock(&self.settled).contains(&variant)
    }

    /// Attend la fin de la 1re phase du contrôle (toutes variantes), ou `cancel` levé.
    pub(crate) fn wait_phase1(&self, cancel: &AtomicBool) -> bool {
        loop {
            let ready = self.control_done.wait_while(Duration::from_millis(50), || {
                !self.phase1_done.load(Ordering::SeqCst)
                    && !self.control_ended()
                    && !cancel.load(Ordering::SeqCst)
            });
            if ready {
                return !cancel.load(Ordering::SeqCst);
            }
        }
    }

    /// Copie des messages gardés (constats et contrôle).
    pub(crate) fn messages(&self) -> Vec<Message> {
        lock(&self.delivery).messages.clone()
    }

    /// Erreurs et avertissements des messages gardés qui vérifient `pred`.
    pub(crate) fn counts(&self, pred: impl Fn(&Message) -> bool) -> (u64, u64) {
        let d = lock(&self.delivery);
        let mut out = (0, 0);
        for m in d.messages.iter().filter(|m| pred(m)) {
            match m.severity {
                Severity::Error => out.0 += 1,
                Severity::Warning => out.1 += 1,
                Severity::Info => {}
            }
        }
        out
    }

    /// Ce que la copie locale n'a pas en entier.
    pub(crate) fn lacking(&self) -> &Lacking {
        self.lacking.get_or_init(|| self.manifest.lacking())
    }

    /// La copie locale n'a qu'une partie de `w` ; DASH : de cette seule Representation, pas de sa suite dans
    /// les autres Period (`OttCtx::lacks`).
    pub(crate) fn lacks(&self, w: VariantRef) -> bool {
        let lacking = self.lacking();
        match (&self.dash, w) {
            (Some(d), w) => d.rep(w).is_some_and(|r| lacking.reps.contains(&r)),
            (None, VariantRef::Variant(n)) => lacking.variants.contains(&n),
            (None, VariantRef::Rendition(n)) => lacking.renditions.contains(&n),
        }
    }

    /// Parcourt les messages gardés, une fois, sans les copier.
    pub(crate) fn fold<T>(&self, init: T, mut f: impl FnMut(&mut T, &Message)) -> T {
        let mut out = init;
        for m in &lock(&self.delivery).messages {
            f(&mut out, m);
        }
        out
    }

    pub(crate) fn progress(&self) -> ControlProgress {
        lock(&self.delivery).progress
    }

    /// Le contrôle est fini (quelle qu'en soit l'issue).
    pub(crate) fn control_ended(&self) -> bool {
        self.progress().end.is_some()
    }

    /// Lève le jeton du contrôle (autre contenu ouvert, fermeture).
    pub(crate) fn cancel_control(&self) {
        self.control_cancel.store(true, Ordering::SeqCst);
    }

    /// Segments reconstitués connus de la variante `variant`.
    pub(crate) fn reconstructed_of(&self, variant: u32) -> Option<Arc<Reconstructed>> {
        lock(&self.reconstructed).get(&variant).cloned()
    }

    /// Range les segments reconstitués de `variant` (reconstitution à la demande).
    pub(crate) fn set_reconstructed(&self, variant: u32, r: Arc<Reconstructed>) {
        lock(&self.reconstructed).insert(variant, r);
        lock(&self.settled).insert(variant);
        self.control_done.notify();
    }

    /// Segments reconstitués déjà comptés pour les variantes autres que `variant` (budget du
    /// manifeste, Ruling 14).
    pub(crate) fn reconstructed_elsewhere(&self, variant: u32) -> u64 {
        lock(&self.reconstructed)
            .iter()
            .filter(|(v, _)| **v != variant)
            .map(|(_, r)| r.len() as u64)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::{Family, MsgDef};
    use ma_open::Location;
    use ma_testkit::hls::{HlsFixture, HlsSpec};

    /// Revue de la tâche 14 (I3) : une base dont la file d'écriture est pleine (écrivain
    /// retenu) ne bloque jamais les lectures de l'état (`counts`, `messages`, `progress`) : la
    /// recopie se fait hors du verrou des messages.
    #[test]
    fn full_sink_never_blocks_reads() {
        let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
        let resolver: Arc<dyn Resolver> = Arc::new(ma_open::FsResolver);
        let cancel = AtomicBool::new(false);
        let manifest = ma_open::ott::open_manifest(
            &Location::File(fx.dir().join(fx.master())),
            &resolver,
            &cancel,
        )
        .expect("manifeste");
        let client =
            Arc::new(ma_net::HttpClient::new(ma_net::HttpConfig::default()).expect("client"));
        let family = manifest.format.family();
        let state = ManifestState::new(manifest, 0.0, client, None);
        let ws = Arc::new(ma_store::Workspace::temporary().expect("espace"));
        let store = ws
            .create_store(ma_store::StoreOptions::default())
            .expect("base");
        state.attach(&store).expect("rattachement");
        let hold = store.hold_writer().expect("retenue");
        let pusher = {
            let state = Arc::clone(&state);
            thread::spawn(move || {
                for _ in 0..(ma_store::WRITE_QUEUE + 8) {
                    state.push(vec![Message::new(
                        &DEF,
                        Severity::Warning,
                        family,
                        "Variant",
                    )]);
                }
            })
        };
        // Laisse la file se remplir : l'envoi suivant attend l'écrivain.
        thread::sleep(Duration::from_millis(200));
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = {
            let state = Arc::clone(&state);
            thread::spawn(move || {
                let _ = state.counts(|_| true);
                let _ = state.progress();
                let _ = tx.send(());
            })
        };
        let answered = rx.recv_timeout(Duration::from_millis(500)).is_ok();
        drop(hold);
        pusher.join().expect("fil d'envoi");
        reader.join().expect("fil de lecture");
        assert!(answered, "lecture bloquée par une base pleine");
        store.discard();
    }

    const DEF: MsgDef = MsgDef {
        id: "hls-reconstructed",
        params: &["before", "after", "mode"],
    };

    #[test]
    fn params_are_read_back() {
        let m = Message::new(&DEF, Severity::Info, Family::Hls, "Variant")
            .param("variant", Param::UInt(3));
        assert_eq!(variant_of(&m), Some(3));
    }
}
