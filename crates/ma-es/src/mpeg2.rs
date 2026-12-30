//! MPEG-2 vidéo (ISO/CEI 13818-2), lu par `ma-mpeg2v`.
//!
//! - Nouvelle AU sur `B3` (en-tête de séquence), `B8` (en-tête de GOP) ou `00` (en-tête
//!   d'image) qui suit les tranches (`01` à `AF`) de l'image courante. Chaque image de champ
//!   forme donc sa propre AU.
//! - `picture_coding_type` donne le type ; une I précédée dans la même AU d'un en-tête de
//!   séquence ou de GOP ⇒ `Intra { closed_gop, broken_link }`.
//! - `user_data` (`B2`) qui commence par « GA94 » 0x03 ⇒ `captions` (ATSC A/53).
//! - `picture_coding_extension` : `picture_structure` 1 ⇒ `Top`, 2 ⇒ `Bottom`, 3 ⇒ `Frame`.
//! - Jeux de paramètres : le bloc de séquence (`sequence_header` et les unités d'extension et de
//!   données utilisateur qui le suivent, jusqu'à l'unité suivante d'un autre genre) et l'en-tête
//!   de GOP. Chaque unité est lue, même dans un bloc identique au précédent : la place des
//!   extensions (§6.2.2.2) se suit d'unité en unité. Les fautes d'un bloc (hors `user_data`, voir
//!   ci-dessous) sont retenues jusqu'à
//!   sa fin (la 1re de chaque règle et classe d'unité), et oubliées s'il est identique au
//!   précédent (D4 a).
//! - **Empreinte du bloc** (« identique au précédent ») : `sequence_header` et extensions, sans
//!   les `user_data`. Des données utilisateur qui changent à chaque séquence (horodatage, compteur
//!   d'encodeur) ne font pas un nouveau bloc : ni fautes ré-émises, ni ligne `param_sets` par
//!   séquence. Les fautes d'un `user_data` du bloc ne sont pas retenues avec celles du bloc : elles
//!   sont émises à sa lecture, comme celles d'un `user_data` d'image (règle D4 b), même dans un
//!   bloc identique au précédent. En contrepartie, le bloc stocké garde les `user_data` de sa 1re
//!   réception (l'arbre de l'image montre ceux de son AU).
//! - Les octets d'un bloc sont un préfixe contigu du flux : ils s'arrêtent à la 1re unité
//!   tronquée ou qui atteint `MAX_HEADER_BYTES` octets (`user_data` long ; lue coupée, même si
//!   elle y tient exactement, comme sa relecture et comme un GOP) ou à `MAX_PARAM_SET_BYTES` ;
//!   les unités suivantes ne comptent plus que dans sa taille réelle. L'empreinte, elle, porte
//!   sur chaque extension lue (au plus `MAX_HEADER_BYTES` octets) et sur sa taille réelle.

use ma_bits::Fast;
use ma_core::{ParamKind, PictureType};
use ma_mpeg2v::{Context, Parsed, Unit};

use crate::events::{
    EsEvent, Events, FaultEvent, ParamSetEvent, Received, Sets, fnv1a, fnv1a_more,
};
use crate::framer::{NalKind, NalParser};
use crate::{
    AuMeta, Field, MAX_HEADER_BYTES, MAX_MPEG2_SLICE_BYTES, MAX_PARAM_SET_BYTES, ParamSet,
    RapClass, SyntaxLevel, kept_whole,
};

const PICTURE: u8 = 0x00;
const USER_DATA: u8 = 0xB2;
const SEQUENCE_HEADER: u8 = 0xB3;
const EXTENSION: u8 = 0xB5;
const SEQUENCE_END: u8 = 0xB7;
const GROUP: u8 = 0xB8;

fn is_slice(code: u8) -> bool {
    (0x01..=0xAF).contains(&code)
}

/// Classe d'unité de la règle D4 b : toutes les tranches comptent pour une.
fn class(code: u8) -> u8 {
    if is_slice(code) { 0x01 } else { code }
}

/// Type d'image (table 6-12) ; D (4, MPEG-1) compte comme I.
fn picture_of(picture_coding_type: u8) -> Option<PictureType> {
    match picture_coding_type {
        1 | 4 => Some(PictureType::I),
        2 => Some(PictureType::P),
        3 => Some(PictureType::B),
        _ => None,
    }
}

