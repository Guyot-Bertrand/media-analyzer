//! Modèle DASH d'un manifeste ouvert ([`DashModel`]) : le MPD lu, son emplacement après
//! redirection, son texte et le classement de ses Representations (variantes vidéo, rendus
//! audio, autres).

use std::collections::HashMap;
use std::sync::Arc;

use ma_dash::{
    AdaptationSet, AddressingKind, ContentKind, DateTime, Finding, LiveWindow, Mpd, MpdType,
    RepRef, Representation, SegmentIter, SegmentRef, Segmenter, resolve_base,
};
use url::Url;

use crate::ott::confine_to;

/// Conteneur des segments d'une Representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    /// ISO BMFF (fMP4, `SegmentBase` d'un MP4).
    Mp4,
    /// `WebM` (`mimeType` effectif de sous-type `webm`) : aucun lecteur, distinct pour ne jamais
    /// passer pour la suite d'un MP4.
    WebM,
    /// MPEG-2 TS : `mimeType` effectif `video/mp2t`, ou MPD d'un profil `mp2t`.
    Mp2t,
}

/// MPD lu à l'ouverture, une fois (jamais relu, `DASH.LIVE.01`).
#[derive(Debug)]
pub struct DashModel {
    pub mpd: Mpd,
    /// Emplacement du MPD **après redirection** : base des `BaseURL` et des segments.
    pub location: Url,
    /// Texte du MPD, décodé (UTF-8, UTF-16, ISO-8859-1) : celui de la vue Manifeste.
    pub text: Arc<str>,
    /// Representations vidéo, dans l'ordre du document, toutes Period confondues : la variante
    /// `n` est `variant_reps[n]`.
    pub variant_reps: Vec<RepRef>,
    /// Representations audio : le rendu `n` est `rendition_reps[n]`.
    pub rendition_reps: Vec<RepRef>,
    /// Texte, images et autres : dans le modèle seulement (sans action d'analyse).
    pub other_reps: Vec<RepRef>,
    /// Chemin (`ElementPath`) de chaque Representation.
    pub(crate) paths: HashMap<String, RepRef>,
}

/// Nature d'une Representation : celle de son `AdaptationSet`, sinon son `mimeType` effectif.
pub(crate) fn rep_kind(a: &AdaptationSet, r: &Representation) -> ContentKind {
    match a.kind {
        ContentKind::Other => match r.mime_type.as_deref().and_then(|m| m.split('/').next()) {
            Some("video") => ContentKind::Video,
            Some("audio") => ContentKind::Audio,
            Some("text") => ContentKind::Text,
            Some("image") => ContentKind::Image,
            _ => ContentKind::Other,
        },
        k => k,
    }
}

/// `*/webm`, paramètres ignorés (`video/webm; codecs=vp9`).
fn is_webm(mime: &str) -> bool {
    let kind = mime.split(';').next().unwrap_or(mime).trim();
    kind.rsplit_once('/')
        .is_some_and(|(_, sub)| sub.eq_ignore_ascii_case("webm"))
}

/// MPD d'un profil `mp2t`.
pub(crate) fn is_mp2t_profile(m: &Mpd) -> bool {
    m.profiles
        .iter()
        .any(|p| p.trim().starts_with("urn:mpeg:dash:profile:mp2t-"))
}

/// Conteneur de `r` ([`DashModel::container`]), `mp2t` valant [`is_mp2t_profile`] : les profils,
/// au nombre que le MPD veut, ne sont lus qu'une fois pour beaucoup de Representations.
pub(crate) fn container_of(mp2t: bool, r: &Representation) -> Container {
    let mime = r.mime_type.as_deref().map(str::trim);
    if mp2t || mime.is_some_and(|m| m.eq_ignore_ascii_case("video/mp2t")) {
        Container::Mp2t
    } else if mime.is_some_and(is_webm) {
        Container::WebM
    } else {
        Container::Mp4
    }
}

impl DashModel {
    /// Classe les Representations de `mpd` lu depuis `location`.
    pub(crate) fn new(mpd: Mpd, location: Url, text: Arc<str>) -> DashModel {
        let mut m = DashModel {
            mpd,
            location,
            text,
            variant_reps: Vec::new(),
            rendition_reps: Vec::new(),
            other_reps: Vec::new(),
            paths: HashMap::new(),
        };
        let idx = |i: usize| u32::try_from(i).unwrap_or(u32::MAX);
        for (pi, p) in m.mpd.periods.iter().enumerate() {
            for (si, a) in p.adaptation_sets.iter().enumerate() {
                for (ri, r) in a.representations.iter().enumerate() {
                    let rep = RepRef {
                        period: idx(pi),
                        set: idx(si),
                        rep: idx(ri),
                    };
                    m.paths.insert(r.pos.path.0.clone(), rep);
                    match rep_kind(a, r) {
                        ContentKind::Video => m.variant_reps.push(rep),
                        ContentKind::Audio => m.rendition_reps.push(rep),
                        _ => m.other_reps.push(rep),
                    }
                }
            }
        }
        m
    }

