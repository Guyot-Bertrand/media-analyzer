//! Constats de `ma-bmff` en messages du rapport : famille `MP4` (MP4.CHECK.01).

use ma_bmff::Finding;
use ma_core::{Family, Message, Param};

/// Constat ⇒ message : famille [`Family::Mp4`], sous-famille `f.sub.name()`, offset `f.offset`
/// (octet virtuel dans une variante), paramètres du constat, puis le contexte : `box` (chemin de
/// la boîte en cause, absent pour un constat du fichier entier), `segment` (rang du segment de la
/// variante ou du fMP4 local, s'il y en a un) ; `decode_idx` si le constat vise un échantillon
/// vidéo indexé (renvoi vers l'image).
pub(crate) fn to_message(f: &Finding, segment: Option<u32>, decode_idx: Option<u32>) -> Message {
    let mut m = Message::new(f.def, f.severity, Family::Mp4, f.sub.name()).at(f.offset);
    for (name, v) in &f.params {
        m = m.param(name, v.clone());
    }
    if !f.path.0.is_empty() {
        m = m.param("box", Param::Text(f.path.to_string()));
    }
    if let Some(s) = segment {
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
        let m = to_message(&f, Some(4), Some(2));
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
            to_message(&top, None, None)
                .params
                .iter()
                .all(|(k, _)| *k != "box")
        );
    }
}
