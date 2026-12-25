//! Service d'images : un fil de travail possède le [`Navigator`], sert les demandes explicites en
//! priorité, puis les demandes « proches » (vignettes), et précharge les images voisines de la
//! dernière demande explicite.
//!
//! Toutes les demandes passent par un canal. Deux compteurs de demandes en attente (explicites,
//! proches) sont consultés par le `cancel` des travaux de moindre priorité : une demande
//! explicite qui arrive préempte, entre deux AU, une demande proche ou un préchargement ; une
//! demande proche préempte le préchargement de l'autre sens. Après chaque demande explicite
//! servie, le fil précharge, pour le même viewport et du plus proche au plus lointain, les images
//! du sens de la navigation ([`prefetch_direction`]), avant toute demande proche, puis celles de
//! l'autre sens. Une demande proche ne déplace ni le centre du préchargement ni son sens. L'état
//! observable (images prêtes, mode, compteurs, événements) est publié dans un état partagé après
//! chaque étape : le lire ne bloque jamais derrière un décodage en cours.

use std::collections::VecDeque;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender, TryRecvError};

use crate::decoder::EventQueue;
use crate::navigator::Purpose;
use crate::{
    DecodeError, DecodeErrorKind, DecodeEvent, DecodeMode, DecodedFrame, Direction, FrameError,
    NavStats, Navigator, Size, Viewport,
};

/// Étendue du préchargement autour de la dernière demande explicite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefetchConfig {
    /// Images préchargées après la demande.
    pub ahead: u32,
    /// Images préchargées avant la demande.
    pub behind: u32,
}

impl Default for PrefetchConfig {
    fn default() -> Self {
        PrefetchConfig {
            ahead: 8,
            behind: 8,
        }
    }
}

/// Images prêtes autour de la dernière demande explicite servie, pour son viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Readiness {
    /// Image de la dernière demande explicite servie.
    pub center: u32,
    /// Images consécutives en cache juste après `center` (au plus `ahead`).
    pub ahead_ready: u32,
    /// Images consécutives en cache juste avant `center` (au plus `behind`).
    pub behind_ready: u32,
}

/// Réponse à une demande d'image.
pub type FrameResult = Result<Arc<DecodedFrame>, FrameError>;

/// Sens du préchargement après la demande explicite `cur`, la précédente servie étant `last` :
/// arrière seulement si `cur` recule de 1 à `max(1, cfg.behind)` images ; tout autre écart (saut
/// avant, saut arrière lointain, première demande) précharge vers l'avant.
pub(crate) fn prefetch_direction(last: Option<u32>, cur: u32, cfg: PrefetchConfig) -> Direction {
    match last.and_then(|l| l.checked_sub(cur)) {
        Some(step) if (1..=cfg.behind.max(1)).contains(&step) => Direction::Backward,
        _ => Direction::Forward,
    }
}

/// Demande d'une image.
struct FrameReq {
    pres_idx: u32,
    vp: Viewport,
    /// Taille d'affichage de la séquence, si l'appelant la connaît ([`Navigator::frame`]).
    full: Option<Size>,
    reply: Sender<FrameResult>,
}

enum Msg {
    Frame(FrameReq),
    /// Demande proche, de la génération `epoch` de [`Shared::near_epoch`].
    Near {
        req: FrameReq,
        epoch: u64,
    },
    Probe {
        reply: Sender<Result<Size, FrameError>>,
    },
}

/// Demande explicite reçue par le fil.
enum Explicit {
    Frame(FrameReq),
    Probe {
        reply: Sender<Result<Size, FrameError>>,
    },
}

/// État publié par le fil après chaque étape.
struct Published {
    readiness: Readiness,
    mode: DecodeMode,
    stats: NavStats,
    events: EventQueue,
}

struct Shared {
    /// Demandes explicites envoyées et pas encore reçues par le fil.
    pending: AtomicUsize,
    /// Demandes proches envoyées et pas encore reçues par le fil.
    near_pending: AtomicUsize,
    /// Demandes explicites envoyées et pas encore répondues ([`FrameService::busy`]).
    outstanding: AtomicUsize,
    /// Génération des demandes proches : [`FrameService::cancel_near`] l'incrémente, ce qui
    /// abandonne les demandes proches des générations précédentes.
    near_epoch: AtomicU64,
    stop: AtomicBool,
    published: Mutex<Published>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Published> {
        self.published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn stopping(&self) -> bool {
        self.stop.load(SeqCst)
    }

    /// Une demande explicite attend (ou le service s'arrête).
    fn explicit_waiting(&self) -> bool {
        self.stopping() || self.pending.load(SeqCst) > 0
    }

    /// Préemption du préchargement : une demande explicite ou proche attend.
    fn preempted(&self) -> bool {
        self.explicit_waiting() || self.near_pending.load(SeqCst) > 0
    }

    /// Demande proche de la génération `epoch` abandonnée.
    fn near_cancelled(&self, epoch: u64) -> bool {
        self.near_epoch.load(SeqCst) != epoch
    }
}

/// Préchargement en cours : images voisines de `center`, du plus proche au plus lointain, d'abord
/// dans le sens `order[0]`. Chaque sens peut être abandonné (fin du fichier).
struct Plan {
    center: u32,
    vp: Viewport,
    /// Taille de séquence donnée avec la demande explicite.
    full: Option<Size>,
    order: [Direction; 2],
    /// Prochaine distance à précharger, par position dans `order`.
    next: [u32; 2],
    /// Distance maximale, par position dans `order`.
    limit: [u32; 2],
}

impl Plan {
    fn new(
        center: u32,
        vp: Viewport,
        full: Option<Size>,
        first: Direction,
        cfg: PrefetchConfig,
    ) -> Plan {
        let limit_of = |d| match d {
            Direction::Forward => cfg.ahead,
            Direction::Backward => cfg.behind,
        };
        let order = match first {
            Direction::Forward => [Direction::Forward, Direction::Backward],
            Direction::Backward => [Direction::Backward, Direction::Forward],
        };
        Plan {
            center,
            vp,
            full,
            order,
            next: [1, 1],
            limit: [limit_of(order[0]), limit_of(order[1])],
        }
    }

