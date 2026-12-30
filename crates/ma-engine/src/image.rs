//! Image décodée et vignettes d'une session (SET.VIDEO.01, D5, D14, D15).
//!
//! - **Tickets.** `Engine::request_frame` et `Engine::request_thumbnails` rendent aussitôt des
//!   tickets ; chacun finit une seule fois (`Ready` avec le descripteur, ou `Failed`), issue
//!   émise par `Event::Frame` et relue par `Engine::wait_frame`. Une vignette gardée redemandée
//!   émet à nouveau son `Ready` (voir « Vignettes »). Les pixels restent hors JSON
//!   (`Engine::frame_pixels`).
//! - **Vue.** Une demande plus récente rend la précédente `Cancelled` aussitôt (décision prise
//!   sur le fil appelant, sous le verrou du registre). Le fil `ma-frames` n'envoie au
//!   `FrameService` qu'une demande explicite à la fois ; la plus récente attend la fin de celle
//!   en cours (que le service ne sait pas interrompre), les intermédiaires ne sont jamais
//!   décodées. Chaque demande tient une garde de la barrière de navigation (`NavGate`, D5) de
//!   `request_frame` à son issue.
//! - **Vignettes.** Demandes « proches » (`FrameService::request_near`) : servies quand aucune
//!   demande de la vue n'attend, après le préchargement de la vue dans le sens de la navigation
//!   (M7, Tâche 5b : décodée avant, une vignette défaisait la session du navigateur). Un nouvel
//!   ensemble remplace l'ancien : les demandes hors du nouvel ensemble finissent `Cancelled`,
//!   `cancel_near` abandonne la file du service, et les demandes encore attendues lui sont
//!   renvoyées. Une vignette déjà demandée (même piste, même image, même taille) garde son ticket :
//!   en attente, elle continue ; finie et gardée, son issue est rendue à nouveau par
//!   `Event::Frame`. Une image répétée dans `pres` rend le même ticket et n'est demandée qu'une
//!   fois. Une vignette préemptée par la vue est redemandée.
//! - **Pixels.** Gardés par ticket : les 2 dernières images de la vue, et les vignettes les plus
//!   récemment rendues ou demandées (LRU d'au plus [`THUMB_KEEP`] images et [`THUMB_BYTES`]
//!   octets, la plus récente toujours gardée) ; jamais dans une tâche de l'ordonnanceur. Les
//!   issues finies sont gardées au plus [`OUTCOMES_KEEP`] (celles dont les pixels sont gardés
//!   restent).
//! - **Service d'images.** Un `FrameService` pour la piste demandée, construit sur `ma-frames`
//!   avec les réglages `video` (D14 : `PrefetchConfig.ahead = 8 × jump_gops`,
//!   `NavConfig.cache_frames = 48 + 8 × (jump_gops − 1)` ; `hw_decode = off` :
//!   `ModePref::SoftwareOnly`). Il est reconstruit quand ces réglages changent (D15 : demandes en
//!   cours renvoyées au nouveau) ou quand la piste demandée change (demandes de l'autre piste
//!   `Cancelled`) ; l'ancien est lâché sur un fil court dédié (son `Drop` joint son fil : un
//!   décodeur pendu ne retient ni `ma-frames` ni `ma-reaper`). La taille
//!   donnée au service est celle de la séquence de l'image (`SyntaxAccess::seq_size`), sinon
//!   aucune : le décodeur borne la région à la taille réelle de l'image.
//! - **Mode et notifications.** Après chaque issue, et au plus tard toutes les [`POLL`] :
//!   `Event::DecodeMode` quand le mode effectif change, `Event::Decode` pour le repli logiciel et
//!   les images corrompues regroupées. La barrière de navigation ne dépend pas du mode : elle
//!   retient les lectures de fond pendant toute navigation (D5). Un mode qui change tente aussi
//!   la décision de lancement des analyses (`launch.rs`).
//! - **Pannes.** Un service d'images mort (canal de réponse fermé : son fil a paniqué) finit
//!   d'un coup toutes les demandes qui l'attendaient (la vue et les vignettes) en `Internal`,
//!   sans les renvoyer, et est lâché : la demande suivante en construit un neuf. Chaque service
//!   porte une génération, et chaque demande celle du service qui l'a reçue : la fermeture
//!   tardive d'un canal de l'ancien ne touche jamais le service reconstruit. Si le fil
//!   `ma-frames` lui-même panique, le registre est marqué mort et toutes les demandes en
//!   attente finissent `Internal` (chacune rendue une fois par `Event::Frame`) ; toute demande
//!   ultérieure à ce registre finit `Internal` aussitôt, et le moteur relance un fil à la
//!   suivante. Le registre mort est alors oublié : sur ses tickets, `wait_frame` rend
//!   `InvalidRequest { field: "ticket" }` et `frame_pixels` rien ; leur issue n'est connue que
//!   par l'événement.
//!
//! - **Session fermée.** La fermeture de la session ferme la sortie des événements de son fil
//!   `ma-frames` avant d'émettre `Closed` : aucun `Event::Frame`, `Event::DecodeMode` ni
//!   `Event::Decode` de la session ne suit son `Closed`, même si le fil n'est arrêté que plus
//!   tard.
//!
//! Verrous : registre (`Book`), puis canal ; session, puis sortie des événements, puis canal ;
//! aucun code d'une autre crate sous le registre.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Select, Sender};
use ma_core::AuSource;
use ma_decode::{
    DecodeErrorKind, DecodedFrame, DecoderFactory, FrameError, FrameResult, FrameService, ModePref,
    NavConfig, NavStats, PrefetchConfig, Readiness, Rect, Size, Viewport,
};
use ma_open::{MediaFile, SyntaxAccess};

use crate::api::{
    ApiError, DecodeModeName, DecodeNotice, Event, FrameDescriptor, FrameOutcome, FramePixels,
    FrameRequest, FrameTicket, HwDecode, MsgRef, PlaneDesc, RequestField, SessionId, VideoSettings,
    ViewRect,
};
use crate::convert;
use crate::events::EventHub;
use crate::frames;
use crate::gate::NavGuard;
use crate::messages;
use crate::session::{DecodeLog, Fallback};

/// Images de la vue dont les pixels sont gardés.
pub const VIEW_KEEP: usize = 2;
/// Vignettes dont les pixels sont gardés (LRU).
pub const THUMB_KEEP: usize = 256;
/// Octets de pixels des vignettes gardées, au plus (hors la plus récente, toujours gardée).
pub const THUMB_BYTES: usize = 64 << 20;
/// Issues finies gardées au plus (hors celles dont les pixels sont gardés).
pub const OUTCOMES_KEEP: usize = 1_024;
/// Vignettes demandées au plus par `request_thumbnails` (autant qu'une fenêtre, `MAX_WINDOW`).
pub const MAX_THUMBNAILS: usize = 512;
/// Période de relevé du mode et des événements du service d'images.
pub const POLL: Duration = Duration::from_millis(100);

