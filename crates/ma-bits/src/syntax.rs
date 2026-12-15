//! Enregistrement de la syntaxe lue : mode rapide (rien) ou arbre aplati ; fautes par champ.

use crate::reader::{BitError, BitReader};
use crate::rules;
use ma_core::{Interp, MsgDef, Severity};
use std::ops::Range;

/// Valeur d'un champ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    U(u64),
    S(i64),
    Flag(bool),
    /// Champ non détaillé (`slice_data`, charge d'une SEI listée).
    Opaque,
}

/// Règle de contrôle : son message a toujours les paramètres `["clause", "value"]`.
#[derive(Debug, PartialEq, Eq)]
pub struct Rule {
    pub def: MsgDef,
    /// Section de la norme (« H.264 §7.4.2.1.1 »).
    pub clause: &'static str,
    pub severity: Severity,
}

/// Règle violée par un champ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    pub rule: &'static Rule,
    /// Début du champ fautif, en bits depuis le début de l'unité.
    pub bit: u64,
    pub value: i64,
}

/// Nombre de fautes gardées par unité ; les suivantes sont seulement comptées.
pub const MAX_FAULTS: usize = 16;

/// Fautes d'une unité : tableau fixe, sans allocation.
#[derive(Debug, Clone, Eq)]
pub struct Faults {
    /// Seules les `len` premières cases comptent (voir `PartialEq`).
    items: [Fault; MAX_FAULTS],
    len: u8,
    dropped: u32,
}

impl Default for Faults {
    fn default() -> Self {
        Self {
            items: [Fault {
                rule: &rules::TRUNCATED,
                bit: 0,
                value: 0,
            }; MAX_FAULTS],
            len: 0,
            dropped: 0,
        }
    }
}

impl PartialEq for Faults {
    /// Fautes gardées et nombre de fautes perdues ; les cases inutilisées sont ignorées.
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice() && self.dropped == other.dropped
    }
}