    /// Prochaine image à précharger, sans avancer.
    fn peek(&self) -> Option<(u32, Direction)> {
        (0..2).find_map(|i| {
            if self.next[i] == 0 || self.next[i] > self.limit[i] {
                return None;
            }
            let pres = match self.order[i] {
                Direction::Forward => self.center.checked_add(self.next[i]),
                Direction::Backward => self.center.checked_sub(self.next[i]),
            }?;
            Some((pres, self.order[i]))
        })
    }

    /// Reste à précharger dans le sens de la navigation (`order[0]`).
    fn leading(&self) -> bool {
        self.peek().is_some_and(|(_, dir)| dir == self.order[0])
    }

    /// Passe à l'image suivante du sens `dir`.
    fn advance(&mut self, dir: Direction) {
        let i = self.index(dir);
        // 0 marque un sens épuisé (la distance ne peut plus croître).
        self.next[i] = self.next[i].checked_add(1).unwrap_or(0);
    }

    /// Reprend le plan depuis la distance 1 dans les deux sens : les images déjà en cache sont
    /// sautées sans décodage, les autres (évincées entre-temps, ou abandonnées) sont refaites. Un
    /// sens abandonné en fin d'index (`OutOfRange`) est repris lui aussi : pendant l'indexation,
    /// l'index a pu s'allonger depuis ; sinon, la reprise coûte une réponse `OutOfRange`, sans
    /// décodage.
    fn rearm(&mut self) {
        self.next = [1, 1];
    }

    /// Abandonne le sens `dir`.
    fn abandon(&mut self, dir: Direction) {
        let i = self.index(dir);
        self.next[i] = 0;
    }

    fn index(&self, dir: Direction) -> usize {
        usize::from(self.order[0] != dir)
    }
}

impl Iterator for Plan {
    type Item = (u32, Direction);

    fn next(&mut self) -> Option<Self::Item> {
        let item = self.peek();
        if let Some((_, dir)) = item {
            self.advance(dir);
        }
        item
    }
}

/// Service d'images : un fil nommé `ma-decode` possède le [`Navigator`].
///
/// À la destruction, le fil est arrêté (le décodage en cours est interrompu entre deux AU) et
/// attendu.
pub struct FrameService {
    tx: Option<Sender<Msg>>,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl FrameService {
    /// Lance le fil de travail sur `nav`.
    ///
    /// # Panics
    ///
    /// Si le système refuse de créer le fil.
    #[must_use]
    pub fn start(nav: Navigator, cfg: PrefetchConfig) -> FrameService {
        let (tx, rx) = crossbeam_channel::unbounded();
        let worker = Worker::new(nav, cfg, rx);
        let shared = Arc::clone(&worker.shared);
        let handle = std::thread::Builder::new()
            .name("ma-decode".into())
            .spawn(move || worker.run())
            .expect("création du fil ma-decode");
        FrameService {
            tx: Some(tx),
            shared,
            worker: Some(handle),
        }
    }

    /// Demande explicite, bloquante : image `pres_idx` pour le viewport `vp` (`full` : taille de
    /// la séquence de l'image, si l'appelant la connaît ; voir [`Navigator::frame`]).
    pub fn get(
        &self,
        pres_idx: u32,
        vp: Viewport,
        full: Option<Size>,
    ) -> Result<Arc<DecodedFrame>, FrameError> {
        self.request(pres_idx, vp, full)
            .recv()
            .unwrap_or_else(|_| Err(stopped()))
    }

    /// Demande explicite, non bloquante : la réponse arrive sur le canal rendu. Une demande
    /// identique (même image, même viewport, même taille) arrivée pendant le traitement de
    /// celle-ci n'est pas décodée à nouveau : toutes reçoivent la même réponse.
    #[must_use]
    pub fn request(
        &self,
        pres_idx: u32,
        vp: Viewport,
        full: Option<Size>,
    ) -> Receiver<FrameResult> {
        let (reply, rx) = crossbeam_channel::bounded(1);
        self.send(Msg::Frame(FrameReq {
            pres_idx,
            vp,
            full,
            reply,
        }));
        rx
    }

    /// Demande « proche » : servie quand aucune demande explicite n'attend et que le
    /// préchargement dans le sens de la navigation est fait ; préemptée par une demande explicite
    /// (`FrameError::Preempted`) ; ne déplace ni le centre du préchargement ni son sens.
    #[must_use]
    pub fn request_near(
        &self,
        pres_idx: u32,
        vp: Viewport,
        full: Option<Size>,
    ) -> Receiver<FrameResult> {
        let (reply, rx) = crossbeam_channel::bounded(1);
        let epoch = self.shared.near_epoch.load(SeqCst);
        self.send(Msg::Near {
            req: FrameReq {
                pres_idx,
                vp,
                full,
                reply,
            },
            epoch,
        });
        rx
    }

    /// Abandonne les demandes « proches » en attente (leurs récepteurs reçoivent `Preempted`).
    /// Celle en cours de décodage est interrompue entre deux AU.
    pub fn cancel_near(&self) {
        self.shared.near_epoch.fetch_add(1, SeqCst);
    }

    /// Demande explicite en attente ou en cours.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.shared.outstanding.load(SeqCst) > 0
    }

    /// Taille d'affichage de la dernière image décodée par le fil (elle suit les changements de
    /// séquence, ce n'est pas une constante du fichier) ; si aucune ne l'a été, sondée par
    /// [`Navigator::probe_size`]. Bloquante.
    pub fn probe_size(&self) -> Result<Size, FrameError> {
        let (reply, rx) = crossbeam_channel::bounded(1);
        self.send(Msg::Probe { reply });
        rx.recv().unwrap_or_else(|_| Err(stopped()))
    }

    /// Images prêtes autour de la dernière demande explicite servie.
    #[must_use]
    pub fn readiness(&self) -> Readiness {
        self.shared.lock().readiness
    }

    /// Mode effectif du décodeur.
    #[must_use]
    pub fn mode(&self) -> DecodeMode {
        self.shared.lock().mode
    }

    /// Événements émis depuis le dernier appel, au plus [`crate::MAX_PENDING_EVENTS`] (plus un
    /// [`DecodeEvent::Dropped`] en tête si des `CorruptAu` ont été jetés faute de lecteur).
    #[must_use]
    pub fn take_events(&self) -> Vec<DecodeEvent> {
        self.shared.lock().events.take()
    }

    /// Compteurs du navigateur, à la dernière étape terminée.
    #[must_use]
    pub fn stats(&self) -> NavStats {
        self.shared.lock().stats
    }

