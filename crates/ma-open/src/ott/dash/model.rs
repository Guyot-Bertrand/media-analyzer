//! Modèle DASH d'un manifeste ouvert ([`DashModel`]) : le MPD lu, son emplacement après
//! redirection, son texte et le classement de ses Representations (variantes vidéo, rendus
//! audio, autres).

use std::collections::HashMap;
use std::sync::Arc;

use ma_dash::{
    AdaptationSet, ContentKind, Finding, Mpd, RepRef, Representation, SegmentIter, base_url,
};
use url::Url;

use crate::ott::REFUSED_SCHEME;
use crate::ott::shown_url;

/// Conteneur des segments d'une Representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    /// ISO BMFF (fMP4, `SegmentBase` d'un MP4).
    Mp4,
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
    /// le MPD est d'un profil `mp2t`, sinon `Mp4`.
    #[must_use]
    pub fn container(&self, r: RepRef) -> Container {
        let mime = self.rep(r).mime_type.as_deref().map(str::trim);
        let mp2t_profile = self
            .mpd
            .profiles
            .iter()
            .any(|p| p.trim().starts_with("urn:mpeg:dash:profile:mp2t-"));
        if mime.is_some_and(|m| m.eq_ignore_ascii_case("video/mp2t")) || mp2t_profile {
            Container::Mp2t
        } else {
            Container::Mp4
        }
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

    /// Segments de `r` (calculés à la demande, sans requête), contre [`Self::location`]. Toute
    /// URI rendue passe par [`Self::confine`] avant d'être lue.
    ///
    /// # Errors
    /// Ceux de [`ma_dash::segments`].
    pub fn segments(&self, r: RepRef) -> Result<SegmentIter, Finding> {
        ma_dash::segments(&self.mpd, r, &self.location)
    }

    /// URL de base effective de `r` (chaîne des `BaseURL`), **règle d'origine appliquée**.
    #[must_use]
    pub fn base_url(&self, r: RepRef) -> Url {
        self.confine(base_url(&self.mpd, r, &self.location).0)
    }

    /// Règle d'origine (Ruling 11 de M8a) : un MPD lu en HTTP(S) ne désigne que des ressources
    /// HTTP(S). Toute autre URL (`file://`, autre schéma, obtenue par une `BaseURL` absolue ou
    /// par la résolution) devient une URL [`REFUSED_SCHEME`], que [`crate::ott::NetResolver`]
    /// refuse sans rien ouvrir (`net-refused`). Un MPD local garde ses URL.
    ///
    /// # Panics
    /// Jamais : une URL analysée se réécrit toujours sous [`REFUSED_SCHEME`] (chemin opaque).
    #[must_use]
    pub fn confine(&self, u: Url) -> Url {
        let web = |x: &Url| matches!(x.scheme(), "http" | "https");
        if web(&self.location) && !web(&u) {
            // Une URL déjà analysée se réécrit toujours sous ce schéma (chemin opaque).
            return Url::parse(&format!("{REFUSED_SCHEME}:{}", shown_url(&u)))
                .expect("URL refusée bien formée");
        }
        u
    }
}