/// Trames affichées d'une image de `picture_structure` donné (H.262 C.9 à C.12) ; `progressive` :
/// `progressive_sequence`, s'il est connu. 0 : inconnu.
fn display_fields(structure: u8, top_first: bool, repeat: bool, progressive: Option<bool>) -> u8 {
    match (structure, repeat, progressive) {
        (1 | 2, ..) => 1,
        (3, false, _) => 2,
        (3, true, Some(false)) => 3,
        (3, true, Some(true)) => {
            if top_first {
                6
            } else {
                4
            }
        }
        _ => 0,
    }
}

/// Bloc de séquence en cours.
struct Block {
    es_offset: u64,
    /// Octets du flux, codes de début internes compris (au plus `MAX_PARAM_SET_BYTES`).
    bytes: Vec<u8>,
    /// Taille réelle.
    len: u64,
    /// Octets arrêtés : une unité a été tronquée.
    cut: bool,
    /// Empreinte (FNV-1a) et taille réelle du bloc sans ses `user_data`.
    print: u64,
    print_len: u64,
    /// 1re faute de chaque (règle, classe d'unité).
    faults: Vec<FaultEvent>,
}

impl Block {
    fn add_fault(&mut self, f: FaultEvent) {
        let key = (f.fault.rule.def.id, class(f.unit_type));
        if !self
            .faults
            .iter()
            .any(|g| (g.fault.rule.def.id, class(g.unit_type)) == key)
        {
            self.faults.push(f);
        }
    }
}

/// État de l'AU courante.
#[derive(Default)]
struct Au {
    meta: AuMeta,
    picture_seen: bool,
    /// En-tête de séquence ou de GOP vu avant l'en-tête d'image.
    entry: bool,
    gop: Option<(bool, bool)>,
}

pub(crate) struct Mpeg2 {
    ctx: Context,
    level: SyntaxLevel,
    /// Unité du dernier `read` : code, offset, taille réelle, octets gardés, lecture.
    code: u8,
    es_offset: u64,
    len: u64,
    bytes: Vec<u8>,
    parsed: Option<Parsed>,
    block: Option<Block>,
    sets: Sets,
    ev: Events,
    au: Au,
}

impl Default for Mpeg2 {
    fn default() -> Self {
        Self::new(SyntaxLevel::Full)
    }
}

impl Mpeg2 {
    pub(crate) fn new(level: SyntaxLevel) -> Self {
        Self {
            ctx: Context::new(),
            level,
            code: 0,
            es_offset: 0,
            len: 0,
            bytes: Vec::new(),
            parsed: None,
            block: None,
            sets: Sets::new(&[(ParamKind::Mpeg2Sequence, 1), (ParamKind::Mpeg2Gop, 1)]),
            ev: Events::new(level, &[]),
            au: Au::default(),
        }
    }

    /// Jeu reçu (bloc ou GOP) d'empreinte `(hash, len)` : événement et fautes s'il a changé,
    /// rien sinon.
    fn set(
        &mut self,
        kind: ParamKind,
        es_offset: u64,
        bytes: Vec<u8>,
        (hash, len): (u64, u64),
        faults: impl IntoIterator<Item = FaultEvent>,
    ) {
        if self.sets.identical(kind, hash, len, kind) {
            return;
        }
        let r = self.sets.record(Received {
            kind,
            id: 0,
            hash,
            len,
            dep_on: None,
        });
        let queued = self.ev.param_set(ParamSetEvent {
            es_offset,
            serial: r.serial,
            kind,
            id: 0,
            dep: None,
            bytes: bytes.into_boxed_slice(),
        });
        if !queued {
            self.sets.forget(kind, 0);
        }
        for f in faults {
            self.ev.fault(f, class(f.unit_type));
        }
    }

    fn close_block(&mut self) {
        if let Some(b) = self.block.take() {
            self.set(
                ParamKind::Mpeg2Sequence,
                b.es_offset,
                b.bytes,
                (b.print, b.print_len),
                b.faults,
            );
        }
    }