    fn send(&self, msg: Msg) {
        let explicit = !matches!(msg, Msg::Near { .. });
        let counter = if explicit {
            self.shared.outstanding.fetch_add(1, SeqCst);
            &self.shared.pending
        } else {
            &self.shared.near_pending
        };
        counter.fetch_add(1, SeqCst);
        let sent = self.tx.as_ref().is_some_and(|tx| tx.send(msg).is_ok());
        if !sent {
            // Le fil est arrêté : la réponse ne viendra pas (canal de réponse fermé).
            counter.fetch_sub(1, SeqCst);
            if explicit {
                self.shared.outstanding.fetch_sub(1, SeqCst);
            }
        }
    }
}

impl Drop for FrameService {
    fn drop(&mut self) {
        self.shared.stop.store(true, SeqCst);
        self.tx = None;
        if let Some(handle) = self.worker.take() {
            // Une panique du fil a déjà été signalée ; la propager ici ferait avorter le processus.
            let _ = handle.join();
        }
    }
}

fn stopped() -> FrameError {
    FrameError::Decoder(DecodeError {
        kind: DecodeErrorKind::Internal,
        detail: "service d'images arrêté".into(),
    })
}

/// Fil de travail.
struct Worker {
    nav: Navigator,
    cfg: PrefetchConfig,
    rx: Receiver<Msg>,
    shared: Arc<Shared>,
    /// Demandes explicites reçues, pas encore servies.
    queue: VecDeque<Explicit>,
    /// Demandes proches reçues, pas encore servies, avec leur génération.
    near: VecDeque<(FrameReq, u64)>,
    /// Une demande proche a été servie depuis le dernier réarmement du plan.
    near_served: bool,
    plan: Option<Plan>,
    /// Dernière demande explicite servie.
    last: Option<u32>,
}

impl Worker {
    fn new(nav: Navigator, cfg: PrefetchConfig, rx: Receiver<Msg>) -> Worker {
        let shared = Arc::new(Shared {
            pending: AtomicUsize::new(0),
            near_pending: AtomicUsize::new(0),
            outstanding: AtomicUsize::new(0),
            near_epoch: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            published: Mutex::new(Published {
                readiness: Readiness::default(),
                mode: nav.mode(),
                stats: nav.stats(),
                events: EventQueue::default(),
            }),
        });
        Worker {
            nav,
            cfg,
            rx,
            shared,
            queue: VecDeque::new(),
            near: VecDeque::new(),
            near_served: false,
            plan: None,
            last: None,
        }
    }

    fn run(mut self) {
        while !self.shared.stopping() {
            if let Some(msg) = self.queue.pop_front() {
                self.handle(msg);
                continue;
            }
            // Toute demande arrivée passe avant les travaux de moindre priorité.
            match self.rx.try_recv() {
                Ok(msg) => {
                    self.accept(msg);
                    continue;
                }
                Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) => {}
            }
            // Préchargement dans le sens de la navigation : avant les vignettes. Servie avant,
            // une vignette (décodée le plus souvent depuis son RAP) défait la session du
            // navigateur, et le pas suivant n'est plus en cache (M7, Tâche 5b).
            if self.plan.as_ref().is_some_and(Plan::leading) {
                self.prefetch_step();
                continue;
            }
            if let Some((req, epoch)) = self.near.pop_front() {
                self.serve_near(&req, epoch);
                self.near_served = true;
                continue;
            }
            // File des proches vidée : le plan repart de la cible (images en cache sautées), pour
            // refaire ce que les demandes proches auraient pu défaire.
            if std::mem::take(&mut self.near_served)
                && let Some(plan) = &mut self.plan
            {
                plan.rearm();
            }
            if self.plan.as_ref().is_some_and(|p| p.peek().is_some()) {
                self.prefetch_step();
                continue;
            }
            match self.rx.recv() {
                Ok(msg) => self.accept(msg),
                Err(_) => break,
            }
        }
    }

    /// Range une demande reçue dans sa file.
    fn accept(&mut self, msg: Msg) {
        match msg {
            Msg::Frame(req) => {
                self.shared.pending.fetch_sub(1, SeqCst);
                self.queue.push_back(Explicit::Frame(req));
            }
            Msg::Probe { reply } => {
                self.shared.pending.fetch_sub(1, SeqCst);
                self.queue.push_back(Explicit::Probe { reply });
            }
            Msg::Near { req, epoch } => {
                self.shared.near_pending.fetch_sub(1, SeqCst);
                self.near.push_back((req, epoch));
            }
        }
    }

    /// Fin d'une demande explicite : `n` réponses vont partir ([`FrameService::busy`]).
    fn answered(&self, n: usize) {
        self.shared.outstanding.fetch_sub(n, SeqCst);
    }

    fn handle(&mut self, msg: Explicit) {
        let shared = Arc::clone(&self.shared);
        let cancel = || shared.stopping();
        match msg {
            Explicit::Probe { reply } => {
                let result = self.nav.probe_size(&cancel);
                self.publish();
                self.answered(1);
                let _ = reply.send(result);
            }
            Explicit::Frame(FrameReq {
                pres_idx,
                vp,
                full,
                reply,
            }) => {
                let result = self.nav.frame(pres_idx, vp, full, &cancel);
                let mut replies = vec![reply];
                self.take_duplicates(pres_idx, vp, full, &mut replies);
                if result.is_ok() {
                    let dir = prefetch_direction(self.last, pres_idx, self.cfg);
                    self.last = Some(pres_idx);
                    self.plan = Some(Plan::new(pres_idx, vp, full, dir, self.cfg));
                }
                // Publier avant de répondre : l'appelant qui a sa réponse voit l'état à jour.
                self.publish();
                self.answered(replies.len());
                for reply in replies {
                    let _ = reply.send(result.clone());
                }
            }
        }
    }

    /// Demande proche : abandonnée (`Preempted`) si sa génération est passée ; sinon servie,
    /// préemptée par une demande explicite ou par [`FrameService::cancel_near`].
    fn serve_near(&mut self, req: &FrameReq, epoch: u64) {
        let result = if self.shared.near_cancelled(epoch) {
            Err(FrameError::Preempted)
        } else {
            let shared = Arc::clone(&self.shared);
            let cancel = || shared.explicit_waiting() || shared.near_cancelled(epoch);
            let r = self
                .nav
                .request(req.pres_idx, req.vp, req.full, Purpose::Near, &cancel);
            self.publish();
            r
        };
        let _ = req.reply.send(result);
    }

