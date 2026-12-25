//! Constats de `ma-bmff` en messages du rapport : famille `MP4` (MP4.CHECK.01).

use std::collections::{HashMap, HashSet};

use ma_bmff::Finding;
use ma_core::{Family, Message, Param};

/// Pistes telles que les messages les nomment : un constat de `ma-bmff` porte le `track_ID` de son
/// fichier, qu'un nouvel init peut avoir changé ou donné à une autre piste.
pub(crate) struct TrackNames<'a> {
    /// Pistes du `moov` du film (identifiants publics).
    pub(crate) declared: &'a HashSet<u32>,
    /// Depuis un nouvel init : `track_ID` du fichier ⇒ identifiant public de la piste qui le prend ;
    /// `None` : ce sont les mêmes.
    pub(crate) public: Option<&'a HashMap<u32, u32>>,
}

impl TrackNames<'_> {
    /// Piste publique de `track_ID` `id` ; `None` si aucune ne le prend.
    fn public_of(&self, id: u32) -> Option<u32> {
        self.public.map_or(Some(id), |m| m.get(&id).copied())
    }

    /// Valeur affichée du paramètre `name` : `track` et `other_track` sous leur identifiant public
    /// (celui du fichier si aucune piste ne le prend), les autres telles quelles.
    fn param(&self, name: &str, v: &Param) -> Param {
        if let ("track" | "other_track", Param::UInt(id)) = (name, v)
            && let Some(public) = u32::try_from(*id).ok().and_then(|id| self.public_of(id))
        {
            return Param::UInt(u64::from(public));
        }
        v.clone()
    }
}

/// Constat ⇒ message : famille [`Family::Mp4`], sous-famille `f.sub.name()`, offset `f.offset`
/// (octet virtuel dans une variante), paramètres du constat, puis le contexte : `box` (chemin de
/// la boîte en cause, absent pour un constat du fichier entier), `segment` (rang du segment de la
/// variante ou du fMP4 local, s'il y en a un : `segment`, sinon celui du constat) ;
/// `decode_idx` si le constat vise un échantillon vidéo indexé (renvoi vers l'image). Pistes sous
/// leur identifiant public (`names`) ; piste du message ([`Message::track`]) si elle est déclarée
/// (pistes du `moov` : un `track_ID` forgé dans un fragment ne contourne pas la sourdine).
pub(crate) fn to_message(
    f: &Finding,
    segment: Option<u32>,
    decode_idx: Option<u32>,
    names: &TrackNames<'_>,
) -> Message {
    let mut m = Message::new(f.def, f.severity, Family::Mp4, f.sub.name()).at(f.offset);
    if let Some(t) = f
        .track
        .and_then(|t| names.public_of(t))
        .filter(|t| names.declared.contains(t))
    {
        m = m.on_track(t);
    }
    for (name, v) in &f.params {
        m = m.param(name, names.param(name, v));
    }
    if !f.path.0.is_empty() {
        m = m.param("box", Param::Text(f.path.to_string()));
    }
    if let Some(s) = segment.or(f.segment) {
        m = m.param("segment", Param::UInt(u64::from(s)));
    }
    if let Some(d) = decode_idx {
        m = m.frame(d);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_bmff::{BoxPath, SubFamily, messages::MP4_SAMPLE_OUT_OF_FILE};
    use ma_core::Severity;

    fn film(declared: &HashSet<u32>) -> TrackNames<'_> {
        TrackNames {
            declared,
            public: None,
        }
    }

    /// Après un nouvel init qui échange les `track_ID` 1 et 2 et n'associe pas le 3 : pistes du
    /// message et de ses paramètres sous l'identifiant public ; la piste 3 garde sa valeur, sans
    /// rattachement, même si le film avait une piste 3.
    #[test]
    fn renumbered_tracks_are_named_by_their_public_id() {
        let declared = HashSet::from([1, 2, 3]);
        let public = HashMap::from([(1, 2), (2, 1)]);
        let names = TrackNames {
            declared: &declared,
            public: Some(&public),
        };
        let message = |track: u32, other: u64| {
            let mut f = Finding::new(
                &ma_bmff::messages::MP4_SAMPLE_OVERLAP,
                Severity::Error,
                SubFamily::Samples,
                0,
                BoxPath::default(),
            )
            .param("track", Param::UInt(u64::from(track)))
            .param("sample", Param::UInt(1))
            .param("other_track", Param::UInt(other));
            f.track = Some(track);
            let m = to_message(&f, None, None, &names);
            let values: Vec<Param> = m.params.iter().map(|(_, v)| v.clone()).collect();
            (m.track, values)
        };
        let uints = |v: [u64; 3]| v.map(Param::UInt).to_vec();
        assert_eq!(message(1, 2), (Some(2), uints([2, 1, 1])));
        assert_eq!(message(2, 3), (Some(1), uints([1, 1, 3])));
        assert_eq!(message(3, 1), (None, uints([3, 1, 2])));
    }

    #[test]
    fn finding_becomes_an_mp4_message() {
        let mut f = Finding::new(
            &MP4_SAMPLE_OUT_OF_FILE,
            Severity::Error,
            SubFamily::Samples,
            1234,
            BoxPath(vec![(*b"moov", 0), (*b"trak", 1)]),
        )
        .param("track", Param::UInt(70_000))
        .param("sample", Param::UInt(3));
        f.track = Some(70_000);
        // Piste inconnue du film (forgée dans un fragment) : pas de piste de message.
        assert_eq!(
            to_message(&f, None, None, &film(&HashSet::new())).track,
            None
        );
        let m = to_message(&f, Some(4), Some(2), &film(&HashSet::from([70_000])));
        assert_eq!(m.track, Some(70_000));
        assert_eq!(m.family, Family::Mp4);
        assert_eq!(m.sub_family, "Samples");
        assert_eq!((m.offset, m.decode_idx, m.pid), (Some(1234), Some(2), None));
        let p = |n: &str| {
            m.params
                .iter()
                .find(|(k, _)| *k == n)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(p("box"), Some(Param::Text("moov/trak[1]".into())));
        assert_eq!(p("segment"), Some(Param::UInt(4)));
        assert_eq!(p("track"), Some(Param::UInt(70_000)));
        // Constat du fichier entier : pas de `box`.
        let top = Finding::new(
            &MP4_SAMPLE_OUT_OF_FILE,
            Severity::Error,
            SubFamily::Structure,
            0,
            BoxPath::default(),
        );
        assert!(
            to_message(&top, None, None, &film(&HashSet::new()))
                .params
                .iter()
                .all(|(k, _)| *k != "box")
        );
    }
}