    /// `AdaptationSet` de la Representation `r`.
    ///
    /// # Panics
    /// Si `r` ne désigne aucune Representation du MPD.
    #[must_use]
    pub fn set(&self, r: RepRef) -> &AdaptationSet {
        &self.mpd.periods[r.period as usize].adaptation_sets[r.set as usize]
    }

    /// Representation désignée par `r`.
    ///
    /// # Panics
    /// Si `r` ne désigne aucune Representation du MPD.
    #[must_use]
    pub fn rep(&self, r: RepRef) -> &Representation {
        &self.set(r).representations[r.rep as usize]
    }

    /// Conteneur des segments de `r` : `Mp2t` si son `mimeType` effectif est `video/mp2t` ou si
    /// le MPD est d'un profil `mp2t`, `WebM` s'il est de sous-type `webm`, sinon `Mp4`.
    #[must_use]
    pub fn container(&self, r: RepRef) -> Container {
        container_of(is_mp2t_profile(&self.mpd), self.rep(r))
    }

    /// Rang de variante de `r` (Representation vidéo), sinon `None`.
    #[must_use]
    pub fn variant_of(&self, r: RepRef) -> Option<u32> {
        self.variant_reps
            .iter()
            .position(|x| *x == r)
            .and_then(|i| u32::try_from(i).ok())
    }

    /// Rang de rendu de `r` (Representation audio), sinon `None`.
    #[must_use]
    pub fn rendition_of(&self, r: RepRef) -> Option<u32> {
        self.rendition_reps
            .iter()
            .position(|x| *x == r)
            .and_then(|i| u32::try_from(i).ok())
    }

    /// Representation que désigne le chemin d'un constat (`Period[0]/AdaptationSet[1]/
    /// Representation[v720]`, ses attributs et ses descendants) ; `None` au-dessus.
    #[must_use]
    pub fn rep_of_path(&self, path: &str) -> Option<RepRef> {
        let mut parts = path.splitn(4, '/');
        let (p, a, r) = (parts.next()?, parts.next()?, parts.next()?);
        let r = r.split(['@', '#']).next().unwrap_or(r);
        self.paths.get(&format!("{p}/{a}/{r}")).copied()
    }

    /// Segments de `r` (calculés à la demande, sans requête), contre [`Self::location`] : toute
    /// URI rendue (segments, init) est déjà confinée ([`Self::confine`], Ruling 11), sûre par
    /// construction.
    ///
    /// # Errors
    /// Ceux de [`ma_dash::segments`].
    pub fn segments(&self, r: RepRef) -> Result<DashSegments, Finding> {
        self.segments_in(&mut self.segmenter(), r)
    }

