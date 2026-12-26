//! Messages du moteur : un identifiant Fluent et des paramètres typés, jamais de phrase.

use crate::Cause;

/// Gravité d'un message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// Famille de rapport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    File,
    Transport,
    Video,
    Decode,
    /// Contrôles ETSI TR 101 290 (sous-famille : priorité de l'indicateur, « p1 » ou « p2 »).
    Tr101290,
    /// Syntaxe vidéo (sous-famille : la norme, « h264 », « hevc » ou « mpeg2 »).
    Syntax,
    /// Manifestes HLS (sous-famille : « Parsing » pour la lecture et la syntaxe, `ma-hls`).
    Hls,
    /// Fichiers ISO BMFF : MP4, MOV, fMP4 (sous-familles « Structure », « Samples »,
    /// « Fragments », « Cmaf », `ma-bmff`) ; le paramètre `track` d'un message est sa piste.
    Mp4,
    /// Manifestes MPEG-DASH (sous-familles « Mpd », « Period », « Addressing »,
    /// « `SegmentTimeline` », « Profile », « Reachability », « Alignment », « Declared »,
    /// « Events », « Protection », « Live », `ma_dash::sub`) ; le paramètre de contexte `path`
    /// d'un message est le chemin de l'élément du MPD en cause.
    Dash,
}

/// Valeur de paramètre. `Text` ne porte que des noms normatifs ou des chemins, jamais de phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Param {
    Int(i64),
    UInt(u64),
    Pid(u16),
    Text(String),
}

/// Origine de l'heure d'arrivée d'un paquet. Aujourd'hui toujours estimée d'après les PCR
/// (`ma_ts::ArrivalClock`, débit médian) : l'horodatage d'un TS de 192 octets n'est pas lu.
/// D'autres origines (« lue dans le fichier ») viendront plus tard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArrivalSource {
    /// Extrapolée d'après les PCR.
    Estimated,
}

/// Paramètres de contexte réservés : ils situent un message (renvoi vers une ligne de manifeste,
/// une variante, un segment) sans faire partie de sa phrase. Tout message les accepte sans les
/// déclarer dans [`MsgDef::params`] ; les catalogues ne les citent pas (`check_catalog` les
/// ignore) et Fluent ignore une variable non citée.
///
/// - `playlist` : playlist du manifeste, `"master"`, `"variant:<n>"` ou `"rendition:<n>"` ;
/// - `line` : ligne de cette playlist (à partir de 1) ;
/// - `variant` : rang de la variante ;
/// - `rendition` : rang du rendu (message d'un MPD situé dans une Representation audio) ;
/// - `segment` : rang du segment dans la variante ;
/// - `uri` : URI de la ressource en cause ;
/// - `reconstructed` : l'élément vient d'une reconstitution, pas du manifeste ;
/// - `box` : chemin de la boîte ISO BMFF en cause (« `moov/trak[1]/mdia` », `ma_bmff::BoxPath`),
///   renvoi vers l'arbre des boîtes ;
/// - `path` : chemin de l'élément du MPD en cause (« `Period[0]/AdaptationSet[1]` »,
///   `ma_dash::ElementPath`), renvoi vers la vue Manifeste.
pub const CONTEXT_PARAMS: &[&str] = &[
    "playlist",
    "line",
    "variant",
    "rendition",
    "segment",
    "uri",
    "reconstructed",
    "box",
    "path",
];

/// Déclaration d'un message : identifiant Fluent (`[a-z][a-z0-9-]*`) et noms de variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MsgDef {
    pub id: &'static str,
    pub params: &'static [&'static str],
}

