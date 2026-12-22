//! Décalage des horodatages d'un TS en paquets de 188 octets : PCR, PTS et DTS de chaque paquet,
//! modulo 2^33. Sert aux fixtures HLS (`hls`, variante décalée) et au corpus (`hls_ts_faults`,
//! `cargo xtask corpus gen`), d'où un module sans feature.

/// Taille des paquets traités.
const PACKET: usize = 188;
/// Modulo des horodatages MPEG (33 bits).
pub(crate) const WRAP: i64 = 1 << 33;

/// Décale PCR, PTS et DTS de chaque paquet de `ts` (paquets de 188 octets, reste ignoré) de
/// `shift` ticks à 90 kHz, modulo 2^33.
pub fn shift_timestamps(ts: &mut [u8], shift: i64) {
    for p in ts.as_chunks_mut::<PACKET>().0 {
        shift_packet(p, shift);
    }
}

/// Champ d'adaptation et charge utile d'un paquet : (début de la charge, drapeaux du champ
/// d'adaptation s'il en a un de longueur non nulle).
pub(crate) fn layout(p: &[u8]) -> (usize, Option<u8>) {
    let afc = (p[3] >> 4) & 3;
    if afc & 2 == 0 {
        return (4, None);
    }
    let len = usize::from(p[4]);
    let flags = (len > 0).then(|| p[5]);
    (5 + len, flags)
}

/// Horodatage de 33 bits d'un en-tête de PES (5 octets).
pub(crate) fn read_ts(b: &[u8]) -> i64 {
    (i64::from((b[0] >> 1) & 7) << 30)
        | (i64::from(b[1]) << 22)
        | (i64::from(b[2] >> 1) << 15)
        | (i64::from(b[3]) << 7)
        | i64::from(b[4] >> 1)
}

/// Octet de rang `shift` (en bits) de `v`, ramené dans [0, 2^33) au préalable.
fn byte(v: i64, shift: u32) -> u8 {
    // Toujours dans [0, 255] : masqué.
    u8::try_from((v.rem_euclid(WRAP) >> shift) & 0xFF).unwrap_or(0)
}

/// Réécrit l'horodatage de 33 bits `v` (modulo 2^33) en gardant le préfixe et les marqueurs.
pub(crate) fn write_ts(b: &mut [u8], v: i64) {
    b[0] = (b[0] & 0xF1) | (byte(v, 29) & 0x0E);
    b[1] = byte(v, 22);
    b[2] = (byte(v, 14) & 0xFE) | 1;
    b[3] = byte(v, 7);
    b[4] = (byte(v << 1, 0) & 0xFE) | 1;
}

/// Flux de PES qui portent un en-tête optionnel (PTS possible).
fn has_header(stream_id: u8) -> bool {
    !matches!(
        stream_id,
        0xBC | 0xBE | 0xBF | 0xF0 | 0xF1 | 0xF2 | 0xF8 | 0xFF
    )
}

/// Décale PCR, PTS et DTS d'un paquet de `shift` ticks à 90 kHz.
pub(crate) fn shift_packet(p: &mut [u8], shift: i64) {
    let (at, flags) = layout(p);
    if let Some(f) = flags
        && f & 0x10 != 0
        && usize::from(p[4]) >= 7
    {
        let b = &mut p[6..12];
        let base = (i64::from(b[0]) << 25)
            | (i64::from(b[1]) << 17)
            | (i64::from(b[2]) << 9)
            | (i64::from(b[3]) << 1)
            | i64::from(b[4] >> 7);
        let base = base + shift;
        b[0] = byte(base, 25);
        b[1] = byte(base, 17);
        b[2] = byte(base, 9);
        b[3] = byte(base, 1);
        b[4] = (b[4] & 0x7F) | ((byte(base, 0) & 1) << 7);
    }
    if p[1] & 0x40 == 0 || (p[3] >> 4) & 1 == 0 || at + 14 > PACKET {
        return;
    }
    let pl = &mut p[at..];
    if pl[0..3] != [0, 0, 1] || !has_header(pl[3]) || pl[6] & 0xC0 != 0x80 {
        return;
    }
    let pts_dts = pl[7] >> 6;
    if pts_dts & 2 != 0 {
        let v = read_ts(&pl[9..14]);
        write_ts(&mut pl[9..14], v + shift);
    }
    if pts_dts == 3 && pl.len() >= 19 {
        let v = read_ts(&pl[14..19]);
        write_ts(&mut pl[14..19], v + shift);
    }
}