    /// Calcul des segments de plusieurs Representations, chaque déclaration héritée lue une
    /// fois ([`ma_dash::Segmenter`]).
    #[must_use]
    pub fn segmenter(&self) -> Segmenter<'_> {
        Segmenter::new(&self.mpd, &self.location)
    }

    /// [`Self::segments`] par `sg` (obtenu de [`Self::segmenter`] sur ce modèle).
    ///
    /// # Errors
    /// Ceux de [`ma_dash::segments`].
    pub(crate) fn segments_in(
        &self,
        sg: &mut Segmenter<'_>,
        r: RepRef,
    ) -> Result<DashSegments, Finding> {
        Ok(DashSegments {
            inner: sg.segments(r)?,
            origin: self.location.clone(),
            windowed: false,
            growing: false,
        })
    }

    /// [`Self::segments_in`] au moment `now` d'un direct (`None` : tous) : ceux d'un modèle à
    /// `@duration` sont réduits à sa fenêtre, rendue avec eux (`DASH.LIVE.01`).
    ///
    /// # Errors
    /// Ceux de [`ma_dash::segments`].
    pub fn segments_at(
        &self,
        sg: &mut Segmenter<'_>,
        r: RepRef,
        now: Option<DateTime>,
    ) -> Result<(DashSegments, Option<LiveWindow>), Finding> {
        let mut s = self.segments_in(sg, r)?;
        let window = now
            .filter(|_| s.kind() == AddressingKind::TemplateNumber)
            .and_then(|now| ma_dash::live_window(&self.mpd, r, now));
        if let Some(w) = &window {
            s.inner = s.inner.window(&w.numbers);
            s.windowed = true;
            s.growing = !w.ended;
        }
        Ok((s, window))
    }

    /// Heure à partir de laquelle le dernier segment de `segs` (ceux de `r`) a pu quitter le serveur :
    /// sa fin, au plus celle de la Period, et `timeShiftBufferDepth`. `None` si le MPD ne la donne
    /// pas : sans profondeur, rien n'est censé partir.
    #[must_use]
    pub(super) fn leaves_at(&self, r: RepRef, segs: &DashSegments) -> Option<DateTime> {
        let ast = self.mpd.availability_start_time?;
        let depth = self.mpd.time_shift_buffer_depth?;
        let p = self.mpd.periods.get(r.period as usize)?;
        let (time, d) = segs.inner.time(segs.len().checked_sub(1)?)?;
        let (offset, timescale) = segs.presentation_offset();
        // Au plus 2^65 × 2^30.
        let ticks = i128::from(time) - i128::from(offset) + i128::from(d);
        let end = ticks * 1_000_000_000 / i128::from(timescale.max(1));
        let end = p
            .resolved_duration
            .map_or(end, |d| end.min(i128::from(d.0)));
        let after = i128::from(p.resolved_start.0) + end + i128::from(depth.0);
        Some(DateTime {
            unix_ns: ast.unix_ns.saturating_add(after),
        })
    }

    /// Nature de `r` : celle de son `AdaptationSet`, sinon son `mimeType` effectif.
    ///
    /// # Panics
    /// Si `r` ne désigne aucune Representation du MPD.
    #[must_use]
    pub fn kind(&self, r: RepRef) -> ContentKind {
        rep_kind(self.set(r), self.rep(r))
    }

    /// MPD `type="dynamic"`.
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.mpd.kind == MpdType::Dynamic
    }

    /// URL de base effective de `r` (chaîne des `BaseURL`), **règle d'origine appliquée**.
    #[must_use]
    pub fn base_url(&self, r: RepRef) -> Url {
        self.confine(resolve_base(&self.mpd, r, &self.location))
    }

    /// Règle d'origine (Ruling 11 de M8a) : un MPD lu en HTTP(S) ne désigne que des ressources
    /// HTTP(S). Toute autre URL (`file://`, autre schéma, obtenue par une `BaseURL` absolue ou
    /// par la résolution) devient une URL `REFUSED_SCHEME`, que [`crate::ott::NetResolver`]
    /// refuse sans rien ouvrir (`net-refused`). Un MPD local garde ses URL. Même règle que
    /// [`crate::ott::cited`] (une seule écriture, `confine_to`).
    #[must_use]
    pub fn confine(&self, u: Url) -> Url {
        confine_to(&self.location, u)
    }
}

/// Segments d'une Representation ([`DashModel::segments`]) : ceux de [`ma_dash::SegmentIter`],
/// chaque URI confinée par la règle d'origine.
#[derive(Debug, Clone)]
pub struct DashSegments {
    inner: SegmentIter,
    /// Emplacement du MPD (après redirection), contre lequel la règle d'origine se juge.
    origin: Url,
    /// Fenêtre calculée d'un direct, pas la Period entière ([`DashModel::segments_at`]).
    windowed: bool,
    /// Fenêtre d'une Period pas finie : son dernier segment vient d'être publié.
    growing: bool,
}

impl DashSegments {
    #[must_use]
    pub(crate) fn windowed(&self) -> bool {
        self.windowed
    }

    #[must_use]
    pub(crate) fn growing(&self) -> bool {
        self.growing
    }

    /// Vrai si le 1er segment d'un modèle à `@duration` est aussi celui de la Period.
    #[must_use]
    pub(crate) fn starts_period(&self) -> bool {
        self.inner.room().0 == Some(0)
    }

    /// Durée déclarée du segment `rank`, en unités du `timescale` de
    /// [`Self::presentation_offset`], sans calculer son URI.
    #[must_use]
    pub(crate) fn ticks(&self, rank: u64) -> Option<u64> {
        self.inner.time(rank).map(|(_, d)| d)
    }

