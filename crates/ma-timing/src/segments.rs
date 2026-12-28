//! Tronçons : morceaux du flux entre lesquels rien n'est comparé.

/// Tronçons tenus au plus : au-delà, plus rien n'est daté ([`crate::ArrivalMap::capped`]).
pub const MAX_SEGMENTS: usize = 65_536;

/// Ce qui ouvre un tronçon.
///
/// Une rupture donnée au paquet même d'une nouvelle base la nomme : `Loss` ou `Period`, par exemple,
/// peut donc cacher `PcrDiscontinuity` ou `PcrAnomaly`. De deux ruptures données au même paquet,
/// seule la première paraît.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BreakCause {
    /// Début du flux.
    Start,
    /// Nouvelle base de temps annoncée (`discontinuity_indicator`, ou jonction déclarée hors bande).
    PcrDiscontinuity,
    /// Changement du PID du PCR : rien ne dit que la nouvelle horloge continue l'ancienne, et rien
    /// n'annonce une discontinuité de décodage.
    PcrPid,
    /// PCR égal, en recul ou en avance de plus de 10 s sur le précédent, sans annonce.
    PcrAnomaly,
    PtsDiscontinuity,
    /// Paquets perdus.
    Loss,
    /// Changement de Period DASH.
    Period,
    /// Changement de segment d'initialisation.
    Init,
}

impl BreakCause {
    /// Code rangé en base, jamais montré.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            BreakCause::Start => "start",
            BreakCause::PcrDiscontinuity => "pcr-discontinuity",
            BreakCause::PcrPid => "pcr-pid",
            BreakCause::PcrAnomaly => "pcr-anomaly",
            BreakCause::PtsDiscontinuity => "pts-discontinuity",
            BreakCause::Loss => "loss",
            BreakCause::Period => "period",
            BreakCause::Init => "init",
        }
    }
}

/// Morceau du flux, en paquets. Le premier part du paquet 0, même avant tout PCR.
///
/// À une nouvelle base, `first_packet` est le paquet de son premier PCR, mais ses octets 0 à 9 sont
/// encore datés dans le tronçon d'avant ([`crate::ArrivalMap::arrival`]). Sa charge utile, qui suit
/// le PCR, est toujours dans le nouveau.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Segment {
    /// Rang, à partir de 0.
    pub index: u32,
    pub first_packet: u64,
    /// Premier paquet du tronçon suivant ; `None` pour le dernier connu.
    pub end_packet: Option<u64>,
    pub cause: BreakCause,
}

/// Place d'un octet dans le flux : paquet, puis octet de ce paquet.
pub(crate) type Place = (u64, u16);

/// Découpe, au fil de la lecture des PCR.
#[derive(Debug, Clone)]
pub(crate) struct Cuts {
    /// Ruptures données pas encore ouvertes, la prochaine en dernier.
    breaks: Vec<(u64, BreakCause)>,
    list: Vec<Segment>,
    /// Premier octet de chaque tronçon de `list`.
    starts: Vec<Place>,
    /// Premier octet au-delà du plafond.
    capped: Option<Place>,
}

impl Cuts {
    pub(crate) fn new(breaks: &[(u64, BreakCause)]) -> Cuts {
        let mut breaks = breaks.to_vec();
        // Tri stable : au même paquet, la première donnée l'emporte.
        breaks.sort_by_key(|b| b.0);
        breaks.reverse();
        Cuts {
            breaks,
            list: vec![Segment {
                index: 0,
                first_packet: 0,
                end_packet: None,
                cause: BreakCause::Start,
            }],
            starts: vec![(0, 0)],
            capped: None,
        }
    }

    pub(crate) fn list(&self) -> &[Segment] {
        &self.list
    }

    pub(crate) fn into_list(self) -> Vec<Segment> {
        self.list
    }

    pub(crate) fn capped(&self) -> bool {
        self.capped.is_some()
    }

    /// Une perte est donnée, pas encore ouverte, jusqu'au paquet `packet` compris. Lu dans les
    /// ruptures et non dans les tronçons, où une autre cause peut la cacher.
    pub(crate) fn loss_ahead(&self, packet: u64) -> bool {
        self.breaks
            .iter()
            .rev()
            .take_while(|b| b.0 <= packet)
            .any(|b| b.1 == BreakCause::Loss)
    }

    /// Ouvre les ruptures données jusqu'au paquet `packet` compris.
    pub(crate) fn follow(&mut self, packet: u64) {
        while let Some((at, cause)) = self.breaks.pop_if(|b| b.0 <= packet) {
            self.open((at, 0), cause);
        }
    }

    /// Nouvelle base de temps à la place `at`. Une rupture donnée au même paquet ne fait qu'un
    /// tronçon avec elle, et le nomme.
    pub(crate) fn new_base(&mut self, at: Place, cause: BreakCause) {
        if let Some(before) = at.0.checked_sub(1) {
            self.follow(before);
        }
        let given = self.breaks.last().filter(|b| b.0 == at.0);
        self.open(at, given.map_or(cause, |b| b.1));
    }

    /// Sans effet au paquet qui ouvre déjà le dernier tronçon.
    fn open(&mut self, at: Place, cause: BreakCause) {
        let Some(last) = self.list.last_mut() else {
            return;
        };
        if self.capped.is_some() || last.first_packet == at.0 {
            return;
        }
        last.end_packet = Some(at.0);
        if self.list.len() == MAX_SEGMENTS {
            self.capped = Some(at);
            return;
        }
        self.list.push(Segment {
            index: u32::try_from(self.list.len()).expect("plafond sous u32"),
            first_packet: at.0,
            end_packet: None,
            cause,
        });
        self.starts.push(at);
    }

    /// Rang du tronçon de l'octet `at` ; `None` au-delà du plafond.
    pub(crate) fn index_at(&self, at: Place) -> Option<u32> {
        if self.capped.is_some_and(|c| at >= c) {
            return None;
        }
        let i = self.starts.partition_point(|s| *s <= at).checked_sub(1)?;
        self.list.get(i).map(|s| s.index)
    }
}