    /// Unité versée dans les événements : bloc de séquence, GOP, ou fautes seules.
    fn unit_events(&mut self) {
        let code = self.code;
        if self.block.is_some() && !matches!(code, EXTENSION | USER_DATA) {
            self.close_block();
        }
        // Lecture mise de côté le temps de verser ses fautes, sans copie.
        let parsed = self.parsed.take();
        let es_offset = self.es_offset;
        let faults = parsed
            .iter()
            .flat_map(|p| p.faults.as_slice())
            .map(|&fault| FaultEvent {
                es_offset,
                stream_byte: u32::try_from(fault.bit / 8).unwrap_or(u32::MAX),
                unit_type: code,
                fault,
            });
        // Unité du bloc gardée sur `MAX_HEADER_BYTES` octets : a pu être coupée, le bloc
        // s'arrête à elle (voir `read`).
        let whole = kept_whole(self.bytes.len(), self.len, MAX_HEADER_BYTES);
        match code {
            SEQUENCE_HEADER => {
                let mut b = Block {
                    es_offset,
                    bytes: self.bytes.clone(),
                    len: self.len,
                    cut: !whole,
                    faults: Vec::new(),
                    print: fnv1a(&self.bytes),
                    print_len: self.len,
                };
                faults.for_each(|f| b.add_fault(f));
                self.block = Some(b);
            }
            EXTENSION | USER_DATA if self.block.is_some() => {
                if let Some(b) = &mut self.block {
                    if !b.cut {
                        let room = MAX_PARAM_SET_BYTES.saturating_sub(b.bytes.len());
                        let unit = [&[0, 0, 1][..], &self.bytes].concat();
                        b.bytes.extend_from_slice(&unit[..unit.len().min(room)]);
                        b.cut = !whole || unit.len() > room;
                    }
                    b.len += 3 + self.len;
                }
                if code == EXTENSION {
                    if let Some(b) = &mut self.block {
                        b.print = fnv1a_more(fnv1a_more(b.print, &[0, 0, 1]), &self.bytes);
                        b.print_len += 3 + self.len;
                        faults.for_each(|f| b.add_fault(f));
                    }
                } else {
                    // Hors de l'empreinte du bloc : ses fautes sont émises comme celles d'un
                    // `user_data` d'image, et non oubliées avec un bloc tenu pour identique.
                    faults.for_each(|f| self.ev.fault(f, class(code)));
                }
            }
            GROUP => {
                let bytes = self.bytes.clone();
                let print = (fnv1a(&bytes), self.len);
                self.set(ParamKind::Mpeg2Gop, es_offset, bytes, print, faults);
            }
            _ => faults.for_each(|f| self.ev.fault(f, class(code))),
        }
        self.parsed = parsed;
    }
}

impl NalParser for Mpeg2 {
    fn four_byte_codes(&self) -> bool {
        false
    }

    fn header_cap(&self, first: u8) -> usize {
        if is_slice(first) {
            MAX_MPEG2_SLICE_BYTES
        } else {
            MAX_HEADER_BYTES
        }
    }

    fn read(&mut self, unit: &[u8], len: u64, es_offset: u64) -> NalKind {
        let code = unit[0];
        self.code = code;
        self.es_offset = es_offset;
        self.len = len;
        self.parsed = None;
        // Les tranches ne servent qu'aux fautes : non lues en `IndexOnly`.
        if !(is_slice(code) && self.level == SyntaxLevel::IndexOnly) {
            // Un GOP, et chaque unité d'un bloc de séquence, se stocke sur `MAX_HEADER_BYTES`
            // octets : à cette taille, la relecture le lit coupé (`for_each_set_unit`, le bloc
            // s'arrêtant à elle), l'indexeur de même (`kept_whole`).
            let stored = match code {
                GROUP | SEQUENCE_HEADER => true,
                EXTENSION | USER_DATA => self.block.as_ref().is_some_and(|b| !b.cut),
                _ => false,
            };
            let whole = if stored {
                kept_whole(unit.len(), len, MAX_HEADER_BYTES)
            } else {
                unit.len() as u64 == len
            };
            self.parsed = Some(self.ctx.parse(unit, whole, &mut Fast));
        }
        if matches!(code, SEQUENCE_HEADER | EXTENSION | USER_DATA | GROUP) {
            self.bytes.clear();
            self.bytes.extend_from_slice(unit);
        }
        match code {
            PICTURE | SEQUENCE_HEADER | GROUP => NalKind::Opener,
            c if is_slice(c) => NalKind::Slice,
            _ => NalKind::Other,
        }
    }