    /// Calcul des segments : les adresses qu'il rend ne sont **pas confinées**.
    #[must_use]
    pub(super) fn inner(&self) -> &SegmentIter {
        &self.inner
    }

    /// `u` confinée ; une URI de `ma_dash::INVALID_SCHEME` ne désigne rien et n'est pas un refus.
    fn confine_valid(&self, u: Url) -> Url {
        if u.scheme() == ma_dash::INVALID_SCHEME {
            u
        } else {
            confine_to(&self.origin, u)
        }
    }

    #[must_use]
    pub fn kind(&self) -> AddressingKind {
        self.inner.kind()
    }

    /// Début déclaré du segment `rank`, en nanosecondes depuis le début de la Period (négatif : il
    /// commence avant elle), sans calculer son URI.
    #[must_use]
    pub(crate) fn declared_start(&self, rank: u64) -> Option<i64> {
        let (time, _) = self.inner.time(rank)?;
        let (offset, timescale) = self.inner.presentation_offset();
        let ticks = i128::from(time) - i128::from(offset);
        i64::try_from(ticks * 1_000_000_000 / i128::from(timescale.max(1))).ok()
    }

    /// Vrai si `other` déclare les mêmes débuts, établi sans les comparer.
    #[must_use]
    pub(crate) fn same_timing(&self, other: &DashSegments) -> bool {
        self.len() == other.len() && self.inner.same_timing(&other.inner)
    }

    /// `presentationTimeOffset` et son `timescale`, `SegmentBase` compris.
    #[must_use]
    pub(crate) fn presentation_offset(&self) -> (u64, u64) {
        self.base().map_or_else(
            || self.inner.presentation_offset(),
            |b| {
                let timescale = u64::from(b.timescale.unwrap_or(1).max(1));
                (b.presentation_time_offset.unwrap_or(0), timescale)
            },
        )
    }

    /// Nombre de segments (au plus `ma_dash::MAX_SEGMENTS_PER_REPRESENTATION`).
    #[must_use]
    pub fn len(&self) -> u64 {
        self.inner.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Vrai si la liste a été bornée.
    #[must_use]
    pub fn capped(&self) -> bool {
        self.inner.capped()
    }

    /// Segment d'initialisation (URI confinée, plage) ; plage déclarée inutilisable : URI
    /// `invalid:`, qui ne désigne rien.
    #[must_use]
    pub fn init(&self) -> Option<(Url, Option<ma_dash::ByteRange>)> {
        self.inner.init().map(|(u, r)| (self.confine_valid(u), r))
    }

    /// Fichier d'une Representation `SegmentBase` (`kind() == Base`), URL confinée par la
    /// règle d'origine : celle que lisent `@indexRange` et les références de son `sidx`
    /// ([`crate::ott::read_sidx_index`]). `None` pour un autre adressage.
    #[must_use]
    pub fn file(&self) -> Option<Url> {
        (self.inner.kind() == AddressingKind::Base)
            .then(|| confine_to(&self.origin, self.inner.base_url().clone()))
    }

    /// Déclaration `SegmentBase` effective (`kind() == Base`). Ses URL (`Initialization@sourceURL`)
    /// sont brutes, **non confinées** : n'en lire que les plages ; l'URI d'init est [`Self::init`].
    #[must_use]
    pub fn base(&self) -> Option<&ma_dash::SegmentBaseDecl> {
        self.inner.base()
    }

    /// Position de la déclaration effective (la Representation à défaut).
    #[must_use]
    pub fn anchor(&self) -> ma_dash::Pos {
        self.inner.anchor()
    }

    /// Constats du calcul (`dash-segment-count-capped`, `SegmentURL` fautives).
    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        self.inner.findings()
    }

    /// Constats du calcul, sortis (aucune copie).
    #[must_use]
    pub(crate) fn take_findings(self) -> Vec<Finding> {
        self.inner.into_findings()
    }

    /// Segment de rang `rank`, URI confinée ; celle d'un `SegmentURL` fautif
    /// (`SegmentRef::invalid`) reste `invalid:` : elle ne désigne rien, et n'est pas un refus.
    #[must_use]
    pub fn get(&self, rank: u64) -> Option<SegmentRef> {
        let mut s = self.inner.get(rank)?;
        s.uri = self.confine_valid(s.uri);
        Some(s)
    }

    /// Segments dans l'ordre, URI confinées.
    pub fn iter(&self) -> impl Iterator<Item = SegmentRef> + '_ {
        (0..self.len()).map_while(|k| self.get(k))
    }
}