/// Travail lâché hors du fil `ma-frames` (service d'images remplacé, arrêt du fil).
pub(crate) type Chore = Box<dyn FnOnce() + Send>;

/// Ce que le fil `ma-frames` reçoit du moteur.
pub(crate) struct Env {
    pub hub: Arc<EventHub>,
    pub decoders: Arc<dyn DecoderFactory>,
    /// Compteur des tickets du moteur.
    pub tickets: Arc<AtomicU64>,
    /// Réglages `video` courants (relus à chaque construction du service).
    pub video: Box<dyn Fn() -> VideoSettings + Send + Sync>,
    /// Fait un travail hors du fil `ma-frames`, sur un fil court dédié (jamais `ma-reaper`).
    pub retire: Box<dyn Fn(Chore) + Send + Sync>,
    /// Mode effectif changé (après son `Event::DecodeMode`, hors du registre) : décision de
    /// lancement des analyses (`launch.rs`).
    pub mode_changed: Box<dyn Fn() + Send + Sync>,
    /// Issues et replis retenus par la session.
    pub log: Arc<DecodeLog>,
    /// Crochet de banc : capacité du cache du navigateur à la place de celle de D14.
    #[cfg(feature = "bench")]
    pub nav_cache_frames: Option<usize>,
}

/// Vignette : piste, image, taille de sortie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ThumbKey {
    video: u32,
    pres: u32,
    out: (u32, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    View,
    Thumb(ThumbKey),
}

enum State {
    Pending,
    Done(Result<FrameDescriptor, ApiError>),
}

struct Slot {
    kind: Kind,
    state: State,
}

struct Thumb {
    pixels: Arc<FramePixels>,
    used: u64,
}

/// Registre des tickets, des issues et des pixels gardés.
#[derive(Default)]
struct Book {
    /// Compteur des tickets, partagé par tous les fils `ma-frames` du moteur : un ticket n'est
    /// jamais réutilisé, même après la relance d'un fil.
    tickets: Arc<AtomicU64>,
    slots: HashMap<u64, Slot>,
    /// Tickets finis, du plus ancien au plus récent.
    done: VecDeque<u64>,
    /// Dernière demande de la vue.
    view_latest: Option<u64>,
    /// Pixels des dernières images de la vue, la plus récente en dernier.
    view: VecDeque<(u64, Arc<FramePixels>)>,
    /// Ensemble de vignettes courant (tickets).
    thumb_set: Vec<u64>,
    /// Pixels des vignettes (LRU).
    thumbs: HashMap<u64, Thumb>,
    /// Octets des pixels de `thumbs`.
    thumb_bytes: usize,
    tick: u64,
    /// Vignette → ticket (en attente dans l'ensemble courant, ou pixels gardés).
    by_key: HashMap<ThumbKey, u64>,
    mode: Option<DecodeModeName>,
    stats: Option<(NavStats, Readiness)>,
    /// Fil `ma-frames` mort (panique) : plus rien n'est servi.
    dead: bool,
}

impl Book {
    fn new_ticket(&mut self, kind: Kind) -> u64 {
        let t = self.tickets.fetch_add(1, Ordering::Relaxed) + 1;
        self.slots.insert(
            t,
            Slot {
                kind,
                state: State::Pending,
            },
        );
        t
    }

    fn is_pending(&self, t: u64) -> bool {
        self.slots
            .get(&t)
            .is_some_and(|s| matches!(s.state, State::Pending))
    }

    fn has_pixels(&self, t: u64) -> bool {
        self.thumbs.contains_key(&t) || self.view.iter().any(|(v, _)| *v == t)
    }

    /// Finit `t` s'il est en attente ; rend l'événement à émettre.
    fn finish(
        &mut self,
        t: u64,
        outcome: Result<(FrameDescriptor, Arc<FramePixels>), ApiError>,
    ) -> Option<FrameOutcome> {
        let slot = self.slots.get_mut(&t)?;
        if !matches!(slot.state, State::Pending) {
            return None;
        }
        let kind = slot.kind;
        let (state, event) = match outcome {
            Ok((descriptor, pixels)) => {
                match kind {
                    Kind::View => {
                        self.view.push_back((t, pixels));
                        if self.view.len() > VIEW_KEEP {
                            self.view.pop_front();
                        }
                    }
                    Kind::Thumb(_) => self.keep_thumb(t, pixels),
                }
                (
                    State::Done(Ok(descriptor.clone())),
                    FrameOutcome::Ready { descriptor },
                )
            }
            Err(error) => {
                if let Kind::Thumb(key) = kind
                    && self.by_key.get(&key) == Some(&t)
                {
                    self.by_key.remove(&key);
                }
                (
                    State::Done(Err(error.clone())),
                    FrameOutcome::Failed { error },
                )
            }
        };
        if let Some(slot) = self.slots.get_mut(&t) {
            slot.state = state;
        }
        self.done.push_back(t);
        self.forget_old();
        Some(event)
    }