    fn add(&mut self) {
        self.unit_events();
        let unit = self.parsed.as_ref().map(|p| p.unit);
        let seq = self.ctx.sequence();
        let au = &mut self.au;
        match self.code {
            SEQUENCE_HEADER => {
                au.meta.params.insert(ParamSet::SEQ_HEADER);
                au.entry |= !au.picture_seen;
            }
            SEQUENCE_END => au.meta.ends.end_of_seq = true,
            GROUP => {
                au.meta.params.insert(ParamSet::GOP_HEADER);
                if !au.picture_seen {
                    au.entry = true;
                    au.gop = match unit {
                        Some(Unit::Gop {
                            closed_gop,
                            broken_link,
                            ..
                        }) => Some((closed_gop, broken_link)),
                        _ => None,
                    };
                }
            }
            EXTENSION => match unit {
                Some(Unit::SequenceExtension) => au.meta.params.insert(ParamSet::SEQ_EXT),
                Some(Unit::PictureCodingExtension {
                    picture_structure,
                    top_field_first,
                    repeat_first_field,
                    ..
                }) if au.picture_seen => {
                    au.meta.display_fields = display_fields(
                        picture_structure,
                        top_field_first,
                        repeat_first_field,
                        seq.and_then(|s| s.progressive_sequence),
                    );
                    let field = match picture_structure {
                        1 => Some(Field::Top),
                        2 => Some(Field::Bottom),
                        3 => Some(Field::Frame),
                        _ => None,
                    };
                    if let Some(f) = field {
                        au.meta.field = f;
                    }
                }
                _ => {}
            },
            USER_DATA => {
                if let Some(Unit::UserData { captions, .. }) = unit {
                    au.meta.captions |= captions;
                }
            }
            PICTURE if !au.picture_seen => {
                au.picture_seen = true;
                // MPEG-1 : toujours une image entière, sans `picture_coding_extension`.
                au.meta.display_fields = if seq.is_some_and(|s| s.mpeg1) { 2 } else { 0 };
                if let Some(Unit::Picture {
                    picture_coding_type,
                    ..
                }) = unit
                    && let Some(p) = picture_of(picture_coding_type)
                {
                    au.meta.picture = p;
                }
                au.meta.reference = au.meta.picture != PictureType::B;
            }
            _ => {}
        }
    }

    fn start_read(&self, _has_slice: bool) -> bool {
        self.au.picture_seen
    }

    fn take(&mut self) -> AuMeta {
        let au = std::mem::take(&mut self.au);
        self.ev.new_au(false);
        let mut meta = au.meta;
        if au.picture_seen && au.entry && meta.picture == PictureType::I {
            let (closed_gop, broken_link) = au.gop.unwrap_or((false, false));
            meta.rap = RapClass::Intra {
                closed_gop,
                broken_link,
            };
        }
        meta
    }

    fn end(&mut self) {
        self.close_block();
    }

    fn events(&mut self, out: &mut Vec<EsEvent>) {
        self.ev.drain(out);
    }

    fn dropped(&self) -> u64 {
        self.ev.dropped()
    }