    /// Retire, en tête des demandes explicites reçues, celles identiques à (`pres_idx`, `vp`,
    /// `full`) et garde leur canal de réponse. Seules les demandes consécutives sont fusionnées,
    /// pour garder l'ordre.
    fn take_duplicates(
        &mut self,
        pres_idx: u32,
        vp: Viewport,
        full: Option<Size>,
        replies: &mut Vec<Sender<FrameResult>>,
    ) {
        while let Ok(msg) = self.rx.try_recv() {
            self.accept(msg);
        }
        while let Some(Explicit::Frame(req)) = self.queue.front() {
            if (req.pres_idx, req.vp, req.full) != (pres_idx, vp, full) {
                break;
            }
            if let Some(Explicit::Frame(req)) = self.queue.pop_front() {
                replies.push(req.reply);
            }
        }
    }

    /// Précharge la prochaine image du plan, sauf si elle est déjà en cache.
    fn prefetch_step(&mut self) {
        let Some(plan) = &mut self.plan else {
            return;
        };
        let Some((pres_idx, dir)) = plan.peek() else {
            return;
        };
        let (vp, full) = (plan.vp, plan.full);
        if self.nav.is_cached(pres_idx, &vp) {
            plan.advance(dir);
            return;
        }
        // Sens de la navigation : seule une demande explicite l'interrompt (les vignettes
        // attendent) ; l'autre sens leur cède.
        let leading = dir == plan.order[0];
        let shared = Arc::clone(&self.shared);
        let result = self
            .nav
            .request(pres_idx, vp, full, Purpose::View(dir), &|| {
                if leading {
                    shared.explicit_waiting()
                } else {
                    shared.preempted()
                }
            });
        match result {
            // Préempté : l'image sera reprise si le plan reste le même (par exemple après un
            // sondage de taille ou une demande proche).
            Err(FrameError::Preempted) => {}
            Err(FrameError::OutOfRange { .. }) => plan.abandon(dir),
            // Une image indécodable ou en erreur n'empêche pas de précharger les suivantes.
            Ok(_) | Err(_) => plan.advance(dir),
        }
        self.publish();
    }

    fn readiness(&self) -> Readiness {
        let Some(plan) = &self.plan else {
            return Readiness::default();
        };
        let count = |limit: u32, step: fn(u32, u32) -> Option<u32>| {
            let mut n = 0;
            while n < limit
                && step(plan.center, n + 1).is_some_and(|p| self.nav.is_cached(p, &plan.vp))
            {
                n += 1;
            }
            n
        };
        Readiness {
            center: plan.center,
            ahead_ready: count(self.cfg.ahead, u32::checked_add),
            behind_ready: count(self.cfg.behind, u32::checked_sub),
        }
    }