/// Message émis par le moteur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: &'static str,
    pub severity: Severity,
    pub family: Family,
    pub sub_family: &'static str,
    pub offset: Option<u64>,
    pub pid: Option<u16>,
    pub decode_idx: Option<u32>,
    /// Numéro du paquet (rang dans le fichier, à partir de 0).
    pub packet: Option<u64>,
    /// Programme concerné.
    pub program: Option<u16>,
    /// Instant d'arrivée du paquet, en ticks de 27 MHz ([`crate::TICKS_PER_SECOND`]).
    pub arrival: Option<i64>,
    /// Origine de l'heure d'arrivée dont dépend le contrôle qui a levé ce message ; `None` si le
    /// contrôle ne dépend pas de l'heure d'arrivée (posée par l'observateur qui lève le message).
    pub arrival_source: Option<ArrivalSource>,
    /// Occurrence qui a provoqué celle-ci.
    pub cause: Option<Cause>,
    /// Piste MP4 du message (F3 de M8b) : posée par le lecteur pour une piste **déclarée** dans
    /// le `moov` seulement (un `track_ID` lu dans un fragment et inconnu du film n'en est pas
    /// une) ; colonne `track` du rapport et clé de sourdine. Le paramètre `track` de la phrase
    /// est indépendant.
    pub track: Option<u32>,
    pub params: Vec<(&'static str, Param)>,
    declared: &'static [&'static str],
}

impl Message {
    #[must_use]
    pub fn new(
        def: &MsgDef,
        severity: Severity,
        family: Family,
        sub_family: &'static str,
    ) -> Message {
        Message {
            id: def.id,
            severity,
            family,
            sub_family,
            offset: None,
            pid: None,
            decode_idx: None,
            packet: None,
            program: None,
            arrival: None,
            arrival_source: None,
            cause: None,
            track: None,
            params: Vec::new(),
            declared: def.params,
        }
    }

    /// Ajoute un paramètre ; le nom doit être déclaré dans `MsgDef::params` ou être un paramètre
    /// de contexte ([`CONTEXT_PARAMS`]) (vérifié en debug).
    #[must_use]
    pub fn param(mut self, name: &'static str, v: Param) -> Message {
        debug_assert!(
            self.declared.contains(&name) || CONTEXT_PARAMS.contains(&name),
            "paramètre `{name}` non déclaré pour le message `{}`",
            self.id
        );
        self.params.push((name, v));
        self
    }

    /// Ligne de manifeste (paramètres de contexte `playlist` et `line`) : renvoi vers la vue
    /// Manifeste. `playlist` : `"master"`, `"variant:<n>"` ou `"rendition:<n>"`.
    #[must_use]
    pub fn at_manifest(self, playlist: &str, line: u32) -> Message {
        self.param("playlist", Param::Text(playlist.to_owned()))
            .param("line", Param::UInt(u64::from(line)))
    }

    /// L'élément vient d'une reconstitution (paramètre de contexte `reconstructed`, valeur
    /// `"true"`), pas du manifeste.
    #[must_use]
    pub fn reconstructed(self) -> Message {
        self.param("reconstructed", Param::Text("true".to_owned()))
    }

    /// Défaut de continuité (CC, PCR, PTS) levé à une limite qui touche un segment reconstitué
    /// (`soft_boundaries`) : une discontinuité a pu disparaître avec la fenêtre du manifeste.
    /// Une erreur devient un avertissement, et le message porte `reconstructed` (« discontinuité
    /// éventuellement non déclarée : segment reconstitué »).
    #[must_use]
    pub fn at_soft_boundary(mut self) -> Message {
        if self.severity == Severity::Error {
            self.severity = Severity::Warning;
        }
        self.reconstructed()
    }

    /// Piste MP4 déclarée du message ([`Message::track`]).
    #[must_use]
    pub fn on_track(mut self, track: u32) -> Message {
        self.track = Some(track);
        self
    }

    /// Position (octet) dans le fichier.
    #[must_use]
    pub fn at(mut self, offset: u64) -> Message {
        self.offset = Some(offset);
        self
    }

    #[must_use]
    pub fn pid(mut self, pid: u16) -> Message {
        self.pid = Some(pid);
        self
    }

    /// Image concernée (ordre de décodage).
    #[must_use]
    pub fn frame(mut self, decode_idx: u32) -> Message {
        self.decode_idx = Some(decode_idx);
        self
    }

    /// Numéro du paquet (rang dans le fichier).
    #[must_use]
    pub fn packet(mut self, n: u64) -> Message {
        self.packet = Some(n);
        self
    }

    /// Programme concerné.
    #[must_use]
    pub fn program(mut self, p: u16) -> Message {
        self.program = Some(p);
        self
    }

    /// Instant d'arrivée, en ticks de 27 MHz.
    #[must_use]
    pub fn arrival(mut self, t: i64) -> Message {
        self.arrival = Some(t);
        self
    }