    fn access_from(&mut self, at: u64) {
        self.ev.access_from(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_block_is_bounded_and_contiguous() {
        let mut p = Mpeg2::default();
        let sh = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
        p.read(&sh, 9, 0);
        p.add();
        // Extensions fautives répétées : une faute par (règle, classe) gardée.
        for i in 0..1000 {
            p.read(&[EXTENSION, 0x00], 2, 12 + 5 * i);
            p.add();
        }
        let b = p.block.as_ref().expect("bloc");
        assert!(
            !b.faults.is_empty() && b.faults.len() <= 2,
            "{:?}",
            b.faults
        );
        assert_eq!(b.bytes.len(), 9 + 5 * 1000);
        // `user_data` de 5 000 octets, tronqué à la lecture : les octets s'arrêtent là.
        let mut ud = vec![0x11; MAX_HEADER_BYTES];
        ud[0] = USER_DATA;
        p.read(&ud, 5000, 6000);
        p.add();
        p.read(&[USER_DATA, 0x22], 2, 11_003);
        p.add();
        let b = p.block.as_ref().expect("bloc");
        assert_eq!(b.bytes.len(), 9 + 5 * 1000 + 3 + MAX_HEADER_BYTES);
        assert_eq!(b.bytes.last(), Some(&0x11));
        assert_eq!(b.len, 9 + 5 * 1000 + 5003 + 5);
    }

    #[test]
    fn sequence_block_unit_at_the_header_cap_ends_the_block() {
        // Revue finale du lot fix/dette-post-m5 : une unité du bloc gardée sur exactement
        // `MAX_HEADER_BYTES` octets est relue coupée (`for_each_set_unit`, dernière unité du
        // bloc) ; l'indexeur la lit de même coupée (`kept_whole`, comme le GOP) et le bloc
        // s'arrête à elle, pour qu'elle reste la dernière unité stockée.
        let mut p = Mpeg2::default();
        let sh = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
        p.read(&sh, 9, 0);
        p.add();
        let mut ud = vec![0x11; MAX_HEADER_BYTES];
        ud[0] = USER_DATA;
        p.read(&ud, MAX_HEADER_BYTES as u64, 12);
        p.add();
        p.read(
            &[EXTENSION, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00],
            7,
            12 + 3 + 4096,
        );
        p.add();
        let b = p.block.as_ref().expect("bloc");
        assert!(b.cut);
        assert_eq!(b.bytes.len(), 9 + 3 + MAX_HEADER_BYTES);
        assert_eq!(b.len, 9 + 3 + 4096 + 3 + 7);
        // Une unité d'un octet de moins est entière : la suivante s'ajoute au bloc.
        let mut p = Mpeg2::default();
        p.read(&sh, 9, 0);
        p.add();
        ud.pop();
        p.read(&ud, ud.len() as u64, 12);
        p.add();
        p.read(
            &[EXTENSION, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00],
            7,
            12 + 3 + 4095,
        );
        p.add();
        let b = p.block.as_ref().expect("bloc");
        assert!(!b.cut);
        assert_eq!(b.bytes.len(), 9 + 3 + (MAX_HEADER_BYTES - 1) + 3 + 7);
    }

    /// Règle de test, posée sur un `user_data` (aucune règle de `ma-mpeg2v` n'en fait une
    /// aujourd'hui : la charge est opaque).
    static UD_RULE: ma_bits::Rule = ma_bits::Rule {
        def: ma_core::MsgDef {
            id: "syn-test-user-data",
            params: &["clause", "value"],
        },
        clause: "§0",
        severity: ma_core::Severity::Warning,
    };

    /// Lit un bloc de séquence (`sequence_header`, extension, `user_data` de charge `n`) puis
    /// un en-tête de GOP qui le ferme ; `fault` : une faute est posée sur le `user_data`.
    fn block(p: &mut Mpeg2, at: u64, n: u8, fault: bool) {
        let sh = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
        p.read(&sh, 9, at);
        p.add();
        p.read(&[EXTENSION, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00], 7, at + 12);
        p.add();
        p.read(&[USER_DATA, b'T', n], 3, at + 22);
        if fault {
            let mut fast = Fast;
            let mut s = ma_bits::Syntax::new(&[], &mut fast);
            s.fault(&UD_RULE, i64::from(n));
            p.parsed.as_mut().expect("lu").faults = s.faults;
        }
        p.add();
        p.read(&[GROUP, 0x00, 0x08, 0x00], 4, at + 28);
        p.add();
    }

    #[test]
    fn user_data_fault_of_an_unchanged_block_is_reported() {
        // Revue de la branche fix/m4-mineurs : les `user_data` sont hors de l'empreinte du bloc ;
        // leurs fautes, gardées avec celles du bloc, disparaissaient quand le bloc était tenu
        // pour identique au précédent.
        let mut p = Mpeg2::default();
        block(&mut p, 0, 1, false);
        block(&mut p, 100, 2, true);
        let mut ev = Vec::new();
        p.events(&mut ev);
        let blocks = ev
            .iter()
            .filter(|e| matches!(e, EsEvent::ParamSet(s) if s.kind == ParamKind::Mpeg2Sequence))
            .count();
        assert_eq!(blocks, 1, "bloc inchangé");
        let ud: Vec<_> = ev
            .iter()
            .filter_map(|e| match e {
                EsEvent::Fault(f) if f.fault.rule == &UD_RULE => Some((f.es_offset, f.unit_type)),
                _ => None,
            })
            .collect();
        assert_eq!(ud, [(122, USER_DATA)]);
    }

    #[test]
    fn unit_kinds_and_truncated_units() {
        let mut p = Mpeg2::default();
        assert_eq!(p.read(&[USER_DATA], 1, 3), NalKind::Other);
        assert_eq!(p.read(&[0x2A], 1, 3), NalKind::Slice);
        assert_eq!(p.read(&[GROUP, 0, 0], 3, 3), NalKind::Opener);
        // Extension d'image avant tout en-tête d'image : ignorée.
        p.read(&[EXTENSION, 0x8F, 0xFF, 0xF2], 4, 3);
        p.add();
        assert_eq!(p.take().field, Field::Frame);
        assert_eq!(picture_of(0), None);
        assert_eq!(picture_of(4), Some(PictureType::I));
        assert_eq!(p.header_cap(0x01), MAX_MPEG2_SLICE_BYTES);
        assert_eq!(p.header_cap(SEQUENCE_HEADER), MAX_HEADER_BYTES);
    }
}