    /// Garde les pixels d'une vignette ; évince les moins récemment utilisées au-delà de
    /// [`THUMB_KEEP`] images ou de [`THUMB_BYTES`] octets (la nouvelle reste).
    fn keep_thumb(&mut self, t: u64, pixels: Arc<FramePixels>) {
        self.tick += 1;
        self.thumb_bytes += pixels.byte_len();
        if let Some(old) = self.thumbs.insert(
            t,
            Thumb {
                pixels,
                used: self.tick,
            },
        ) {
            self.thumb_bytes -= old.pixels.byte_len();
        }
        while self.thumbs.len() > 1
            && (self.thumbs.len() > THUMB_KEEP || self.thumb_bytes > THUMB_BYTES)
        {
            let Some(old) = self
                .thumbs
                .iter()
                .filter(|(k, _)| **k != t)
                .min_by_key(|(_, th)| th.used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            if let Some(th) = self.thumbs.remove(&old) {
                self.thumb_bytes -= th.pixels.byte_len();
            }
            if let Some(Slot {
                kind: Kind::Thumb(key),
                ..
            }) = self.slots.get(&old)
                && self.by_key.get(key) == Some(&old)
            {
                self.by_key.remove(key);
            }
        }
    }

    /// Fil mort : marque le registre et finit toutes les demandes en attente en `Internal`.
    fn kill(&mut self) -> Vec<(u64, FrameOutcome)> {
        self.dead = true;
        let pending: Vec<u64> = self
            .slots
            .iter()
            .filter(|(_, s)| matches!(s.state, State::Pending))
            .map(|(t, _)| *t)
            .collect();
        pending
            .into_iter()
            .filter_map(|t| Some((t, self.finish(t, Err(internal()))?)))
            .collect()
    }

    /// Oublie les issues finies les plus anciennes au-delà de [`OUTCOMES_KEEP`], sauf celles dont
    /// les pixels sont gardés.
    fn forget_old(&mut self) {
        while self.done.len() > OUTCOMES_KEEP {
            let Some(pos) = self.done.iter().position(|t| !self.has_pixels(*t)) else {
                return;
            };
            if let Some(t) = self.done.remove(pos) {
                self.slots.remove(&t);
            }
        }
    }

    fn touch(&mut self, t: u64) {
        self.tick += 1;
        if let Some(th) = self.thumbs.get_mut(&t) {
            th.used = self.tick;
        }
    }
}

/// Registre partagé entre le fil appelant et `ma-frames`.
struct Shared {
    book: Mutex<Book>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Book> {
        // Aucune section ne laisse d'invariant rompu : un verrou empoisonné se relit.
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Demande de la vue, transmise à `ma-frames`.
struct ViewReq {
    ticket: u64,
    req: FrameRequest,
    _guard: NavGuard,
}

enum Cmd {
    Frame(ViewReq),
    /// Nouvel ensemble de vignettes (tickets à servir, dans l'ordre).
    Thumbs {
        video: u32,
        out: (u32, u32),
        set: Vec<(u64, u32)>,
    },
    /// Réglages `video` changés : relire et reconstruire le service si besoin.
    Video,
    Stop,
}

/// Sortie des événements d'une session (`Event::Frame`, `Event::DecodeMode`, `Event::Decode`) :
/// une fois fermée ([`Outbox::close`], posé par la fermeture de la session avant son `Closed`),
/// elle n'émet plus rien. Le drapeau est relu sous son verrou à chaque émission : aucun
/// événement de la session ne suit son `Closed`. Verrous : session, puis sortie, puis canal.
struct Outbox {
    hub: Arc<EventHub>,
    session: SessionId,
    closed: Mutex<bool>,
}

impl Outbox {
    fn new(hub: Arc<EventHub>, session: SessionId) -> Outbox {
        Outbox {
            hub,
            session,
            closed: Mutex::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, bool> {
        self.closed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Émet `e`, sauf si la session est fermée.
    fn emit(&self, e: Event) {
        let closed = self.lock();
        if !*closed {
            self.hub.emit(e);
        }
    }

    /// Émet l'issue de chaque ticket (`Event::Frame`), sauf si la session est fermée.
    fn frames(&self, events: Vec<(u64, FrameOutcome)>) {
        let closed = self.lock();
        if *closed {
            return;
        }
        for (t, outcome) in events {
            self.hub.emit(Event::Frame {
                session: self.session,
                ticket: FrameTicket(t),
                outcome,
            });
        }
    }

    fn close(&self) {
        *self.lock() = true;
    }
}

/// Images d'une session : registre partagé et fil `ma-frames`.
pub(crate) struct Frames {
    out: Arc<Outbox>,
    shared: Arc<Shared>,
    tx: Sender<Cmd>,
    thread: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Frames {
    /// Lance le fil `ma-frames` de la session.
    pub fn start(
        session: SessionId,
        media: Arc<dyn MediaFile>,
        env: Env,
    ) -> std::io::Result<Frames> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let shared = Arc::new(Shared {
            book: Mutex::new(Book {
                tickets: Arc::clone(&env.tickets),
                ..Book::default()
            }),
            changed: Condvar::new(),
        });
        let out = Arc::new(Outbox::new(Arc::clone(&env.hub), session));
        let worker = Worker {
            session,
            out: Arc::clone(&out),
            media,
            env,
            shared: Arc::clone(&shared),
            rx,
            svc: None,
            inflight: None,
            next: None,
            thumbs: None,
            near: Vec::new(),
            generation: 0,
        };
        let (book, out_w) = (Arc::clone(&shared), Arc::clone(&out));
        let handle = thread::Builder::new()
            .name("ma-frames".into())
            .spawn(move || {
                if catch_unwind(AssertUnwindSafe(|| worker.run())).is_err() {
                    let events = book.lock().kill();
                    book.changed.notify_all();
                    out_w.frames(events);
                }
            })?;
        Ok(Frames {
            out,
            shared,
            tx,
            thread: Mutex::new(Some(handle)),
        })
    }

    fn emit(&self, events: Vec<(u64, FrameOutcome)>) {
        self.out.frames(events);
    }

    /// Session fermée : plus aucun événement émis pour elle (voir [`Outbox`]). Appelé sous le
    /// verrou de la session, avant l'émission de son `Closed`.
    pub fn close_events(&self) {
        self.out.close();
    }

    /// Finit `tickets` en `Internal` (fil `ma-frames` mort, ou commande refusée).
    fn fail_dead(&self, tickets: impl IntoIterator<Item = u64>) {
        let mut book = self.shared.lock();
        let events: Vec<_> = tickets
            .into_iter()
            .filter_map(|t| Some((t, book.finish(t, Err(internal()))?)))
            .collect();
        drop(book);
        self.shared.changed.notify_all();
        self.emit(events);
    }

    /// Demande de la vue : la précédente, si elle attend encore, finit `Cancelled`. Rend aussi
    /// `false` si le fil `ma-frames` est mort (le ticket est alors fini `Internal`).
    pub fn request_frame(&self, req: FrameRequest, guard: NavGuard) -> (FrameTicket, bool) {
        let mut book = self.shared.lock();
        let ticket = book.new_ticket(Kind::View);
        let replaced = book
            .view_latest
            .replace(ticket)
            .and_then(|old| Some((old, book.finish(old, Err(ApiError::Cancelled))?)));
        let dead = book.dead;
        drop(book);
        self.shared.changed.notify_all();
        self.emit(replaced.into_iter().collect());
        let sent = !dead
            && self
                .tx
                .send(Cmd::Frame(ViewReq {
                    ticket,
                    req,
                    _guard: guard,
                }))
                .is_ok();
        if !sent {
            self.fail_dead([ticket]);
        }
        (FrameTicket(ticket), sent)
    }

    /// Nouvel ensemble de vignettes : un ticket par image de `pres` (dans l'ordre), repris d'une
    /// demande identique en attente ou gardée ; une image répétée rend le même ticket et n'est
    /// demandée qu'une fois. Rend aussi `false` si le fil `ma-frames` est mort (les tickets en
    /// attente sont alors finis `Internal`).
    pub fn request_thumbnails(
        &self,
        video: u32,
        pres: Vec<u32>,
        out: (u32, u32),
    ) -> (Vec<FrameTicket>, bool) {
        let mut book = self.shared.lock();
        let mut tickets = Vec::with_capacity(pres.len());
        let mut set = Vec::new();
        let mut events = Vec::new();
        for p in pres {
            let key = ThumbKey {
                video,
                pres: p,
                out,
            };
            let reused = book.by_key.get(&key).copied().filter(|t| {
                book.slots.contains_key(t) && (book.is_pending(*t) || book.has_pixels(*t))
            });
            let t = if let Some(t) = reused {
                if book.is_pending(t) {
                    if !set.iter().any(|(s, _)| *s == t) {
                        set.push((t, p));
                    }
                } else {
                    book.touch(t);
                    // Issue déjà rendue : à nouveau par l'événement, une fois par ticket même si
                    // l'image est répétée dans `pres`.
                    if !events.iter().any(|(e, _)| *e == t)
                        && let Some(Slot {
                            state: State::Done(Ok(d)),
                            ..
                        }) = book.slots.get(&t)
                    {
                        events.push((
                            t,
                            FrameOutcome::Ready {
                                descriptor: d.clone(),
                            },
                        ));
                    }
                }
                t
            } else {
                let t = book.new_ticket(Kind::Thumb(key));
                book.by_key.insert(key, t);
                set.push((t, p));
                t
            };
            tickets.push(FrameTicket(t));
        }
        let keep: HashSet<u64> = set.iter().map(|(t, _)| *t).collect();
        let old = std::mem::replace(&mut book.thumb_set, set.iter().map(|(t, _)| *t).collect());
        for t in old.into_iter().filter(|t| !keep.contains(t)) {
            if let Some(e) = book.finish(t, Err(ApiError::Cancelled)) {
                events.push((t, e));
            }
        }
        let dead = book.dead;
        drop(book);
        self.shared.changed.notify_all();
        self.emit(events);
        let pending: Vec<u64> = set.iter().map(|(t, _)| *t).collect();
        let alive = !dead && self.tx.send(Cmd::Thumbs { video, out, set }).is_ok();
        if !alive {
            self.fail_dead(pending);
        }
        (tickets, alive)
    }

    /// Issue du ticket, attendue au plus `timeout` ; `Ok(None)` si elle n'est pas encore là.
    ///
    /// # Errors
    /// L'erreur de la demande, ou `InvalidRequest { field: "ticket" }` (ticket inconnu ou
    /// oublié).
    pub fn wait(
        &self,
        ticket: FrameTicket,
        timeout: Duration,
    ) -> Result<Option<FrameDescriptor>, ApiError> {
        let deadline = Instant::now() + timeout;
        let mut book = self.shared.lock();
        loop {
            match book.slots.get(&ticket.0).map(|s| &s.state) {
                None => {
                    return Err(ApiError::InvalidRequest {
                        field: RequestField::Ticket,
                    });
                }
                Some(State::Done(r)) => return r.clone().map(Some),
                Some(State::Pending) => {}
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            book = self
                .shared
                .changed
                .wait_timeout(book, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Pixels gardés du ticket.
    pub fn pixels(&self, ticket: FrameTicket) -> Option<Arc<FramePixels>> {
        let mut book = self.shared.lock();
        if let Some((_, p)) = book.view.iter().find(|(t, _)| *t == ticket.0) {
            return Some(Arc::clone(p));
        }
        let p = book
            .thumbs
            .get(&ticket.0)
            .map(|th| Arc::clone(&th.pixels))?;
        book.touch(ticket.0);
        Some(p)
    }

    /// Mode effectif du service d'images (`Unknown` avant le premier).
    pub fn mode(&self) -> DecodeModeName {
        self.shared.lock().mode.unwrap_or(DecodeModeName::Unknown)
    }

    /// Réglages `video` changés.
    pub fn video_changed(&self) {
        let _ = self.tx.send(Cmd::Video);
    }

    /// Compteurs du navigateur et images prêtes, au dernier relevé (crochet de test).
    #[cfg(feature = "test-hooks")]
    pub fn stats(&self) -> Option<(NavStats, Readiness)> {
        self.shared.lock().stats
    }

    /// Arrête le fil `ma-frames` et l'attend (son service d'images est lâché avec lui).
    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
        let handle = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

impl Drop for Frames {
    /// Le fil s'arrête de lui-même (canal fermé) ; il n'est attendu que par [`Frames::stop`].
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
    }
}

/// Service d'images d'une piste.
struct Svc {
    /// Génération : distingue ce service de ceux qu'il remplace.
    generation: u64,
    video: u32,
    service: FrameService,
    src: Arc<dyn AuSource>,
    syntax: Option<Arc<SyntaxAccess>>,
    /// Réglages avec lesquels il a été construit.
    built: VideoSettings,
    /// Dernier mode émis.
    mode: Option<DecodeModeName>,
}

/// Demande envoyée au service : ticket, piste, image, index de décodage, réponse.
struct Sent {
    /// Génération du service qui l'a reçue.
    generation: u64,
    ticket: u64,
    video: u32,
    pres: u32,
    decode_idx: Option<u32>,
    rx: Receiver<FrameResult>,
}

/// Demande de la vue envoyée au service.
struct Inflight {
    view: ViewReq,
    sent: Sent,
}

/// Ensemble de vignettes courant.
struct ThumbSet {
    video: u32,
    out: (u32, u32),
    set: Vec<(u64, u32)>,
}

enum Got {
    Cmd(Cmd),
    View(FrameResult),
    Near(usize, FrameResult),
    /// Canal de réponse fermé : le service d'images de cette génération est mort.
    Gone(u64),
    Tick,
}

struct Worker {
    session: SessionId,
    out: Arc<Outbox>,
    media: Arc<dyn MediaFile>,
    env: Env,
    shared: Arc<Shared>,
    rx: Receiver<Cmd>,
    svc: Option<Svc>,
    inflight: Option<Inflight>,
    /// Demande de la vue en attente de la fin de `inflight`.
    next: Option<ViewReq>,
    thumbs: Option<ThumbSet>,
    /// Vignettes envoyées au service.
    near: Vec<Sent>,
    /// Génération du dernier service construit.
    generation: u64,
}

fn internal() -> ApiError {
    ApiError::Internal {
        message: MsgRef::plain(messages::API_INTERNAL),
    }
}

fn region_rect(r: Option<ViewRect>) -> Rect {
    r.map_or(
        Rect {
            x: 0,
            y: 0,
            w: u32::MAX,
            h: u32::MAX,
        },
        |r| Rect {
            x: r.x,
            y: r.y,
            w: r.width,
            h: r.height,
        },
    )
}

fn viewport(region: Option<ViewRect>, out: (u32, u32)) -> Viewport {
    Viewport {
        region: region_rect(region),
        out: Size { w: out.0, h: out.1 },
    }
}

/// Plans de l'image, mis bout à bout.
fn planes(frame: &DecodedFrame) -> Vec<PlaneDesc> {
    let img = &frame.image;
    let mut offset = 0_u64;
    img.planes
        .iter()
        .zip(&img.strides)
        .enumerate()
        .map(|(i, (p, &stride))| {
            let len = p.len() as u64;
            let height = if stride == 0 {
                0
            } else {
                u32::try_from(len / u64::from(stride)).unwrap_or(u32::MAX)
            };
            // Plans de chrominance : sous-échantillonnés de moitié en largeur (4:2:0, 4:2:2).
            let width = if i == 0 {
                img.size.w
            } else {
                img.size.w.div_ceil(2)
            };
            let d = PlaneDesc {
                width,
                height,
                stride,
                offset,
                len,
            };
            offset += len;
            d
        })
        .collect()
}

fn descriptor(
    ticket: u64,
    video: u32,
    decode_idx: u32,
    frame: &DecodedFrame,
    mode: DecodeModeName,
) -> FrameDescriptor {
    let region = frame
        .viewport
        .normalized(frame.full)
        .map_or(frame.viewport.region, |v| v.region);
    let planes = planes(frame);
    FrameDescriptor {
        ticket: FrameTicket(ticket),
        video,
        pres_idx: frame.pres_idx,
        decode_idx,
        full_width: frame.full.w,
        full_height: frame.full.h,
        region: ViewRect {
            x: region.x,
            y: region.y,
            width: region.w,
            height: region.h,
        },
        out_width: frame.image.size.w,
        out_height: frame.image.size.h,
        layout: convert::pixel_layout(frame.image.layout),
        byte_len: planes.iter().map(|p| p.len).sum(),
        planes,
        corrupt: frame.corrupt,
        mode,
        matrix: convert::color_matrix(frame.color.matrix),
        full_range: frame.color.full_range,
    }
}

/// Préchargement et cache du navigateur selon `jump_gops` (D14).
fn configs(v: &VideoSettings) -> (PrefetchConfig, NavConfig) {
    let jg = u32::from(v.jump_gops.max(1));
    let prefetch = PrefetchConfig {
        ahead: 8 * jg,
        ..PrefetchConfig::default()
    };
    let nav = NavConfig {
        cache_frames: 48 + 8 * (jg as usize - 1),
        ..NavConfig::default()
    };
    (prefetch, nav)
}

impl Worker {
    fn run(mut self) {
        loop {
            match self.select() {
                Got::Cmd(Cmd::Stop) => break,
                Got::Cmd(Cmd::Frame(v)) => self.on_view(v),
                Got::Cmd(Cmd::Thumbs { video, out, set }) => {
                    self.thumbs = Some(ThumbSet { video, out, set });
                    if let Some(svc) = &self.svc {
                        svc.service.cancel_near();
                    }
                    self.near.clear();
                    self.submit_thumbs();
                }
                Got::Cmd(Cmd::Video) => self.on_settings(),
                Got::View(r) => {
                    if let Some(f) = self.inflight.take() {
                        self.done_view(f, r);
                    }
                    if let Some(v) = self.next.take() {
                        self.send_view(v);
                    }
                }
                Got::Near(i, r) => self.done_near(i, r),
                Got::Gone(generation) => {
                    self.service_gone(generation);
                    if self.inflight.is_none()
                        && let Some(v) = self.next.take()
                    {
                        self.send_view(v);
                    }
                }
                Got::Tick => {}
            }
            self.publish();
        }
        // Service lâché ici : son `Drop` joint son fil.
    }

    fn select(&self) -> Got {
        let mut sel = Select::new();
        let cmd = sel.recv(&self.rx);
        let view = self.inflight.as_ref().map(|f| sel.recv(&f.sent.rx));
        let near: Vec<usize> = self.near.iter().map(|n| sel.recv(&n.rx)).collect();
        let Ok(op) = sel.select_timeout(POLL) else {
            return Got::Tick;
        };
        let i = op.index();
        if i == cmd {
            return op.recv(&self.rx).map_or(Got::Cmd(Cmd::Stop), Got::Cmd);
        }
        if let (Some(v), Some(f)) = (view, &self.inflight)
            && v == i
        {
            return op
                .recv(&f.sent.rx)
                .map_or(Got::Gone(f.sent.generation), Got::View);
        }
        // Une opération choisie est toujours l'un des canaux inscrits ; sinon, rien n'est lu (et
        // jamais une autre vignette à sa place).
        let Some(k) = near.iter().position(|&n| n == i) else {
            return Got::Tick;
        };
        let sent = &self.near[k];
        op.recv(&sent.rx)
            .map_or(Got::Gone(sent.generation), |r| Got::Near(k, r))
    }

    /// Service de la piste `video`, construit (ou reconstruit pour une autre piste) au besoin.
    fn ensure(&mut self, video: u32) -> Result<(), ApiError> {
        if self.svc.as_ref().is_some_and(|s| s.video == video) {
            return Ok(());
        }
        self.retire_service();
        self.svc = Some(self.build(video, (self.env.video)())?);
        // Demandes de l'autre piste : abandonnées.
        let mut events = Vec::new();
        if self
            .inflight
            .as_ref()
            .is_some_and(|f| f.sent.video != video)
            && let Some(f) = self.inflight.take()
        {
            events.push(f.view.ticket);
        }
        if self.thumbs.as_ref().is_some_and(|t| t.video != video)
            && let Some(t) = self.thumbs.take()
        {
            events.extend(t.set.iter().map(|(t, _)| *t));
            self.near.clear();
        }
        self.cancel(events);
        Ok(())
    }

    fn build(&mut self, video: u32, v: VideoSettings) -> Result<Svc, ApiError> {
        let src = self
            .media
            .source(video)
            .ok_or(ApiError::UnknownVideo { video })?;
        let pref = match v.hw_decode {
            HwDecode::Off => ModePref::SoftwareOnly,
            HwDecode::Auto => ModePref::Auto,
        };
        let (prefetch, nav) = configs(&v);
        #[cfg(feature = "bench")]
        let nav = self
            .env
            .nav_cache_frames
            .map_or(nav, |cache_frames| NavConfig {
                cache_frames,
                ..nav
            });
        let navigator = match ma_decode::Navigator::new(
            Arc::clone(&src),
            Arc::clone(&self.env.decoders),
            pref,
            nav,
        ) {
            Ok(n) => n,
            Err(e) => {
                self.no_decoder(video);
                return Err(convert::decoder_open_error(&e));
            }
        };
        // `FrameService::start` panique si le fil ne peut pas être créé.
        let service = catch_unwind(AssertUnwindSafe(|| {
            FrameService::start(navigator, prefetch)
        }))
        .map_err(|_| internal())?;
        self.generation += 1;
        Ok(Svc {
            generation: self.generation,
            video,
            service,
            src,
            syntax: self.media.syntax(video),
            built: v,
            mode: None,
        })
    }

    /// Ouverture du décodeur de la piste `video` refusée : mode `Unavailable` publié (événement à
    /// chaque changement). Une demande suivante retente l'ouverture ; réussie, `publish` publie le
    /// mode du nouveau service.
    fn no_decoder(&mut self, video: u32) {
        let mode = DecodeModeName::Unavailable;
        let changed = {
            let mut book = self.shared.lock();
            let changed = book.mode != Some(mode);
            book.mode = Some(mode);
            changed
        };
        if changed {
            self.out.emit(Event::DecodeMode {
                session: self.session,
                video,
                mode,
            });
            // Mode décidé : ce qui l'attendait (analyses, buffers) part ou renonce.
            (self.env.mode_changed)();
        }
    }

    /// Service de génération `generation` mort (son fil a paniqué) : lâché s'il est encore le
    /// service courant (la demande suivante en construit un neuf), et toutes ses demandes encore
    /// attendues (la vue et les vignettes) finies `Internal` d'un coup. Un service construit
    /// depuis n'est jamais touché : la fermeture tardive d'un canal de l'ancien ne le retire pas.
    fn service_gone(&mut self, generation: u64) {
        if self
            .svc
            .as_ref()
            .is_some_and(|s| s.generation == generation)
        {
            self.retire_service();
        }
        let mut tickets = Vec::new();
        if self
            .inflight
            .as_ref()
            .is_some_and(|f| f.sent.generation == generation)
            && let Some(f) = self.inflight.take()
        {
            self.env
                .log
                .outcome(f.sent.video, f.sent.pres, Err(internal()));
            tickets.push(f.view.ticket);
        }
        let log = &self.env.log;
        self.near.retain(|n| {
            let dead = n.generation == generation;
            if dead {
                log.outcome(n.video, n.pres, Err(internal()));
                tickets.push(n.ticket);
            }
            !dead
        });
        self.fail_all(tickets, &internal());
    }

    /// Lâche le service courant hors du fil `ma-frames` (`Env::retire`).
    fn retire_service(&mut self) {
        if let Some(old) = self.svc.take() {
            (self.env.retire)(Box::new(move || drop(old)));
        }
    }

    /// Réglages changés : service reconstruit pour la même piste, demandes en cours renvoyées.
    fn on_settings(&mut self) {
        let v = (self.env.video)();
        let Some(video) = self.svc.as_ref().filter(|s| s.built != v).map(|s| s.video) else {
            return;
        };
        self.retire_service();
        match self.build(video, v) {
            Ok(svc) => self.svc = Some(svc),
            Err(e) => {
                let mut tickets: Vec<u64> = self.near.drain(..).map(|n| n.ticket).collect();
                tickets.extend(self.inflight.take().map(|f| f.view.ticket));
                self.fail_all(tickets, &e);
                return;
            }
        }
        if let Some(f) = self.inflight.take() {
            self.send_view(f.view);
        }
        self.near.clear();
        self.submit_thumbs();
    }

    fn cancel(&self, tickets: Vec<u64>) {
        self.fail_all(tickets, &ApiError::Cancelled);
    }

    fn fail_all(&self, tickets: Vec<u64>, e: &ApiError) {
        let mut book = self.shared.lock();
        let events: Vec<_> = tickets
            .into_iter()
            .filter_map(|t| Some((t, book.finish(t, Err(e.clone()))?)))
            .collect();
        drop(book);
        self.shared.changed.notify_all();
        self.out.frames(events);
    }

    /// Finit `ticket` (compteurs relevés avant : l'appelant qui a l'issue les voit à jour).
    fn finish(&self, ticket: u64, outcome: Result<(FrameDescriptor, Arc<FramePixels>), ApiError>) {
        let stats = self
            .svc
            .as_ref()
            .map(|s| (s.service.stats(), s.service.readiness()));
        let mut book = self.shared.lock();
        if stats.is_some() {
            book.stats = stats;
        }
        let event = book.finish(ticket, outcome);
        drop(book);
        self.shared.changed.notify_all();
        self.out
            .frames(event.map(|e| (ticket, e)).into_iter().collect());
    }

    fn on_view(&mut self, v: ViewReq) {
        if self.inflight.is_some() {
            // Celle qui attendait est remplacée (son ticket est déjà fini, sa garde lâchée ici).
            self.next = Some(v);
        } else {
            self.send_view(v);
        }
    }

    /// Envoie une demande de la vue au service de sa piste (sauf si elle est déjà finie).
    fn send_view(&mut self, v: ViewReq) {
        if !self.shared.lock().is_pending(v.ticket) {
            return;
        }
        if let Err(e) = self.ensure(v.req.video) {
            self.env
                .log
                .outcome(v.req.video, v.req.pres_idx, Err(e.clone()));
            self.finish(v.ticket, Err(e));
            return;
        }
        let vp = viewport(v.req.region, (v.req.out_width, v.req.out_height));
        if let Some(sent) = self.send(v.ticket, v.req.video, v.req.pres_idx, vp, false) {
            self.inflight = Some(Inflight { view: v, sent });
        }
    }

    /// Demande au service courant ; `near` : demande proche.
    fn send(&self, ticket: u64, video: u32, pres: u32, vp: Viewport, near: bool) -> Option<Sent> {
        let svc = self.svc.as_ref()?;
        let decode_idx = svc.src.decode_idx_of(pres);
        let full = decode_idx
            .zip(svc.syntax.as_ref())
            .and_then(|(d, s)| s.seq_size(d).ok().flatten())
            .map(|(w, h)| Size { w, h });
        let rx = if near {
            svc.service.request_near(pres, vp, full)
        } else {
            svc.service.request(pres, vp, full)
        };
        Some(Sent {
            generation: svc.generation,
            ticket,
            video,
            pres,
            decode_idx,
            rx,
        })
    }

    /// Envoie au service les vignettes de l'ensemble encore attendues.
    fn submit_thumbs(&mut self) {
        let Some(t) = &self.thumbs else {
            return;
        };
        let (video, out) = (t.video, t.out);
        let set = t.set.clone();
        if let Err(e) = self.ensure(video) {
            for (_, pres) in &set {
                self.env.log.outcome(video, *pres, Err(e.clone()));
            }
            self.fail_all(set.iter().map(|(t, _)| *t).collect(), &e);
            self.thumbs = None;
            return;
        }
        let pending: Vec<(u64, u32)> = {
            let book = self.shared.lock();
            set.into_iter()
                .filter(|(t, _)| book.is_pending(*t))
                .collect()
        };
        let vp = viewport(None, out);
        for (ticket, pres) in pending {
            if let Some(s) = self.send(ticket, video, pres, vp, true) {
                self.near.push(s);
            }
        }
    }

    fn mode(&self) -> DecodeModeName {
        self.svc.as_ref().map_or(DecodeModeName::Unknown, |s| {
            convert::decode_mode(s.service.mode())
        })
    }

    /// L'image `sent` n'est pas rendue (absente, ou son AU refusée) et peut dépendre d'une image perdue ou abîmée.
    fn missing_reference(&self, sent: &Sent, e: &FrameError) -> Option<ApiError> {
        if !matches!(e, FrameError::Decoder(e) if e.kind == DecodeErrorKind::InvalidData) {
            return None;
        }
        let src = self.media.source(sent.video)?;
        let decode_idx = sent.decode_idx.or_else(|| src.decode_idx_of(sent.pres))?;
        frames::missing_reference(self.media.as_ref(), src.as_ref(), sent.video, decode_idx)
    }

    /// Issue de `sent`, retenue par la session.
    fn outcome(
        &self,
        sent: &Sent,
        r: FrameResult,
    ) -> Result<(FrameDescriptor, Arc<FramePixels>), ApiError> {
        let out = self.rendered(sent, r);
        let result = out.as_ref().map(|(d, _)| d.corrupt).map_err(Clone::clone);
        self.env.log.outcome(sent.video, sent.pres, result);
        out
    }

    fn rendered(
        &self,
        sent: &Sent,
        r: FrameResult,
    ) -> Result<(FrameDescriptor, Arc<FramePixels>), ApiError> {
        let frame = r.map_err(|e| {
            self.missing_reference(sent, &e)
                .unwrap_or_else(|| convert::frame_error(&e, sent.video))
        })?;
        // Une image servie est publiée : son index de décodage est connu (sinon `OutOfRange`).
        let decode_idx = sent
            .decode_idx
            .or_else(|| {
                self.svc
                    .as_ref()
                    .filter(|s| s.video == sent.video)
                    .and_then(|s| s.src.decode_idx_of(frame.pres_idx))
            })
            .ok_or_else(internal)?;
        let d = descriptor(sent.ticket, sent.video, decode_idx, &frame, self.mode());
        Ok((d, Arc::new(FramePixels { frame })))
    }

    fn done_view(&mut self, f: Inflight, r: FrameResult) {
        let outcome = self.outcome(&f.sent, r);
        self.finish(f.view.ticket, outcome);
        // Garde de la barrière lâchée ici, à l'issue.
        drop(f);
    }

    fn done_near(&mut self, i: usize, r: FrameResult) {
        if i >= self.near.len() {
            return;
        }
        let sent = self.near.swap_remove(i);
        if matches!(r, Err(FrameError::Preempted)) {
            // Préemptée par la vue : redemandée si elle est encore attendue.
            if self.shared.lock().is_pending(sent.ticket)
                && let Some(t) = &self.thumbs
            {
                let vp = viewport(None, t.out);
                if let Some(s) = self.send(sent.ticket, sent.video, sent.pres, vp, true) {
                    self.near.push(s);
                }
            }
            return;
        }
        let outcome = self.outcome(&sent, r);
        self.finish(sent.ticket, outcome);
    }

    /// Mode effectif (événement à chaque changement), notifications du décodage,
    /// compteurs.
    fn publish(&mut self) {
        let Some(svc) = &mut self.svc else {
            return;
        };
        let mode = convert::decode_mode(svc.service.mode());
        let stats = (svc.service.stats(), svc.service.readiness());
        let notices = convert::decode_notices(svc.service.take_events());
        let video = svc.video;
        let changed = svc.mode != Some(mode);
        svc.mode = Some(mode);
        {
            let mut book = self.shared.lock();
            book.mode = Some(mode);
            book.stats = Some(stats);
        }
        if changed {
            self.out.emit(Event::DecodeMode {
                session: self.session,
                video,
                mode,
            });
        }
        for notice in notices {
            if let DecodeNotice::FellBackToSoftware { pres_idx, reason } = &notice {
                self.env.log.fallback(Fallback {
                    video,
                    pres_idx: *pres_idx,
                    reason: reason.clone(),
                });
            }
            self.out.emit(Event::Decode {
                session: self.session,
                video,
                notice,
            });
        }
        if changed {
            (self.env.mode_changed)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::ColorMatrixName;
    use ma_decode::{ColorMatrix, ColorSpec, PixelLayout, Planes};

    /// Revue finale de M5 (B5) : une fois la session fermée (`Frames::close_events`, posé par
    /// `Session::close` avant `Closed`), `ma-frames` n'émet plus rien pour elle.
    #[test]
    fn closed_outbox_emits_nothing() {
        let (hub, rx) = EventHub::new();
        let out = Outbox::new(Arc::new(hub), SessionId(1));
        let failed = |t| {
            (
                t,
                FrameOutcome::Failed {
                    error: ApiError::Cancelled,
                },
            )
        };
        out.frames(vec![failed(1)]);
        assert!(matches!(rx.try_recv(), Some(Event::Frame { .. })));
        out.close();
        out.frames(vec![failed(2)]);
        out.emit(Event::DecodeMode {
            session: SessionId(1),
            video: 0,
            mode: DecodeModeName::Software,
        });
        assert_eq!(rx.try_recv(), None);
    }

    #[test]
    fn jump_gops_sets_prefetch_and_cache() {
        let at = |jump_gops| {
            configs(&VideoSettings {
                hw_decode: HwDecode::Auto,
                jump_gops,
            })
        };
        let (p, n) = at(1);
        assert_eq!((p.ahead, p.behind, n.cache_frames), (8, 8, 48));
        let (p, n) = at(3);
        assert_eq!((p.ahead, n.cache_frames), (24, 64));
        let (p, n) = at(4);
        assert_eq!((p.ahead, n.cache_frames), (32, 72));
    }

    #[test]
    fn planes_are_laid_end_to_end() {
        let size = Size { w: 5, h: 3 };
        let frame = DecodedFrame {
            pres_idx: 7,
            viewport: viewport(None, (5, 3)),
            image: Planes {
                layout: PixelLayout::SemiPlanar8,
                size,
                planes: vec![vec![0; 6 * 3], vec![0; 6 * 2]],
                strides: vec![6, 6],
            },
            corrupt: false,
            full: Size { w: 10, h: 6 },
            color: ColorSpec {
                matrix: ColorMatrix::Bt2020Ncl,
                full_range: true,
            },
            blocks: None,
        };
        let d = descriptor(1, 0x100, 9, &frame, DecodeModeName::Software);
        assert_eq!(
            d.planes,
            vec![
                PlaneDesc {
                    width: 5,
                    height: 3,
                    stride: 6,
                    offset: 0,
                    len: 18
                },
                PlaneDesc {
                    width: 3,
                    height: 2,
                    stride: 6,
                    offset: 18,
                    len: 12
                },
            ]
        );
        assert_eq!(d.byte_len, 30);
        // Couleurs de l'image décodée, telles quelles.
        assert_eq!((d.matrix, d.full_range), (ColorMatrixName::Bt2020Ncl, true));
        // Région demandée entière : bornée à l'image réelle.
        assert_eq!(
            d.region,
            ViewRect {
                x: 0,
                y: 0,
                width: 10,
                height: 6
            }
        );
        assert_eq!(
            (d.full_width, d.full_height, d.out_width, d.out_height),
            (10, 6, 5, 3)
        );
        assert_eq!((d.pres_idx, d.decode_idx), (7, 9));
    }

    fn pixels() -> Arc<FramePixels> {
        let size = Size { w: 2, h: 2 };
        Arc::new(FramePixels {
            frame: Arc::new(DecodedFrame {
                pres_idx: 0,
                viewport: viewport(None, (2, 2)),
                image: Planes {
                    layout: PixelLayout::Planar8,
                    size,
                    planes: vec![vec![0; 4]],
                    strides: vec![2],
                },
                corrupt: false,
                full: size,
                color: ColorSpec::resolve(None, None, size.h),
                blocks: None,
            }),
        })
    }

    fn ready(book: &mut Book, t: u64) -> Option<FrameOutcome> {
        let d = descriptor(t, 0, 0, &pixels().frame, DecodeModeName::Software);
        book.finish(t, Ok((d, pixels())))
    }

    #[test]
    fn a_ticket_finishes_once() {
        let mut book = Book::default();
        let t = book.new_ticket(Kind::View);
        assert!(matches!(
            book.finish(t, Err(ApiError::Cancelled)),
            Some(FrameOutcome::Failed { .. })
        ));
        assert!(ready(&mut book, t).is_none());
        assert!(!book.has_pixels(t));
    }

    #[test]
    fn outcomes_are_bounded_but_kept_pixels_stay() {
        let mut book = Book::default();
        let key = |pres| {
            Kind::Thumb(ThumbKey {
                video: 0,
                pres,
                out: (2, 2),
            })
        };
        let kept = book.new_ticket(key(0));
        ready(&mut book, kept);
        for i in 0..2 * OUTCOMES_KEEP {
            let t = book.new_ticket(Kind::View);
            if i % 2 == 0 {
                book.finish(t, Err(ApiError::Cancelled));
            } else {
                ready(&mut book, t);
            }
            // La vignette reste la plus récemment utilisée.
            book.touch(kept);
        }
        assert!(book.slots.len() <= OUTCOMES_KEEP + VIEW_KEEP + 1);
        assert!(
            book.slots.contains_key(&kept),
            "issue d'une vignette gardée"
        );
        assert_eq!(book.view.len(), VIEW_KEEP);
    }

    #[test]
    fn thumbnail_lru_evicts_the_least_recently_used() {
        let mut book = Book::default();
        let mut tickets = Vec::new();
        for pres in 0..=u32::try_from(THUMB_KEEP).unwrap() {
            let key = ThumbKey {
                video: 0,
                pres,
                out: (2, 2),
            };
            let t = book.new_ticket(Kind::Thumb(key));
            book.by_key.insert(key, t);
            ready(&mut book, t);
            if pres == 1 {
                book.touch(tickets[0]);
            }
            tickets.push(t);
        }
        assert_eq!(book.thumbs.len(), THUMB_KEEP);
        // Le 1er a servi après le 2e : le 2e part.
        assert!(book.has_pixels(tickets[0]));
        assert!(!book.has_pixels(tickets[1]));
        assert_eq!(book.by_key.len(), THUMB_KEEP);
    }

    /// Pixels de `bytes` octets en un plan.
    fn sized(bytes: usize) -> Arc<FramePixels> {
        let size = Size { w: 2, h: 2 };
        Arc::new(FramePixels {
            frame: Arc::new(DecodedFrame {
                pres_idx: 0,
                viewport: viewport(None, (2, 2)),
                image: Planes {
                    layout: PixelLayout::Planar8,
                    size,
                    planes: vec![vec![0; bytes]],
                    strides: vec![2],
                },
                corrupt: false,
                full: size,
                color: ColorSpec::resolve(None, None, size.h),
                blocks: None,
            }),
        })
    }

    #[test]
    fn thumbnail_pixels_stay_under_the_byte_budget() {
        let mut book = Book::default();
        let big = THUMB_BYTES / 4 + 1;
        let mut tickets = Vec::new();
        for pres in 0..6 {
            let key = ThumbKey {
                video: 0,
                pres,
                out: (2, 2),
            };
            let t = book.new_ticket(Kind::Thumb(key));
            book.by_key.insert(key, t);
            let d = descriptor(t, 0, 0, &sized(big).frame, DecodeModeName::Software);
            book.finish(t, Ok((d, sized(big))));
            tickets.push(t);
            assert!(
                book.thumb_bytes <= THUMB_BYTES,
                "{} octets",
                book.thumb_bytes
            );
            assert_eq!(
                book.thumb_bytes,
                book.thumbs
                    .values()
                    .map(|th| th.pixels.byte_len())
                    .sum::<usize>()
            );
        }
        // Trois vignettes de plus d'un quart du budget tiennent, pas quatre : les plus anciennes
        // partent, et leur clé avec elles.
        assert_eq!(book.thumbs.len(), 3);
        assert!(tickets[3..].iter().all(|t| book.has_pixels(*t)));
        assert_eq!(book.by_key.len(), 3);
        // Une vignette plus grande que tout le budget reste seule gardée.
        let key = ThumbKey {
            video: 0,
            pres: 99,
            out: (2, 2),
        };
        let t = book.new_ticket(Kind::Thumb(key));
        let huge = sized(THUMB_BYTES + 1);
        let d = descriptor(t, 0, 0, &huge.frame, DecodeModeName::Software);
        book.finish(t, Ok((d, huge)));
        assert_eq!(book.thumbs.len(), 1);
        assert!(book.has_pixels(t));
    }

    #[test]
    fn a_dead_book_fails_every_pending_ticket() {
        let mut book = Book::default();
        let done = book.new_ticket(Kind::View);
        ready(&mut book, done);
        let pending = [book.new_ticket(Kind::View), book.new_ticket(Kind::View)];
        let mut events = book.kill();
        events.sort_by_key(|(t, _)| *t);
        assert!(book.dead);
        assert_eq!(
            events,
            pending
                .iter()
                .map(|t| (*t, FrameOutcome::Failed { error: internal() }))
                .collect::<Vec<_>>()
        );
        assert!(matches!(book.slots[&done].state, State::Done(Ok(_))));
    }
}