    /// Le contrôle qui lève ce message dépend de l'heure d'arrivée, estimée d'après les PCR.
    #[must_use]
    pub fn estimated(mut self) -> Message {
        self.arrival_source = Some(ArrivalSource::Estimated);
        self
    }

    /// Occurrence cause.
    #[must_use]
    pub fn cause(mut self, c: Cause) -> Message {
        self.cause = Some(c);
        self
    }
}

/// Destinataire des messages.
pub trait MessageSink: Send {
    fn push(&mut self, m: Message);
}

/// Collecteur en mémoire.
#[derive(Debug, Default)]
pub struct VecSink {
    pub messages: Vec<Message>,
}

impl MessageSink for VecSink {
    fn push(&mut self, m: Message) {
        self.messages.push(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Indicator;

    const DEF: MsgDef = MsgDef {
        id: "ts-cc-gap",
        params: &["expected", "got"],
    };

    #[test]
    fn message_builder_keeps_params_and_position() {
        let m = Message::new(&DEF, Severity::Warning, Family::Transport, "continuity")
            .param("expected", Param::UInt(3))
            .param("got", Param::UInt(5))
            .at(188)
            .pid(256)
            .frame(7);
        assert_eq!(m.id, "ts-cc-gap");
        assert_eq!(m.severity, Severity::Warning);
        assert_eq!(m.family, Family::Transport);
        assert_eq!(m.sub_family, "continuity");
        assert_eq!(
            (m.offset, m.pid, m.decode_idx),
            (Some(188), Some(256), Some(7))
        );
        assert_eq!(
            m.params,
            vec![("expected", Param::UInt(3)), ("got", Param::UInt(5))]
        );
        let mut sink = VecSink::default();
        sink.push(m.clone());
        assert_eq!(sink.messages, vec![m]);
    }

    #[test]
    fn message_builder_keeps_tr_positions() {
        let plain = Message::new(&DEF, Severity::Error, Family::Tr101290, "p1");
        assert_eq!(
            (plain.packet, plain.program, plain.arrival, plain.cause),
            (None, None, None, None)
        );
        let cause = Cause::indicator(Indicator::SyncLoss, 1_002);
        let m = plain
            .packet(1_010)
            .program(3)
            .arrival(-27_000_000)
            .cause(cause);
        assert_eq!(m.family, Family::Tr101290);
        assert_eq!(
            (m.packet, m.program, m.arrival, m.cause),
            (Some(1_010), Some(3), Some(-27_000_000), Some(cause))
        );
    }

    #[test]
    fn context_params_need_no_declaration() {
        let m = Message::new(&DEF, Severity::Error, Family::Hls, "Parsing")
            .param("expected", Param::UInt(1))
            .at_manifest("variant:2", 14)
            .param("segment", Param::UInt(3));
        assert_eq!(
            m.params,
            vec![
                ("expected", Param::UInt(1)),
                ("playlist", Param::Text("variant:2".into())),
                ("line", Param::UInt(14)),
                ("segment", Param::UInt(3)),
            ]
        );
    }

    #[test]
    fn soft_boundary_downgrades_errors_only() {
        let e = Message::new(&DEF, Severity::Error, Family::Tr101290, "p1").at_soft_boundary();
        assert_eq!(e.severity, Severity::Warning);
        assert_eq!(
            e.params,
            vec![("reconstructed", Param::Text("true".into()))]
        );
        let w = Message::new(&DEF, Severity::Warning, Family::Tr101290, "p2").at_soft_boundary();
        assert_eq!(w.severity, Severity::Warning);
        let i = Message::new(&DEF, Severity::Info, Family::Hls, "Variant").at_soft_boundary();
        assert_eq!(i.severity, Severity::Info);
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "non déclaré")]
    fn undeclared_params_still_panic_in_debug() {
        let _ = Message::new(&DEF, Severity::Error, Family::Hls, "Parsing")
            .param("bogus", Param::UInt(1));
    }

    #[test]
    fn estimated_marks_the_arrival_source() {
        let plain = Message::new(&DEF, Severity::Error, Family::Tr101290, "p1");
        assert_eq!(plain.arrival_source, None);
        assert_eq!(
            plain.estimated().arrival_source,
            Some(ArrivalSource::Estimated)
        );
    }
}