    fn publish(&mut self) {
        let readiness = self.readiness();
        let events = self.nav.take_events();
        let mut p = self.shared.lock();
        p.readiness = readiness;
        p.mode = self.nav.mode();
        p.stats = self.nav.stats();
        p.events.extend(events);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::fake::{FAKE_SIZE, FakeFactory, FakeSource, oracle};
    use crate::{AuSource, Direction, MAX_PENDING_EVENTS, ModePref, NavConfig};

    fn small() -> Viewport {
        Viewport::fit(FAKE_SIZE, Size { w: 64, h: 36 })
    }

    fn larger() -> Viewport {
        Viewport::fit(FAKE_SIZE, Size { w: 128, h: 72 })
    }

    fn service_on(src: Arc<dyn AuSource>, factory: FakeFactory) -> FrameService {
        let nav =
            Navigator::new(src, Arc::new(factory), ModePref::Auto, NavConfig::default()).unwrap();
        FrameService::start(nav, PrefetchConfig::default())
    }

    /// Source dont les lectures des AU `gates` attendent [`GatedSource::open`] : une demande en
    /// cours y est observable et arrêtée.
    struct GatedSource {
        inner: FakeSource,
        /// Par AU barrée : (lecture atteinte, barrière ouverte).
        state: Mutex<std::collections::HashMap<u32, (bool, bool)>>,
        changed: std::sync::Condvar,
    }

    impl GatedSource {
        fn new(inner: FakeSource, gates: &[u32]) -> GatedSource {
            GatedSource {
                inner,
                state: Mutex::new(gates.iter().map(|&at| (at, (false, false))).collect()),
                changed: std::sync::Condvar::new(),
            }
        }

        /// Attend au plus `limit` qu'une lecture de l'AU `at` soit arrêtée à sa barrière.
        fn wait_reached(&self, at: u32, limit: Duration) -> bool {
            let g = self.state.lock().unwrap();
            let (g, _) = self
                .changed
                .wait_timeout_while(g, limit, |s| !s[&at].0)
                .unwrap();
            g[&at].0
        }

        fn open(&self, at: u32) {
            self.state.lock().unwrap().get_mut(&at).unwrap().1 = true;
            self.changed.notify_all();
        }

        /// Garde qui ouvre toutes les barrières à sa destruction : à déclarer après le service,
        /// pour qu'une assertion en échec ouvre les barrières avant que `Drop for FrameService`
        /// joigne le fil arrêté à l'une d'elles (sans elle, le test se bloque au lieu d'échouer).
        fn release_on_drop(self: &Arc<Self>) -> OpenAllOnDrop {
            OpenAllOnDrop(Arc::clone(self))
        }
    }

    struct OpenAllOnDrop(Arc<GatedSource>);

    impl Drop for OpenAllOnDrop {
        fn drop(&mut self) {
            // `into_inner` : un verrou empoisonné (panique d'un fil de lecture) ouvre aussi.
            let mut g = self
                .0
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.values_mut().for_each(|gate| gate.1 = true);
            self.0.changed.notify_all();
        }
    }

    impl AuSource for GatedSource {
        fn codec(&self) -> crate::Codec {
            self.inner.codec()
        }
        fn codec_at(&self, decode_idx: u32) -> crate::Codec {
            self.inner.codec_at(decode_idx)
        }
        fn len(&self) -> u32 {
            self.inner.len()
        }
        fn entry(&self, decode_idx: u32) -> Option<crate::FrameEntry> {
            self.inner.entry(decode_idx)
        }
        fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
            self.inner.decode_idx_of(pres_idx)
        }
        fn pts_order(&self) -> crate::PtsOrder {
            self.inner.pts_order()
        }
        fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), ma_core::AuReadError> {
            let mut g = self.state.lock().unwrap();
            if let Some(gate) = g.get_mut(&decode_idx) {
                gate.0 = true;
                self.changed.notify_all();
                let _g = self.changed.wait_while(g, |s| !s[&decode_idx].1).unwrap();
            }
            self.inner.read_au(decode_idx, buf)
        }
    }

    fn service(factory: FakeFactory) -> FrameService {
        service_on(Arc::new(factory.source.clone()), factory)
    }

    fn delayed(src: &FakeSource, ms: u64) -> FakeFactory {
        FakeFactory {
            au_delay: Duration::from_millis(ms),
            ..FakeFactory::new(src)
        }
    }

    fn get(svc: &FrameService, pres: u32, vp: Viewport) -> Arc<DecodedFrame> {
        let f = svc.get(pres, vp, None).unwrap();
        assert_eq!((f.pres_idx, f.viewport), (pres, vp));
        assert_eq!(oracle(&f.image), Some(pres), "oracle de l'image {pres}");
        f
    }

    /// Sonde `cond` toutes les 10 ms pendant au plus `limit`.
    fn wait_until(limit: Duration, cond: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        loop {
            if cond() {
                return true;
            }
            if start.elapsed() > limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn all_ready(svc: &FrameService, center: u32) -> bool {
        svc.readiness()
            == Readiness {
                center,
                ahead_ready: 8,
                behind_ready: 8,
            }
    }

    #[ma_trace::covers("PERF.PREFETCH.01")]
    #[test]
    fn neighbours_ready_after_one_second() {
        let src = FakeSource::closed_gops(10, 24, 2);
        let svc = service(delayed(&src, 2));
        assert_eq!(svc.readiness(), Readiness::default());
        get(&svc, 100, small());
        assert!(
            wait_until(Duration::from_secs(1), || all_ready(&svc, 100)),
            "{:?}",
            svc.readiness()
        );
        // Les voisines sont servies par le cache, sans décodage.
        let before = svc.stats();
        for p in (92..100).chain(101..109) {
            get(&svc, p, small());
        }
        let after = svc.stats();
        assert_eq!(after.cache_hits - before.cache_hits, 16);
    }

    #[ma_trace::covers("PERF.PREFETCH.01")]
    #[test]
    fn explicit_request_preempts_prefetch() {
        let src = FakeSource::closed_gops(220, 24, 2);
        // Référence : durée et AU d'un préchargement complet autour de 100.
        let reference = service(delayed(&src, 20));
        get(&reference, 100, small());
        let aus_before = reference.stats().aus_sent;
        let start = Instant::now();
        assert!(wait_until(Duration::from_secs(10), || all_ready(
            &reference, 100
        )));
        let full_time = start.elapsed();
        let full_aus = reference.stats().aus_sent - aus_before;
        drop(reference);

        let svc = service(delayed(&src, 20));
        get(&svc, 100, small());
        let aus_before = svc.stats().aus_sent;
        let start = Instant::now();
        get(&svc, 5000, small());
        let served = start.elapsed();
        let aus = svc.stats().aus_sent - aus_before;
        assert!(served < full_time, "{served:?} >= {full_time:?}");
        assert!(aus < full_aus, "{aus} AU >= {full_aus} AU");
        // Le préchargement repart autour de la nouvelle demande.
        assert!(wait_until(Duration::from_secs(10), || all_ready(
            &svc, 5000
        )));
    }

    /// Une demande explicite interrompt une étape de préchargement longue entre deux AU, sans
    /// attendre sa fin.
    #[ma_trace::covers("PERF.PREFETCH.01")]
    #[test]
    fn explicit_request_interrupts_long_prefetch_step() {
        let src = FakeSource::closed_gops(220, 24, 2);
        let alone = service(delayed(&src, 20));
        get(&alone, 5000, small());
        let aus_alone = alone.stats().aus_sent;
        drop(alone);

        let svc = service(delayed(&src, 20));
        get(&svc, 97, small());
        // Pas en arrière : la première étape (image 95) repart du RAP 72, soit environ 24 AU.
        get(&svc, 96, small());
        std::thread::sleep(Duration::from_millis(60));
        let aus_before = svc.stats().aus_sent;
        get(&svc, 5000, small());
        let aus = svc.stats().aus_sent - aus_before;
        assert!(
            aus < aus_alone + 15,
            "{aus} AU (seule : {aus_alone}) : l'étape longue n'a pas été interrompue"
        );
    }

    #[test]
    fn zoom_change_restarts_prefetch_on_new_viewport() {
        let src = FakeSource::closed_gops(10, 24, 2);
        let svc = service(delayed(&src, 2));
        get(&svc, 100, small());
        assert!(wait_until(Duration::from_secs(1), || all_ready(&svc, 100)));
        get(&svc, 100, larger());
        assert!(
            wait_until(Duration::from_secs(1), || all_ready(&svc, 100)),
            "{:?}",
            svc.readiness()
        );
        // Les voisines sont prêtes au nouveau zoom.
        for p in [101, 92] {
            let hits = svc.stats().cache_hits;
            get(&svc, p, larger());
            assert_eq!(svc.stats().cache_hits, hits + 1, "image {p}");
        }
    }

    #[test]
    fn gpu_failure_during_prefetch_falls_back_once() {
        let src = FakeSource::closed_gops(10, 24, 2);
        let svc = service(FakeFactory {
            hw_fail_after_receives: Some(12),
            ..delayed(&src, 2)
        });
        get(&svc, 100, small());
        // L'erreur n'a pas encore eu lieu : elle survient pendant le préchargement.
        assert_eq!(svc.mode(), DecodeMode::Hardware);
        // Demande explicite posée pendant le préchargement : elle est en attente ou en cours
        // quand le matériel tombe, et doit être servie, avec la bonne image.
        let pending = svc.request(50, small(), None);
        let f = pending
            .recv()
            .unwrap()
            .expect("la demande explicite est servie malgré la panne");
        assert_eq!((f.pres_idx, oracle(&f.image)), (50, Some(50)));
        assert!(wait_until(Duration::from_secs(1), || svc.mode()
            == DecodeMode::Software));
        get(&svc, 50, small());
        assert!(wait_until(Duration::from_secs(1), || all_ready(&svc, 50)));
        let events = svc.take_events();
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(matches!(
            &events[0],
            DecodeEvent::FellBackToSoftware { reason, .. } if reason.contains("Gpu")
        ));
        assert_eq!(svc.take_events(), []);
    }

    #[test]
    fn drop_stops_worker() {
        let src = FakeSource::closed_gops(10, 24, 2);
        let factory = delayed(&src, 20);
        let shared_src: Arc<dyn AuSource> = Arc::new(src);
        let weak = Arc::downgrade(&shared_src);
        let svc = service_on(shared_src, factory);
        get(&svc, 100, small());
        // Le préchargement est en cours : l'arrêt doit l'interrompre.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            drop(svc);
            tx.send(()).unwrap();
        });
        rx.recv_timeout(Duration::from_secs(1))
            .expect("arrêt du fil en moins de 1 s");
        // Le fil a rendu le navigateur, donc la source.
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn duplicate_request_is_decoded_once() {
        let src = FakeSource::closed_gops(10, 24, 2);
        let svc = service(delayed(&src, 20));
        let first = svc.request(100, small(), None);
        let second = svc.request(100, small(), None);
        let (a, b) = (
            first.recv().unwrap().unwrap(),
            second.recv().unwrap().unwrap(),
        );
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(oracle(&a.image), Some(100));
        assert_eq!(svc.stats().cache_hits, 0);
    }

    #[test]
    fn probe_size_and_errors_are_served() {
        let src = FakeSource::closed_gops(2, 24, 2);
        let svc = service(FakeFactory::new(&src));
        assert_eq!(svc.probe_size(), Ok(FAKE_SIZE));
        assert_eq!(
            svc.get(48, small(), None),
            Err(FrameError::OutOfRange {
                pres_idx: 48,
                len: 48
            })
        );
        // Une erreur ne déplace pas le préchargement.
        get(&svc, 46, small());
        assert!(wait_until(Duration::from_secs(1), || {
            let r = svc.readiness();
            r.center == 46 && r.ahead_ready == 1 && r.behind_ready == 8
        }));
    }

    #[test]
    fn plan_goes_nearest_first_in_navigation_direction() {
        let cfg = PrefetchConfig {
            ahead: 3,
            behind: 2,
        };
        let fwd: Vec<_> = Plan::new(10, small(), None, Direction::Forward, cfg).collect();
        assert_eq!(
            fwd,
            [
                (11, Direction::Forward),
                (12, Direction::Forward),
                (13, Direction::Forward),
                (9, Direction::Backward),
                (8, Direction::Backward),
            ]
        );
        let back: Vec<_> = Plan::new(1, small(), None, Direction::Backward, cfg)
            .map(|(p, _)| p)
            .collect();
        assert_eq!(back, [0, 2, 3, 4]);
        let end: Vec<_> = Plan::new(u32::MAX - 1, small(), None, Direction::Forward, cfg)
            .map(|(p, _)| p)
            .collect();
        assert_eq!(end, [u32::MAX, u32::MAX - 2, u32::MAX - 3]);
    }

    /// Fil de travail sans fil : ses demandes sont servies par `handle`, sans minutage.
    fn bare_worker(src: &FakeSource) -> Worker {
        let nav = Navigator::new(
            Arc::new(src.clone()),
            Arc::new(FakeFactory::new(src)),
            ModePref::Auto,
            NavConfig::default(),
        )
        .unwrap();
        let (_tx, rx) = crossbeam_channel::unbounded();
        Worker::new(nav, PrefetchConfig::default(), rx)
    }

    /// Sert la demande explicite `pres` sur `w`, puis rend la 1re image de son préchargement.
    fn first_prefetch_after(w: &mut Worker, pres: u32) -> Option<(u32, Direction)> {
        let (reply, rx) = crossbeam_channel::bounded(1);
        w.shared.outstanding.fetch_add(1, SeqCst);
        w.handle(Explicit::Frame(FrameReq {
            pres_idx: pres,
            vp: small(),
            full: None,
            reply,
        }));
        let f = rx.recv().unwrap().unwrap();
        assert_eq!(oracle(&f.image), Some(pres));
        w.plan.as_ref().and_then(Plan::peek)
    }

    /// M5 (report M2a) : un saut arrière lointain précharge vers l'avant ; seul un pas arrière
    /// court (au plus `behind` images) précharge d'abord en arrière. Le plan est lu sur le fil de
    /// travail lui-même, sans fil ni minutage (l'ancien test lisait `readiness` au vol : les
    /// voisines déjà en cache, ou un sondage en retard, le faisaient dépendre de la charge).
    #[test]
    fn far_backward_jump_prefetches_forward() {
        let src = FakeSource::closed_gops(30, 24, 2);
        let mut w = bare_worker(&src);
        assert_eq!(
            first_prefetch_after(&mut w, 500),
            Some((501, Direction::Forward))
        );
        assert_eq!(
            first_prefetch_after(&mut w, 100),
            Some((101, Direction::Forward))
        );
        assert_eq!(
            first_prefetch_after(&mut w, 99),
            Some((98, Direction::Backward))
        );
        // Pas arrière de `behind` images : encore en arrière ; d'une de plus : vers l'avant.
        assert_eq!(
            first_prefetch_after(&mut w, 91),
            Some((90, Direction::Backward))
        );
        assert_eq!(
            first_prefetch_after(&mut w, 82),
            Some((83, Direction::Forward))
        );
        // Une demande en erreur ne déplace ni le plan ni la dernière demande servie.
        let (reply, rx) = crossbeam_channel::bounded(1);
        w.shared.outstanding.fetch_add(1, SeqCst);
        w.handle(Explicit::Frame(FrameReq {
            pres_idx: 10_000,
            vp: small(),
            full: None,
            reply,
        }));
        assert!(rx.recv().unwrap().is_err());
        assert_eq!(
            first_prefetch_after(&mut w, 81),
            Some((80, Direction::Backward))
        );
    }

    #[test]
    fn prefetch_direction_follows_short_backward_steps_only() {
        let cfg = PrefetchConfig::default();
        let dir = |last, cur| prefetch_direction(last, cur, cfg);
        assert_eq!(dir(None, 10), Direction::Forward);
        assert_eq!(dir(Some(10), 9), Direction::Backward);
        assert_eq!(dir(Some(10), 2), Direction::Backward);
        assert_eq!(dir(Some(10), 1), Direction::Forward);
        assert_eq!(dir(Some(10), 10), Direction::Forward);
        assert_eq!(dir(Some(10), 11), Direction::Forward);
        // `behind` nul : un pas d'une image reste un pas arrière.
        let none = PrefetchConfig {
            ahead: 8,
            behind: 0,
        };
        assert_eq!(prefetch_direction(Some(10), 9, none), Direction::Backward);
        assert_eq!(prefetch_direction(Some(10), 8, none), Direction::Forward);
    }

    /// M5 (vignettes) : les demandes « proches » cèdent aux demandes explicites, rendent
    /// `Preempted` quand elles sont interrompues ou abandonnées, et ne déplacent pas le
    /// préchargement.
    #[test]
    fn near_requests_yield_to_explicit_ones() {
        let src = FakeSource::closed_gops(220, 24, 2);
        // La lecture de l'AU 25 (2e GOP, celui de la 2e proche) attend la demande explicite ;
        // celle de l'AU 49 (3e GOP, celui de la 3e proche) attend la fin des constats sur les
        // proches non finies (revue de la Tâche 4 : sans elle, un fil de test en retard voyait
        // toutes les proches finies).
        let gated = Arc::new(GatedSource::new(src.clone(), &[25, 49]));
        let svc = service_on(Arc::clone(&gated) as Arc<dyn AuSource>, delayed(&src, 5));
        // Détruite avant `svc` : ouvre les barrières si une assertion échoue.
        let _open_all = gated.release_on_drop();
        assert!(!svc.busy());
        let near: Vec<_> = (0..20)
            .map(|i| svc.request_near(i * 24 + 12, small(), None))
            .collect();
        let first = near[0].recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(oracle(&first.unwrap().image), Some(12));
        // La 2e proche est en cours (arrêtée dans la lecture de l'AU 25) quand la demande
        // explicite arrive : déterministe, quelle que soit la charge (revue de la Tâche 5).
        assert!(
            gated.wait_reached(25, Duration::from_secs(5)),
            "2e proche jamais lancée"
        );
        let explicit = svc.request(3000, small(), None);
        assert!(svc.busy());
        gated.open(25);
        let f = explicit.recv().unwrap().unwrap();
        assert_eq!((f.pres_idx, oracle(&f.image)), (3000, Some(3000)));
        assert!(!svc.busy());
        // La 3e proche est en cours, arrêtée dans la lecture de l'AU 49 : pas finie.
        assert!(
            gated.wait_reached(49, Duration::from_secs(5)),
            "3e proche jamais lancée"
        );
        // Avant `cancel_near` : la proche interrompue a déjà sa réponse `Preempted`, et les
        // proches ne sont pas toutes finies.
        let early: Vec<_> = near[1..].iter().map(|rx| rx.try_recv().ok()).collect();
        assert!(
            early
                .iter()
                .flatten()
                .any(|r| r == &Err(FrameError::Preempted)),
            "aucune proche préemptée avant cancel_near : {early:?}"
        );
        assert!(
            early.iter().any(Option::is_none),
            "les proches ont toutes fini"
        );
        svc.cancel_near();
        gated.open(49);
        let mut served = 1;
        for ((i, rx), got) in (1u32..).zip(&near[1..]).zip(early) {
            let result = got.unwrap_or_else(|| rx.recv_timeout(Duration::from_secs(5)).unwrap());
            match result {
                Ok(f) => {
                    assert_eq!(
                        (f.pres_idx, oracle(&f.image)),
                        (i * 24 + 12, Some(i * 24 + 12))
                    );
                    served += 1;
                }
                Err(e) => assert_eq!(e, FrameError::Preempted, "proche {i}"),
            }
        }
        assert!(served < 20, "{served}");
        assert_eq!(svc.readiness().center, 3000);
        assert!(wait_until(Duration::from_secs(5), || all_ready(&svc, 3000)));
        // Seule, une demande proche est servie, sans déplacer le préchargement.
        let f = svc.request_near(10, small(), None).recv().unwrap().unwrap();
        assert_eq!(oracle(&f.image), Some(10));
        assert_eq!(svc.readiness().center, 3000);
    }

    /// Vignette de bande : petit viewport distinct de celui de la vue.
    fn thumb() -> Viewport {
        Viewport::fit(FAKE_SIZE, Size { w: 32, h: 18 })
    }

    /// Revue de la Tâche 4 : une bande de vignettes (demandes proches) ne défait pas le
    /// préchargement de la vue. Les vignettes n'entrent pas dans le cache du navigateur (elles
    /// n'évincent rien) et le plan est réarmé quand la file des proches se vide.
    #[test]
    fn near_requests_do_not_undo_the_prefetch() {
        let src = FakeSource::closed_gops(220, 24, 2);
        let svc = service(delayed(&src, 1));
        get(&svc, 100, small());
        assert!(wait_until(Duration::from_secs(5), || all_ready(&svc, 100)));
        let near: Vec<_> = (0..60)
            .map(|i| svc.request_near(i * 24 + 5, thumb(), None))
            .collect();
        for (i, rx) in (0u32..).zip(&near) {
            let f = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
            assert_eq!((f.pres_idx, f.viewport), (i * 24 + 5, thumb()));
            assert_eq!(oracle(&f.image), Some(i * 24 + 5));
        }
        let aus = svc.stats().aus_sent;
        assert!(
            wait_until(Duration::from_secs(5), || all_ready(&svc, 100)),
            "{:?}",
            svc.readiness()
        );
        // Rien à refaire : les images préchargées sont restées en cache.
        assert_eq!(svc.stats().aus_sent, aus);
        let hits = svc.stats().cache_hits;
        get(&svc, 101, small());
        assert_eq!(svc.stats().cache_hits, hits + 1);
    }

    /// M7, Tâche 5b : une vignette déjà en file quand la vue est servie attend le préchargement
    /// dans le sens de la navigation. Servie avant, son décodage (le plus souvent depuis le RAP)
    /// défaisait la session du navigateur : au pas suivant, l'image n'était plus préchargée.
    #[test]
    fn near_requests_wait_for_the_prefetch_ahead() {
        let src = FakeSource::closed_gops(220, 24, 2);
        // RAP de la vignette 2000, loin de la vue : seule la vignette le lit.
        let rap = src.decode_idx_of(1992).unwrap();
        let gated = Arc::new(GatedSource::new(src.clone(), &[rap]));
        let svc = service_on(
            Arc::clone(&gated) as Arc<dyn AuSource>,
            FakeFactory::new(&src),
        );
        let _open_all = gated.release_on_drop();
        let view = svc.request(100, small(), None);
        let near = svc.request_near(2000, thumb(), None);
        assert!(
            gated.wait_reached(rap, Duration::from_secs(5)),
            "vignette jamais lancée"
        );
        // Le fil est arrêté dans la 1re lecture de la vignette : rien d'autre n'avance.
        let at_thumb = svc.readiness();
        gated.open(rap);
        let f = view.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(oracle(&f.image), Some(100));
        let t = near.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!((t.pres_idx, oracle(&t.image)), (2000, Some(2000)));
        assert_eq!(
            (at_thumb.center, at_thumb.ahead_ready),
            (100, 8),
            "vignette décodée avant le préchargement de la vue : {at_thumb:?}"
        );
    }

    /// Mineur de revue de M5 : `near_requests_do_not_undo_the_prefetch` passe sans réarmement
    /// (les vignettes n'entrent pas dans le cache, rien n'est à refaire). Ici, la demande proche
    /// fait tomber le décodeur matériel : le repli logiciel vide le cache, et seul le plan réarmé
    /// quand la file des proches se vide refait les voisines de la vue.
    #[test]
    fn near_request_that_empties_the_cache_rearms_the_prefetch() {
        let src = FakeSource::closed_gops(220, 24, 2);
        // RAP de la vignette 2000 : son envoi au matériel échoue (`Gpu`), loin de la vue.
        let rap = src.decode_idx_of(1992).unwrap();
        let svc = service(FakeFactory {
            hw_fail_on_send: Some(rap),
            ..delayed(&src, 1)
        });
        get(&svc, 100, small());
        assert!(wait_until(Duration::from_secs(5), || all_ready(&svc, 100)));
        assert_eq!(svc.mode(), DecodeMode::Hardware);
        let f = svc
            .request_near(2000, thumb(), None)
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(oracle(&f.image), Some(2000));
        assert_eq!(svc.mode(), DecodeMode::Software, "repli : cache vidé");
        assert!(
            wait_until(Duration::from_secs(5), || all_ready(&svc, 100)),
            "voisines non refaites : {:?}",
            svc.readiness()
        );
    }

    /// Source dont seules les `visible` premières images sont publiées (indexation en cours).
    struct GrowingSource {
        inner: FakeSource,
        visible: AtomicUsize,
    }

    impl GrowingSource {
        fn visible(&self) -> u32 {
            u32::try_from(self.visible.load(SeqCst)).unwrap()
        }
    }

    impl AuSource for GrowingSource {
        fn codec(&self) -> crate::Codec {
            self.inner.codec()
        }
        fn codec_at(&self, decode_idx: u32) -> crate::Codec {
            self.inner.codec_at(decode_idx)
        }
        fn len(&self) -> u32 {
            self.visible().min(self.inner.len())
        }
        fn entry(&self, decode_idx: u32) -> Option<crate::FrameEntry> {
            (decode_idx < self.len())
                .then(|| self.inner.entry(decode_idx))
                .flatten()
        }
        fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
            self.inner
                .decode_idx_of(pres_idx)
                .filter(|&d| d < self.len())
        }
        fn pts_order(&self) -> crate::PtsOrder {
            self.inner.pts_order()
        }
        fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), ma_core::AuReadError> {
            self.inner.read_au(decode_idx, buf)
        }
    }

    /// Mineur de revue de M5 (« le réarmement relance aussi des sens `OutOfRange` ») : voulu.
    /// Pendant l'indexation, le sens avant abandonné à la fin de l'index est repris au réarmement
    /// une fois l'index allongé ; sans l'index allongé, la reprise coûte une réponse
    /// `OutOfRange` par sens, sans décodage.
    #[test]
    fn rearmed_plan_retakes_the_end_once_the_index_grows() {
        let inner = FakeSource::closed_gops(10, 24, 0);
        let src = Arc::new(GrowingSource {
            inner: inner.clone(),
            visible: AtomicUsize::new(110),
        });
        let svc = service_on(Arc::clone(&src) as Arc<dyn AuSource>, delayed(&inner, 1));
        get(&svc, 105, small());
        // Sens avant abandonné à 110 (hors de l'index publié) : 106 à 109 prêtes.
        let partial = Readiness {
            center: 105,
            ahead_ready: 4,
            behind_ready: 8,
        };
        assert!(
            wait_until(Duration::from_secs(5), || svc.readiness() == partial),
            "{:?}",
            svc.readiness()
        );
        src.visible.store(240, SeqCst);
        // Une demande proche servie réarme le plan quand la file des proches se vide.
        let f = svc.request_near(5, thumb(), None).recv().unwrap().unwrap();
        assert_eq!(oracle(&f.image), Some(5));
        assert!(
            wait_until(Duration::from_secs(5), || all_ready(&svc, 105)),
            "{:?}",
            svc.readiness()
        );
    }

    /// Le plan réarmé refait les images préchargées qui ont quitté le cache.
    #[test]
    fn rearmed_plan_skips_cached_frames_and_redoes_the_others() {
        let cfg = PrefetchConfig {
            ahead: 2,
            behind: 1,
        };
        let mut plan = Plan::new(10, small(), None, Direction::Forward, cfg);
        assert_eq!(plan.by_ref().count(), 3);
        assert_eq!(plan.peek(), None);
        plan.rearm();
        assert_eq!(plan.collect::<Vec<_>>().len(), 3);
    }

    #[test]
    fn service_events_are_bounded() {
        let src = FakeSource::closed_gops(1, 1001, 0).with_corrupt((1..=1000).collect());
        let svc = service(FakeFactory::new(&src));
        assert!(svc.get(1000, small(), None).is_err());
        assert!(svc.get(999, small(), None).is_err());
        let events = svc.take_events();
        assert_eq!(events.len(), MAX_PENDING_EVENTS + 1);
        assert!(
            matches!(events[0], DecodeEvent::Dropped { count } if count > 744),
            "{:?}",
            events[0]
        );
    }

    #[test]
    fn backward_navigation_prefetches_behind_first() {
        let src = FakeSource::closed_gops(10, 24, 2);
        let svc = service(delayed(&src, 2));
        get(&svc, 101, small());
        get(&svc, 100, small());
        assert!(wait_until(Duration::from_secs(1), || all_ready(&svc, 100)));
    }
}