impl Faults {
    #[must_use]
    pub fn as_slice(&self) -> &[Fault] {
        &self.items[..usize::from(self.len)]
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Fautes non gardées, au-delà de [`MAX_FAULTS`].
    #[must_use]
    pub fn dropped(&self) -> u32 {
        self.dropped
    }

    fn push(&mut self, f: Fault) {
        if let Some(slot) = self.items.get_mut(usize::from(self.len)) {
            *slot = f;
            self.len += 1;
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}

/// Indices d'un champ ou d'un groupe (`offset_for_ref_frame[i]`) : au plus 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Idx {
    v: [u32; 3],
    len: u8,
}

impl Idx {
    /// Garde les trois premiers indices.
    #[must_use]
    pub fn new(idx: &[u32]) -> Self {
        let mut r = Self::default();
        for (slot, &i) in r.v.iter_mut().zip(idx) {
            *slot = i;
            r.len += 1;
        }
        r
    }

    #[must_use]
    pub fn as_slice(&self) -> &[u32] {
        &self.v[..usize::from(self.len)]
    }
}

/// Observateur de la lecture. Générique (pas `dyn`) pour que `Fast` soit
/// entièrement optimisé.
pub trait Recorder {
    fn enter(&mut self, name: &'static str, bit: u64);
    fn exit(&mut self, bit: u64, error: Option<&'static Rule>);
    fn field(&mut self, name: &'static str, bit: u64, len: u32, value: Value);
    /// Indices du prochain champ ou groupe (`offset_for_ref_frame[i]`).
    #[inline]
    fn index(&mut self, idx: &[u32]) {
        let _ = idx;
    }
    /// Interprétation du dernier champ.
    #[inline]
    fn interp(&mut self, i: Interp) {
        let _ = i;
    }
    /// Marque le dernier champ, ou le groupe ouvert s'il n'a encore aucun champ.
    #[inline]
    fn fault(&mut self, rule: &'static Rule) {
        let _ = rule;
    }
    /// Marque le dernier champ déjà lu qui commence au bit `bit` (contrôle qui attend la suite
    /// de la syntaxe).
    #[inline]
    fn fault_at(&mut self, rule: &'static Rule, bit: u64) {
        let _ = (rule, bit);
    }
}

/// Mode « rapide » : ne mémorise rien.
#[derive(Debug, Default, Clone, Copy)]
pub struct Fast;

impl Recorder for Fast {
    #[inline(always)]
    fn enter(&mut self, _: &'static str, _: u64) {}
    #[inline(always)]
    fn exit(&mut self, _: u64, _: Option<&'static Rule>) {}
    #[inline(always)]
    fn field(&mut self, _: &'static str, _: u64, _: u32, _: Value) {}
}

/// Nœud de l'arbre syntaxique aplati (ordre de lecture, parent avant enfants).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxNode {
    pub name: &'static str,
    pub idx: Idx,
    pub bit_offset: u64,
    pub bit_len: u64,
    /// `None` pour un groupe.
    pub value: Option<Value>,
    pub interp: Option<Interp>,
    /// Règle violée par le champ, ou étiquette d'un groupe traversé par une erreur de lecture.
    pub error: Option<&'static Rule>,
    /// Indices dans `TreeRecorder::nodes` de **tout le sous-arbre** (enfants
    /// directs et descendants) ; toujours contigu, vide pour une feuille.
    pub children: Range<u32>,
}

/// Nœuds d'un arbre d'unité au plus ([`TreeRecorder::default`]) : environ 8 Mo. Certains
/// lecteurs donnent un nœud par bit tant qu'il reste des données (compteur hors plage non
/// borné par la norme lue, `layer_id_included_flag` d'un VPS) ; sans borne, une unité hostile
/// de 1 Mio donnait 8 millions de nœuds. Un SPS ou une tranche réels en comptent quelques
/// centaines.
pub const MAX_UNIT_NODES: usize = 65_536;

/// Nom de la feuille opaque qui couvre la suite d'une unité dont l'arbre atteint sa borne
/// ([`TreeRecorder::with_limit`]).
pub const CAPPED_LEAF: &str = "not_detailed_data";

/// Mode « détaillé » : arbre aplati.
///
/// **Borne** : au plus `limit` nœuds. Le nœud qui la dépasserait est remplacé par une
/// feuille opaque [`CAPPED_LEAF`], qui s'étend à chaque champ lu ensuite : les feuilles
/// couvrent toujours les bits lus, et la lecture (valeurs, fautes, fin) est inchangée. Les
/// groupes ouverts après la borne ne sont pas notés ; une faute posée ensuite marque la
/// feuille opaque (la première garde sa règle).
///
/// La feuille appartient au groupe noté le plus intérieur ouvert quand elle est créée. Quand
/// ce groupe se ferme, elle se ferme avec lui, et le champ lu ensuite ouvre une nouvelle
/// feuille opaque dans le groupe englobant (ou hors de tout groupe) : tout nœud reste contenu
/// dans son parent. L'arbre compte donc au plus `limit` nœuds plus une feuille, plus une par
/// groupe noté ouvert à la borne (sa profondeur, au plus `limit`).
#[derive(Debug)]
pub struct TreeRecorder {
    pub nodes: Vec<SyntaxNode>,
    limit: usize,
    /// Indice de la dernière feuille opaque, une fois la borne atteinte.
    capped: Option<usize>,
    /// La dernière feuille opaque est fermée (son groupe s'est fermé) : le prochain nœud en
    /// ouvre une nouvelle.
    leaf_closed: bool,
    /// Groupes ouverts ; `None` pour un groupe ouvert au-delà de la borne.
    open: Vec<Option<usize>>,
    /// Indices du prochain nœud.
    idx: Idx,
    /// Dernier nœud créé (champ ou groupe), cible de `fault`.
    last: Option<usize>,
    /// Dernier champ, cible de `interp`.
    last_field: Option<usize>,
    /// Règles posées par `fault` sur un groupe (avant son premier champ), dans l'ordre : un
    /// nœud ne garde que la dernière dans `error`, celles-ci les gardent toutes.
    pub group_rules: Vec<(u32, &'static Rule)>,
}

fn idx32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl Default for TreeRecorder {
    fn default() -> Self {
        Self::with_limit(MAX_UNIT_NODES)
    }
}

impl TreeRecorder {
    /// Arbre d'au plus `limit` nœuds, plus les feuilles opaques de la borne : une, et une de
    /// plus par groupe noté encore ouvert quand la borne est atteinte (au plus `limit` + 1 +
    /// cette profondeur ; avec `limit` nul, aucun groupe n'est noté : une seule feuille).
    #[must_use]
    pub fn with_limit(limit: usize) -> Self {
        Self {
            nodes: Vec::new(),
            limit,
            capped: None,
            leaf_closed: false,
            open: Vec::new(),
            idx: Idx::default(),
            last: None,
            last_field: None,
            group_rules: Vec::new(),
        }
    }

    /// Vrai si la borne a été atteinte : la fin de l'unité est une feuille [`CAPPED_LEAF`].
    #[must_use]
    pub fn is_capped(&self) -> bool {
        self.capped.is_some()
    }

    /// Ajoute un nœud ; `None` au-delà de la borne (le nœud est compté dans la feuille opaque).
    fn push(
        &mut self,
        name: &'static str,
        bit: u64,
        bit_len: u64,
        value: Option<Value>,
    ) -> Option<usize> {
        let i = self.nodes.len();
        let idx = std::mem::take(&mut self.idx);
        if let Some(c) = self.capped
            && !self.leaf_closed
        {
            self.cover(c, bit, bit_len, value.is_some());
            return None;
        }
        if i >= self.limit {
            // Feuille opaque : la suite de l'unité, à partir de ce nœud.
            self.nodes.push(SyntaxNode {
                name: CAPPED_LEAF,
                idx: Idx::default(),
                bit_offset: bit,
                bit_len: 0,
                value: Some(Value::Opaque),
                interp: None,
                error: None,
                children: idx32(i + 1)..idx32(i + 1),
            });
            self.capped = Some(i);
            self.leaf_closed = false;
            self.last = Some(i);
            self.cover(i, bit, bit_len, value.is_some());
            return None;
        }
        self.nodes.push(SyntaxNode {
            name,
            idx,
            bit_offset: bit,
            bit_len,
            value,
            interp: None,
            error: None,
            children: idx32(i + 1)..idx32(i + 1),
        });
        self.last = Some(i);
        Some(i)
    }

    /// Étend la feuille opaque `c` jusqu'à la fin d'un champ non noté ; plus de cible pour
    /// `interp`.
    fn cover(&mut self, c: usize, bit: u64, bit_len: u64, field: bool) {
        self.last_field = None;
        if field {
            let n = &mut self.nodes[c];
            n.bit_len = n.bit_len.max((bit + bit_len).saturating_sub(n.bit_offset));
        }
    }
}

impl Recorder for TreeRecorder {
    fn enter(&mut self, name: &'static str, bit: u64) {
        // Un groupe au-delà de la borne n'est pas noté : `None` sur la pile.
        let i = self.push(name, bit, 0, None);
        self.open.push(i);
    }

    fn exit(&mut self, bit: u64, error: Option<&'static Rule>) {
        if let Some(Some(i)) = self.open.pop() {
            let end = idx32(self.nodes.len());
            let n = &mut self.nodes[i];
            n.bit_len = bit.saturating_sub(n.bit_offset);
            // Une faute déjà marquée sur le groupe (sans champ) est gardée.
            if error.is_some() {
                n.error = error;
            }
            n.children.end = end;
            // Groupe noté : ouvert avant la borne, il porte la feuille opaque, qui se ferme
            // avec lui.
            self.leaf_closed = self.capped.is_some();
        }
    }

    fn field(&mut self, name: &'static str, bit: u64, len: u32, value: Value) {
        if let Some(i) = self.push(name, bit, u64::from(len), Some(value)) {
            self.last_field = Some(i);
        }
    }

    fn index(&mut self, idx: &[u32]) {
        self.idx = Idx::new(idx);
    }

    fn interp(&mut self, i: Interp) {
        if let Some(n) = self.last_field.and_then(|k| self.nodes.get_mut(k)) {
            n.interp = Some(i);
        }
    }

    fn fault(&mut self, rule: &'static Rule) {
        if let Some(k) = self.last {
            let capped = self.capped == self.last;
            if let Some(n) = self.nodes.get_mut(k) {
                // La feuille opaque de la borne garde la première règle posée sur la suite.
                if !capped || n.error.is_none() {
                    n.error = Some(rule);
                }
                if n.value.is_none() && self.group_rules.len() < MAX_FAULTS {
                    self.group_rules.push((idx32(k), rule));
                }
            }
        }
    }

    fn fault_at(&mut self, rule: &'static Rule, bit: u64) {
        if let Some(n) = self
            .nodes
            .iter_mut()
            .rev()
            .find(|n| n.value.is_some() && n.bit_offset == bit)
        {
            n.error = Some(rule);
        }
    }
}

/// Lecteur de syntaxe nommée : un `BitReader`, un observateur et les fautes relevées.
///
/// **Contrat** : une erreur de lecture (`Truncated`, `ExpGolombTooLong`) ne pousse sa faute
/// que par [`Syntax::group`], le groupe le plus interne qu'elle traverse. Tout lecteur d'unité
/// enveloppe donc sa syntaxe dans un `group`, faute de quoi l'erreur n'est pas relevée dans
/// `faults`. `fault` et `stop` poussent la leur directement.
///
/// Une lecture qui échoue efface les indices posés par [`Syntax::at`] : ils ne passent pas au
/// champ suivant quand l'appelant rattrape l'erreur.
pub struct Syntax<'a, 'r, R: Recorder> {
    pub bits: BitReader<'a>,
    pub rec: &'r mut R,
    pub faults: Faults,
    /// Faux si `data` n'est que le début de l'unité (`partial`).
    whole: bool,
    /// Début du dernier champ lu ou du dernier groupe ouvert : position d'une faute.
    last_bit: u64,
    /// Dernière erreur de lecture déjà poussée : les groupes englobants ne la repoussent pas.
    reported: Option<BitError>,
}

impl<'a, 'r, R: Recorder> Syntax<'a, 'r, R> {
    pub fn new(data: &'a [u8], rec: &'r mut R) -> Self {
        Self {
            bits: BitReader::new(data),
            rec,
            faults: Faults::default(),
            whole: true,
            last_bit: 0,
            reported: None,
        }
    }

    /// `data` est le début d'une unité plus longue : la fin des données n'est pas une faute.
    pub fn partial(data: &'a [u8], rec: &'r mut R) -> Self {
        Self {
            whole: false,
            ..Self::new(data, rec)
        }
    }
}

impl<R: Recorder> Syntax<'_, '_, R> {
    #[inline]
    fn record(&mut self, name: &'static str, at: u64, len: u32, value: Value) {
        self.last_bit = at;
        self.rec.field(name, at, len, value);
    }

    #[inline]
    pub fn u(&mut self, name: &'static str, n: u32) -> Result<u64, BitError> {
        let at = self.bits.bit_pos();
        let v = self.bits.u(n).inspect_err(|_| self.rec.index(&[]))?;
        self.record(name, at, n, Value::U(v));
        Ok(v)
    }

    /// Entier signé de `n` bits en complément à deux (`i(n)`, `time_offset`).
    pub fn i(&mut self, name: &'static str, n: u32) -> Result<i64, BitError> {
        let at = self.bits.bit_pos();
        let raw = self.bits.u(n).inspect_err(|_| self.rec.index(&[]))?;
        let v = if n == 0 || n >= 64 {
            raw.cast_signed()
        } else {
            let shift = 64 - n;
            (raw << shift).cast_signed() >> shift
        };
        self.record(name, at, n, Value::S(v));
        Ok(v)
    }

    #[inline]
    pub fn flag(&mut self, name: &'static str) -> Result<bool, BitError> {
        let at = self.bits.bit_pos();
        let v = self.bits.flag().inspect_err(|_| self.rec.index(&[]))?;
        self.record(name, at, 1, Value::Flag(v));
        Ok(v)
    }

    #[inline]
    pub fn ue(&mut self, name: &'static str) -> Result<u32, BitError> {
        let at = self.bits.bit_pos();
        let v = self.bits.ue().inspect_err(|_| self.rec.index(&[]))?;
        let len = u32::try_from(self.bits.bit_pos() - at).unwrap_or(u32::MAX);
        self.record(name, at, len, Value::U(u64::from(v)));
        Ok(v)
    }

    #[inline]
    pub fn se(&mut self, name: &'static str) -> Result<i32, BitError> {
        let at = self.bits.bit_pos();
        let v = self.bits.se().inspect_err(|_| self.rec.index(&[]))?;
        let len = u32::try_from(self.bits.bit_pos() - at).unwrap_or(u32::MAX);
        self.record(name, at, len, Value::S(i64::from(v)));
        Ok(v)
    }

    /// Champ non détaillé de `bits` bits (`slice_data`, charge d'une SEI listée).
    pub fn opaque(&mut self, name: &'static str, bits: u64) -> Result<(), BitError> {
        let at = self.bits.bit_pos();
        self.bits.skip(bits).inspect_err(|_| self.rec.index(&[]))?;
        self.record(
            name,
            at,
            u32::try_from(bits).unwrap_or(u32::MAX),
            Value::Opaque,
        );
        Ok(())
    }

    /// Indices du prochain champ ou groupe : `s.at(&[i]).se("offset_for_ref_frame")`.
    #[inline]
    pub fn at(&mut self, idx: &[u32]) -> &mut Self {
        self.rec.index(idx);
        self
    }

    /// Interprétation du dernier champ lu.
    #[inline]
    pub fn interp(&mut self, i: Interp) {
        self.rec.interp(i);
    }

    /// Signale `rule` sur le dernier champ lu (ou le groupe ouvert sans champ) et continue.
    #[inline]
    pub fn fault(&mut self, rule: &'static Rule, value: i64) {
        self.faults.push(Fault {
            rule,
            bit: self.last_bit,
            value,
        });
        self.rec.fault(rule);
    }

    /// Signale `rule` sur le champ déjà lu qui commence au bit `bit` et continue : contrôle qui
    /// dépend de champs lus après lui (`first_mb_in_slice` et `field_pic_flag`).
    pub fn fault_at(&mut self, rule: &'static Rule, value: i64, bit: u64) {
        self.faults.push(Fault { rule, bit, value });
        self.rec.fault_at(rule, bit);
    }

    /// Vrai si les données sont l'unité entière (`new`), faux pour un début d'unité
    /// (`partial`).
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.whole
    }

    /// Fixe le mode de lecture (charge SEI bornée, entière dans les données) ; rend l'ancien.
    pub fn set_whole(&mut self, whole: bool) -> bool {
        std::mem::replace(&mut self.whole, whole)
    }

    /// Signale `rule` et rend `Unreadable` : la valeur fautive commande la suite de la syntaxe.
    pub fn stop<T>(&mut self, rule: &'static Rule, value: i64) -> Result<T, BitError> {
        self.fault(rule, value);
        Err(BitError::Unreadable {
            at_bit: self.bits.bit_pos(),
        })
    }

    /// `rbsp_trailing_bits` : `rbsp_stop_one_bit`, `rbsp_alignment_zero_bit` ; faute `TRAILING`
    /// si le bit d'arrêt manque, si l'alignement n'est pas nul ou s'il reste des octets après.
    /// Une seule faute, sur le premier écart : `value` = bit lu, ou nombre d'octets restants.
    /// Les octets restants forment ensuite un champ opaque `rbsp_data`.
    pub fn trailing_bits(&mut self) -> Result<(), BitError> {
        let mut bad = !self.flag("rbsp_stop_one_bit")?;
        if bad {
            self.fault(&rules::TRAILING, 0);
        }
        while !self.bits.is_byte_aligned() {
            if self.flag("rbsp_alignment_zero_bit")? && !bad {
                bad = true;
                self.fault(&rules::TRAILING, 1);
            }
        }
        let left = self.bits.bits_left() / 8;
        if left > 0 {
            if !bad {
                self.fault(&rules::TRAILING, i64::try_from(left).unwrap_or(i64::MAX));
            }
            // Octets restants : un champ opaque, pour que les feuilles couvrent l'unité.
            self.opaque("rbsp_data", left * 8)?;
        }
        Ok(())
    }

    /// Fin d'un RBSP vide (`end_of_seq_rbsp`, `end_of_stream_rbsp`, `end_of_bitstream_rbsp`) :
    /// tout octet restant est en trop. Il forme un champ opaque `rbsp_data`, marqué `TRAILING`
    /// (`value` = nombre d'octets en trop), comme les octets après `rbsp_trailing_bits`.
    pub fn empty_rbsp(&mut self) -> Result<(), BitError> {
        let rest = self.bits.bits_left();
        if rest > 0 {
            self.opaque("rbsp_data", rest)?;
            self.fault(
                &rules::TRAILING,
                i64::try_from(rest.div_ceil(8)).unwrap_or(i64::MAX),
            );
        }
        Ok(())
    }

    /// Groupe nommé. En cas d'erreur, le nœud est fermé avec l'étiquette de la variante
    /// (`TRUNCATED`, `EXP_GOLOMB`, `UNREADABLE`) et l'erreur est propagée. Le groupe le plus
    /// interne pousse la faute de lecture ; `stop` a déjà poussé la sienne. En lecture
    /// `partial`, une troncature n'est ni poussée ni étiquetée.
    pub fn group<T>(
        &mut self,
        name: &'static str,
        f: impl FnOnce(&mut Self) -> Result<T, BitError>,
    ) -> Result<T, BitError> {
        let start = self.bits.bit_pos();
        self.rec.enter(name, start);
        self.last_bit = start;
        self.reported = None;
        let r = f(self);
        let label = match &r {
            Ok(_) => None,
            Err(e) => self.read_error(*e),
        };
        self.rec.exit(self.bits.bit_pos(), label);
        r
    }

    /// Étiquette d'une erreur de lecture ; pousse sa faute si ce n'est déjà fait.
    fn read_error(&mut self, e: BitError) -> Option<&'static Rule> {
        let (rule, bit, value) = match e {
            BitError::Truncated { .. } if !self.whole => return None,
            BitError::Truncated { at_bit, wanted } => {
                (&rules::TRUNCATED, at_bit, i64::from(wanted))
            }
            BitError::ExpGolombTooLong { at_bit } => (&rules::EXP_GOLOMB, at_bit, 32),
            BitError::Unreadable { .. } => return Some(&rules::UNREADABLE),
        };
        if self.reported != Some(e) {
            self.reported = Some(e);
            self.faults.push(Fault { rule, bit, value });
        }
        Some(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules;
    use ma_core::{Interp, MsgDef, Severity};

    /// Règle de test.
    static R: Rule = Rule {
        def: MsgDef {
            id: "syn-test",
            params: &["clause", "value"],
        },
        clause: "§0",
        severity: Severity::Error,
    };

    fn sps<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(u64, u64), BitError> {
        s.group("seq_parameter_set", |s| {
            let p = s.u("profile_idc", 8)?;
            s.u("constraints", 8)?;
            let l = s.u("level_idc", 8)?;
            Ok((p, l))
        })
    }

    fn run<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Vec<i64> {
        let mut v = vec![i64::try_from(s.u("a", 8).unwrap()).unwrap()];
        v.extend((0..4).map(|_| i64::from(s.ue("b").unwrap())));
        s.fault(&R, 5);
        v.push(i64::from(s.flag("c").unwrap()));
        v.push(i64::from(s.se("d").unwrap()));
        s.fault(&R, -3);
        // Un groupe qui échoue en cours de route : même faute dans les deux modes.
        let e = s.group("g", |s| s.u("e", 64)).unwrap_err();
        assert!(matches!(e, BitError::Truncated { .. }));
        v
    }

    #[ma_trace::covers("SYN.TREE.02")]
    #[test]
    fn tree_recorder_records_offsets_and_lengths() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0x64, 0x00, 0x28], &mut t);
        assert_eq!(sps(&mut s), Ok((100, 40)));
        assert!(s.faults.is_empty());
        let n = &t.nodes;
        assert_eq!(n.len(), 4);
        assert_eq!(
            (n[0].name, n[0].bit_offset, n[0].bit_len),
            ("seq_parameter_set", 0, 24)
        );
        assert_eq!(n[0].value, None);
        assert_eq!(n[0].error, None);
        // children : tout le sous-arbre, contigu.
        assert_eq!(n[0].children, 1..4);
        assert_eq!(
            (n[1].name, n[1].bit_offset, n[1].bit_len),
            ("profile_idc", 0, 8)
        );
        assert_eq!(n[1].value, Some(Value::U(100)));
        assert_eq!(
            (n[3].name, n[3].bit_offset, n[3].bit_len),
            ("level_idc", 16, 8)
        );
        assert_eq!(n[3].value, Some(Value::U(40)));
        assert!(n[3].children.is_empty());
        assert!(
            n.iter()
                .all(|n| n.idx.as_slice().is_empty() && n.interp.is_none())
        );
    }

    #[test]
    fn nested_groups_cover_whole_subtree() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0xFF, 0xFF], &mut t);
        s.group("a", |s| {
            s.group("b", |s| s.u("x", 4))?;
            s.flag("y")
        })
        .unwrap();
        // a, b, x, y
        assert_eq!(t.nodes[0].children, 1..4);
        assert_eq!(t.nodes[1].children, 2..3);
        assert_eq!(t.nodes[1].bit_len, 4);
        assert_eq!(t.nodes[0].bit_len, 5);
    }

    #[test]
    fn fast_and_tree_give_same_values_and_faults() {
        let data = [0x64, 0xA6, 0x42, 0x4C, 0x80, 0x55];
        let mut f = Fast;
        let mut t = TreeRecorder::default();
        let mut sf = Syntax::new(&data, &mut f);
        let a = run(&mut sf);
        let fast_faults = sf.faults.clone();
        let mut st = Syntax::new(&data, &mut t);
        let b = run(&mut st);
        let tree_faults = st.faults.clone();
        assert_eq!(a, b);
        assert_eq!(fast_faults, tree_faults);
        assert_eq!(
            fast_faults.as_slice(),
            [
                Fault {
                    rule: &R,
                    bit: 15,
                    value: 5
                },
                Fault {
                    rule: &R,
                    bit: 21,
                    value: -3
                },
                Fault {
                    rule: &rules::TRUNCATED,
                    bit: 24,
                    value: 64
                },
            ]
        );
        assert_eq!(t.nodes.len(), 8);
        let se = &t.nodes[6];
        assert!(matches!(se.value, Some(Value::S(_))));
        assert_eq!(se.error, Some(&R));
        assert_eq!(t.nodes[4].error, Some(&R));
        assert_eq!(t.nodes[7].error, Some(&rules::TRUNCATED));
    }

    #[test]
    fn error_inside_group_leaves_partial_tree() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0x64, 0x00], &mut t);
        let r = sps(&mut s);
        assert_eq!(
            r,
            Err(BitError::Truncated {
                at_bit: 16,
                wanted: 8
            })
        );
        assert_eq!(t.nodes.len(), 3);
        assert_eq!(t.nodes[0].error, Some(&rules::TRUNCATED));
        assert_eq!(t.nodes[0].bit_len, 16);
        assert_eq!(t.nodes[0].children, 1..3);
    }

    #[test]
    fn nested_group_error_labels_both_levels() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0xFF], &mut t);
        let r = s.group("a", |s| {
            s.group("b", |s| {
                s.u("x", 4)?;
                s.u("y", 8)
            })
        });
        assert_eq!(
            r,
            Err(BitError::Truncated {
                at_bit: 4,
                wanted: 8
            })
        );
        assert_eq!(
            s.faults.as_slice(),
            [Fault {
                rule: &rules::TRUNCATED,
                bit: 4,
                value: 8
            }]
        );
        let names: Vec<_> = t.nodes.iter().map(|n| n.name).collect();
        assert_eq!(names, ["a", "b", "x"]);
        let (outer, inner) = (&t.nodes[0], &t.nodes[1]);
        assert_eq!(outer.error, Some(&rules::TRUNCATED));
        assert_eq!(inner.error, Some(&rules::TRUNCATED));
        assert_eq!((outer.bit_len, inner.bit_len), (4, 4));
        assert_eq!(outer.children, 1..3);
        assert_eq!(t.nodes[2].error, None);
    }

    #[test]
    fn exp_golomb_error_in_group_is_labelled() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0, 0, 0, 0, 0], &mut t);
        let r = s.group("g", |s| s.ue("x"));
        assert_eq!(r, Err(BitError::ExpGolombTooLong { at_bit: 0 }));
        assert_eq!(
            s.faults.as_slice(),
            [Fault {
                rule: &rules::EXP_GOLOMB,
                bit: 0,
                value: 32
            }]
        );
        assert_eq!(t.nodes[0].error, Some(&rules::EXP_GOLOMB));
    }

    #[test]
    fn caught_error_then_new_error_pushes_a_second_fault() {
        let mut f = Fast;
        let mut s = Syntax::new(&[0xFF], &mut f);
        let r = s.group("a", |s| {
            let _ = s.group("b", |s| s.u("x", 9));
            s.u("y", 4)?;
            s.u("z", 5)
        });
        assert!(r.is_err());
        let bits: Vec<_> = s
            .faults
            .as_slice()
            .iter()
            .map(|f| (f.bit, f.value))
            .collect();
        assert_eq!(bits, [(0, 9), (4, 5)]);
    }

    #[test]
    fn fault_marks_the_last_field_and_reading_continues() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0x12, 0x34], &mut t);
        s.u("a", 8).unwrap();
        s.fault(&R, 7);
        assert_eq!(s.u("b", 8), Ok(0x34));
        assert_eq!(
            s.faults.as_slice(),
            [Fault {
                rule: &R,
                bit: 0,
                value: 7
            }]
        );
        assert_eq!(t.nodes[0].error, Some(&R));
        assert_eq!(t.nodes[1].error, None);
    }

    #[test]
    fn fault_in_a_group_without_field_marks_the_group() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0x12, 0x34], &mut t);
        s.u("a", 3).unwrap();
        s.group("g", |s| {
            s.fault(&R, 1);
            s.u("b", 8)
        })
        .unwrap();
        assert_eq!(s.faults.as_slice()[0].bit, 3);
        assert_eq!(t.nodes[0].error, None);
        // Le groupe garde sa faute à la sortie sans erreur.
        assert_eq!(t.nodes[1].error, Some(&R));
        assert_eq!(t.nodes[2].error, None);
    }

    #[test]
    fn every_rule_set_on_a_group_is_kept() {
        static R2: Rule = Rule {
            def: MsgDef {
                id: "syn-test-2",
                params: &["clause", "value"],
            },
            clause: "§0",
            severity: Severity::Warning,
        };
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0x12, 0x34], &mut t);
        s.group("g", |s| {
            s.fault(&R, 1);
            s.fault(&R2, 2);
            s.u("b", 8)?;
            // Faute du champ : pas une règle du groupe.
            s.fault(&R, 3);
            Ok(())
        })
        .unwrap();
        assert_eq!(s.faults.as_slice().len(), 3);
        // Le groupe ne garde que la dernière dans `error`, mais les deux sont notées.
        assert_eq!(t.nodes[0].error, Some(&R2));
        assert_eq!(t.group_rules, vec![(0, &R), (0, &R2)]);
        assert_eq!(t.nodes[1].error, Some(&R));
    }

    #[test]
    fn stop_labels_groups_unreadable_and_pushes_one_fault() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0x20, 0xFF], &mut t);
        let r: Result<(), BitError> = s.group("outer", |s| {
            s.group("g", |s| {
                let n = s.ue("n")?;
                assert_eq!(n, 3);
                s.stop(&R, 99)
            })
        });
        assert_eq!(r, Err(BitError::Unreadable { at_bit: 5 }));
        assert_eq!(
            s.faults.as_slice(),
            [Fault {
                rule: &R,
                bit: 0,
                value: 99
            }]
        );
        let names: Vec<_> = t.nodes.iter().map(|n| n.name).collect();
        assert_eq!(names, ["outer", "g", "n"]);
        assert_eq!(t.nodes[2].error, Some(&R));
        assert_eq!(t.nodes[1].error, Some(&rules::UNREADABLE));
        assert_eq!(t.nodes[0].error, Some(&rules::UNREADABLE));
    }

    #[test]
    fn partial_input_does_not_fault_on_truncation() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::partial(&[0x64], &mut t);
        let r = s.group("g", |s| {
            s.u("a", 8)?;
            s.u("b", 8)
        });
        assert!(matches!(r, Err(BitError::Truncated { .. })));
        assert!(s.faults.is_empty());
        assert_eq!(t.nodes[0].error, None);
        assert_eq!(t.nodes[0].bit_len, 8);
        // Les autres fautes restent signalées en lecture partielle.
        let mut f = Fast;
        let mut s = Syntax::partial(&[0, 0, 0, 0, 0], &mut f);
        assert!(s.group("g", |s| s.ue("x")).is_err());
        assert_eq!(s.faults.as_slice()[0].rule, &rules::EXP_GOLOMB);
    }

    #[test]
    fn failed_indexed_read_does_not_leak_its_index() {
        let mut t = TreeRecorder::default();
        // se : 8 zéros de tête, 17 bits demandés sur 16 : tronqué.
        let mut s = Syntax::new(&[0x00, 0xFF], &mut t);
        assert!(s.at(&[3]).se("x").is_err());
        assert_eq!(s.u("y", 8), Ok(0));
        assert!(s.at(&[4]).u("z", 64).is_err());
        s.group("g", |s| s.u("w", 8)).unwrap();
        assert_eq!(t.nodes.len(), 3);
        assert!(t.nodes.iter().all(|n| n.idx.as_slice().is_empty()));
    }

    #[test]
    fn faults_equality_ignores_unused_slots() {
        let mut a = Faults::default();
        let mut b = Faults::default();
        b.items[5].value = 42;
        assert_eq!(a, b);
        a.push(Fault {
            rule: &R,
            bit: 1,
            value: 2,
        });
        assert_ne!(a, b);
        b.push(a.as_slice()[0]);
        assert_eq!(a, b);
        b.dropped = 1;
        assert_ne!(a, b);
    }

    #[test]
    fn faults_overflow_is_counted() {
        let mut f = Fast;
        let mut s = Syntax::new(&[0xFF], &mut f);
        s.u("a", 1).unwrap();
        for v in 0..20 {
            s.fault(&R, v);
        }
        assert_eq!(s.faults.as_slice().len(), MAX_FAULTS);
        assert_eq!(s.faults.as_slice()[15].value, 15);
        assert_eq!(s.faults.dropped(), 4);
        assert!(!s.faults.is_empty());
        assert_eq!(Faults::default().dropped(), 0);
    }

    #[test]
    fn index_interp_and_opaque_are_recorded() {
        let mut t = TreeRecorder::default();
        let data = [0x4C, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        let mut s = Syntax::new(&data, &mut t);
        assert_eq!(s.at(&[2, 1]).se("d"), Ok(1));
        s.interp(Interp::Name("High"));
        s.u("e", 3).unwrap();
        s.at(&[7])
            .group("grp", |s| s.opaque("slice_data", 37))
            .unwrap();
        assert_eq!(s.bits.bit_pos(), 43);
        let n = &t.nodes;
        assert_eq!(n[0].idx.as_slice(), [2, 1]);
        assert_eq!(n[0].interp, Some(Interp::Name("High")));
        assert_eq!(n[1].idx.as_slice(), [] as [u32; 0]);
        assert_eq!(n[1].interp, None);
        assert_eq!(n[2].idx.as_slice(), [7]);
        assert_eq!(n[3].idx.as_slice(), [] as [u32; 0]);
        assert_eq!((n[3].name, n[3].value), ("slice_data", Some(Value::Opaque)));
        assert_eq!((n[3].bit_offset, n[3].bit_len), (6, 37));
        // Au plus trois indices.
        assert_eq!(Idx::new(&[1, 2, 3, 4]).as_slice(), [1, 2, 3]);
        // Trop long : erreur, rien n'est consommé.
        let mut f = Fast;
        let mut s = Syntax::new(&data, &mut f);
        assert!(s.opaque("x", 49).is_err());
        assert_eq!(s.bits.bit_pos(), 0);
        // Mode rapide : mêmes valeurs, indices et interprétations ignorés.
        assert_eq!(s.at(&[2, 1]).se("d"), Ok(1));
        s.interp(Interp::Name("High"));
        assert_eq!(s.bits.bit_pos(), 3);
    }

    fn trailing<R: Recorder>(data: &[u8], rec: &mut R) -> Vec<Fault> {
        let mut s = Syntax::new(data, rec);
        s.trailing_bits().unwrap();
        s.faults.as_slice().to_vec()
    }

    #[test]
    fn trailing_bits_rules() {
        for (data, fault) in [
            (&[0x80][..], None),
            (&[0x40][..], Some((0, 0))),
            (&[0x80, 0x00][..], Some((7, 1))),
            (&[0x81][..], Some((7, 1))),
            (&[0x40, 0x12, 0x00][..], Some((0, 0))),
        ] {
            let mut t = TreeRecorder::default();
            let fast = trailing(data, &mut Fast);
            let tree = trailing(data, &mut t);
            assert_eq!(fast, tree, "{data:?}");
            let got = fast.first().map(|f| (f.bit, f.value));
            assert_eq!(got, fault, "{data:?}");
            assert!(fast.iter().all(|f| f.rule == &rules::TRAILING));
            assert!(fast.len() <= 1);
            assert_eq!(t.nodes[0].name, "rbsp_stop_one_bit");
            assert!(
                t.nodes[1..8]
                    .iter()
                    .all(|n| n.name == "rbsp_alignment_zero_bit")
            );
            // Octets restants : un champ opaque, les feuilles couvrent toute l'unité.
            assert_eq!(t.nodes.len(), 8 + usize::from(data.len() > 1));
            if data.len() > 1 {
                assert_eq!(
                    (t.nodes[8].name, t.nodes[8].bit_offset, t.nodes[8].bit_len),
                    ("rbsp_data", 8, 8 * (data.len() as u64 - 1))
                );
            }
            let leaves: u64 = t.nodes.iter().map(|n| n.bit_len).sum();
            assert_eq!(leaves, 8 * data.len() as u64, "{data:?}");
            let marked = t.nodes.iter().filter(|n| n.error.is_some()).count();
            assert_eq!(marked, usize::from(fault.is_some()));
        }
        // Bit d'arrêt absent : erreur de lecture.
        assert!(Syntax::new(&[], &mut Fast).trailing_bits().is_err());
    }

    /// RBSP vide (fin de séquence, de flux) : rien après, aucun nœud ni faute ; des octets en
    /// trop, un champ opaque `rbsp_data` marqué `TRAILING` (`value` = octets en trop).
    #[test]
    fn empty_rbsp_with_bytes_is_a_trailing_fault_on_an_opaque_leaf() {
        fn read<R: Recorder>(data: &[u8], rec: &mut R) -> Faults {
            let mut s = Syntax::new(data, rec);
            s.u("nal_unit_type", 8).unwrap();
            s.empty_rbsp().unwrap();
            s.faults
        }
        let mut t = TreeRecorder::default();
        let faults = read(&[0x0A], &mut t);
        assert_eq!(faults, read(&[0x0A], &mut Fast));
        assert!(faults.is_empty());
        assert_eq!(t.nodes.len(), 1);
        let mut t = TreeRecorder::default();
        let faults = read(&[0x0A, 0x12, 0x34], &mut t);
        assert_eq!(faults, read(&[0x0A, 0x12, 0x34], &mut Fast));
        assert_eq!(
            faults.as_slice(),
            [Fault {
                rule: &rules::TRAILING,
                bit: 8,
                value: 2
            }]
        );
        let rest = &t.nodes[1];
        assert_eq!(
            (rest.name, rest.bit_offset, rest.bit_len, rest.value),
            ("rbsp_data", 8, 16, Some(Value::Opaque))
        );
        assert_eq!(rest.error, Some(&rules::TRAILING));
        assert_eq!(t.nodes[0].error, None);
    }

    #[test]
    fn fault_at_marks_an_earlier_field() {
        fn read<R: Recorder>(rec: &mut R) -> Faults {
            let mut s = Syntax::new(&[0x12, 0x34, 0x56], rec);
            s.group("g", |s| {
                s.u("a", 4)?;
                s.u("b", 8)?;
                s.u("c", 4)?;
                s.fault_at(&R, 9, 4);
                s.u("d", 8)
            })
            .unwrap();
            s.faults
        }
        let mut t = TreeRecorder::default();
        let faults = read(&mut t);
        assert_eq!(faults, read(&mut Fast));
        assert_eq!(
            faults.as_slice(),
            [Fault {
                rule: &R,
                bit: 4,
                value: 9
            }]
        );
        let marked: Vec<_> = t
            .nodes
            .iter()
            .filter(|n| n.error.is_some())
            .map(|n| n.name)
            .collect();
        assert_eq!(marked, ["b"]);
        // Aucune feuille à ce bit : rien n'est marqué, la faute est gardée.
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0xFF], &mut t);
        s.u("a", 8).unwrap();
        s.fault_at(&R, 1, 3);
        assert_eq!(s.faults.as_slice().len(), 1);
        assert!(t.nodes.iter().all(|n| n.error.is_none()));
    }

    #[test]
    fn capped_tree_ends_with_one_opaque_leaf_over_the_rest() {
        fn read<R: Recorder>(rec: &mut R) -> (Faults, Result<(), BitError>) {
            let mut s = Syntax::new(&[0xA5, 0x0F, 0xF0], rec);
            let r = s.group("u", |s| {
                s.u("a", 4)?;
                s.u("b", 4)?;
                s.interp(Interp::Name("x"));
                s.group("g", |s| {
                    s.u("c", 4)?;
                    s.fault(&R, 1);
                    s.u("d", 4)?;
                    s.interp(Interp::Name("y"));
                    s.fault(&R, 2);
                    Ok(())
                })?;
                s.u("e", 12)?;
                s.u("f", 8)?;
                Ok(())
            });
            (s.faults, r)
        }
        // Borne de 3 nœuds : `u`, `a`, `b` ; `g` ouvre la feuille opaque.
        let mut t = TreeRecorder::with_limit(3);
        let (faults, r) = read(&mut t);
        assert_eq!((faults.clone(), r), read(&mut Fast), "lecture inchangée");
        assert!(t.is_capped());
        let names: Vec<_> = t.nodes.iter().map(|n| n.name).collect();
        assert_eq!(names, ["u", "a", "b", CAPPED_LEAF]);
        let leaf = &t.nodes[3];
        assert_eq!(
            (leaf.bit_offset, leaf.bit_len),
            (8, 8),
            "c et d ; e est tronqué"
        );
        assert_eq!(leaf.value, Some(Value::Opaque));
        assert_eq!(
            leaf.interp, None,
            "l'interprétation de d ne va pas ailleurs"
        );
        assert_eq!(t.nodes[2].interp, Some(Interp::Name("x")));
        assert_eq!(leaf.error, Some(&R), "1re faute de la suite");
        // Le groupe ouvert avant la borne contient la feuille et porte l'erreur de lecture.
        assert_eq!(t.nodes[0].children, 1..4);
        assert_eq!(t.nodes[0].error, Some(&rules::TRUNCATED));
        assert_eq!(faults.as_slice().len(), 3);
        // Borne nulle : la feuille seule ; sans borne atteinte, l'arbre entier.
        let mut z = TreeRecorder::with_limit(0);
        let _ = read(&mut z);
        assert_eq!(z.nodes.len(), 1);
        assert_eq!((z.nodes[0].bit_offset, z.nodes[0].bit_len), (0, 16));
        let mut full = TreeRecorder::default();
        let _ = read(&mut full);
        assert!(!full.is_capped());
        assert_eq!(full.nodes.len(), 6);
    }

    /// Chaque nœud est contenu dans chaque nœud dont le sous-arbre (`children`) le contient.
    fn assert_contained(t: &TreeRecorder) {
        for (i, p) in t.nodes.iter().enumerate() {
            let r = p.children.start as usize..p.children.end as usize;
            assert!(
                r.start == i + 1 && r.end <= t.nodes.len(),
                "{} : {r:?}",
                p.name
            );
            for c in &t.nodes[r] {
                assert!(
                    c.bit_offset >= p.bit_offset
                        && c.bit_offset + c.bit_len <= p.bit_offset + p.bit_len,
                    "{} [{}, +{}] hors de {} [{}, +{}]",
                    c.name,
                    c.bit_offset,
                    c.bit_len,
                    p.name,
                    p.bit_offset,
                    p.bit_len
                );
            }
        }
    }

    #[test]
    fn capped_leaf_stays_inside_the_group_that_holds_it() {
        // Revue finale de M4 : la borne atteinte dans un groupe intérieur, la feuille opaque
        // s'étendait aux champs lus ensuite dans le groupe extérieur, au-delà de la fin du
        // groupe intérieur.
        fn read<R: Recorder>(rec: &mut R) -> (Faults, Result<(), BitError>) {
            let mut s = Syntax::new(&[0xA5, 0x0F, 0xF0, 0x3C], rec);
            let r = s.group("u", |s| {
                s.u("a", 4)?;
                s.group("g", |s| {
                    s.u("b", 4)?;
                    s.u("c", 4)?;
                    s.fault(&R, 1);
                    s.group("h", |s| s.u("d", 4))?;
                    Ok(())
                })?;
                s.u("e", 8)?;
                s.fault(&R, 2);
                s.group("k", |s| s.u("f", 4))?;
                Ok(())
            });
            // Hors de tout groupe, après le groupe qui portait la borne.
            let r = r.and_then(|()| s.u("z", 4).map(drop));
            (s.faults, r)
        }
        // Borne de 4 nœuds : `u`, `a`, `g`, `b` ; `c` ouvre la feuille dans `g`.
        let mut t = TreeRecorder::with_limit(4);
        let (faults, r) = read(&mut t);
        assert_eq!((faults.clone(), r), read(&mut Fast), "lecture inchangée");
        assert!(t.is_capped());
        assert_contained(&t);
        let spans: Vec<_> = t
            .nodes
            .iter()
            .map(|n| (n.name, n.bit_offset, n.bit_len))
            .collect();
        assert_eq!(
            spans,
            [
                ("u", 0, 28),
                ("a", 0, 4),
                ("g", 4, 12),
                ("b", 4, 4),
                (CAPPED_LEAF, 8, 8),
                (CAPPED_LEAF, 16, 12),
                (CAPPED_LEAF, 28, 4),
            ],
            "une feuille par groupe noté qui se ferme : c et d ; e et f ; z"
        );
        assert_eq!(t.nodes[0].children, 1..6);
        assert_eq!(t.nodes[2].children, 3..5);
        // Chaque feuille garde la 1re faute qui y tombe.
        assert_eq!(t.nodes[4].error, Some(&R));
        assert_eq!(t.nodes[5].error, Some(&R));
        assert_eq!(
            faults.as_slice().iter().map(|f| f.bit).collect::<Vec<_>>(),
            [8, 16]
        );
        // Les feuilles couvrent toujours les bits lus.
        let leaves: u64 = t
            .nodes
            .iter()
            .filter(|n| n.value.is_some())
            .map(|n| n.bit_len)
            .sum();
        assert_eq!(leaves, 32);
    }

    #[test]
    fn signed_fixed_width_fields() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0xFF, 0xFB, 0x40, 0xFF], &mut t);
        assert_eq!(s.i("a", 16), Ok(-5));
        assert_eq!(s.i("b", 3), Ok(2));
        assert_eq!(s.i("z", 0), Ok(0));
        assert!(s.at(&[1]).i("c", 64).is_err());
        assert_eq!(t.nodes[0].value, Some(Value::S(-5)));
        assert_eq!((t.nodes[1].bit_offset, t.nodes[1].bit_len), (16, 3));
        let mut s = Syntax::new(&[0xFF; 8], &mut t);
        assert_eq!(s.i("d", 64), Ok(-1));
    }

    #[test]
    fn whole_flag_can_be_read_and_set() {
        let mut f = Fast;
        let mut s = Syntax::partial(&[0xFF], &mut f);
        assert!(!s.is_whole());
        assert!(!s.set_whole(true));
        assert!(s.is_whole());
        assert!(s.set_whole(false));
    }

    #[test]
    fn exit_without_enter_is_ignored() {
        let mut t = TreeRecorder::default();
        t.exit(3, None);
        t.interp(Interp::Name("x"));
        t.fault(&R);
        assert_eq!(t.nodes.len(), 0);
    }
}
