// Correspondance entre les bits d'un arbre de syntaxe et les octets du flux (SYN.VIEW.03). Les
// offsets des nœuds comptent en bits dans l'unité désemballée (sans ses octets d'émulation) ; la
// vue hexadécimale montre les octets du flux, octets d'émulation compris. `emulation` : positions
// croissantes des octets d'émulation, en octets depuis le 1er octet de l'unité dans le flux
// (`UnitTreeView.emulation`) ; un octet du flux d'indice `i` porte l'octet désemballé
// `i − (positions < i)` (contrat). Aucune lecture du flux ici : seulement ce report de positions.
import type { SyntaxNodeView } from "@contract";

/** Octets d'émulation avant l'octet du flux `byte` (positions strictement inférieures). */
function emulationBefore(byte: number, emulation: readonly number[]): number {
  let n = 0;
  for (const p of emulation) {
    if (p < byte) n++;
    else break;
  }
  return n;
}

/** Octet désemballé porté par l'octet du flux `byte` ; `null` pour un octet d'émulation. */
export function unwrappedByteOf(byte: number, emulation: readonly number[]): number | null {
  if (emulation.includes(byte)) return null;
  return byte - emulationBefore(byte, emulation);
}

/** Octet du flux (depuis le début de l'unité) qui porte le bit `bitOffset` de l'unité désemballée. */
export function streamByteOf(bitOffset: number, emulation: readonly number[]): number {
  let i = Math.floor(bitOffset / 8);
  // Chaque octet d'émulation placé avant (ou à) la position courante la décale d'un octet.
  for (const p of emulation) {
    if (p <= i) i++;
    else break;
  }
  return i;
}

/**
 * Bits de l'octet du flux `byte` couverts par l'élément `[bitOffset, bitOffset + bitLen)` : rangs
 * 0 (bit de poids fort) à 7, croissants ; vide pour un octet d'émulation ou hors de l'élément.
 */
export function bitsInByte(bitOffset: number, bitLen: number, byte: number, emulation: readonly number[]): number[] {
  const u = unwrappedByteOf(byte, emulation);
  if (u === null) return [];
  const out: number[] = [];
  for (let b = 0; b < 8; b++) {
    const bit = u * 8 + b;
    if (bit >= bitOffset && bit < bitOffset + bitLen) out.push(b);
  }
  return out;
}

/**
 * Premier élément (champ, sinon groupe, dans l'ordre de lecture) qui commence dans l'octet du flux
 * `byte` : rang dans `nodes`, ou `null` (octet d'émulation, aucun élément n'y commence).
 */
export function firstNodeStartingIn(byte: number, nodes: readonly SyntaxNodeView[], emulation: readonly number[]): number | null {
  const u = unwrappedByteOf(byte, emulation);
  if (u === null) return null;
  const starts = (n: SyntaxNodeView): boolean => Math.floor(n.bit_offset / 8) === u;
  const field = nodes.findIndex((n) => n.value !== null && starts(n));
  if (field >= 0) return field;
  const group = nodes.findIndex(starts);
  return group >= 0 ? group : null;
}

/** Octets du flux (depuis le début de l'unité) qui portent au moins un bit de l'élément. */
export function streamBytesOf(bitOffset: number, bitLen: number, emulation: readonly number[]): { first: number; last: number } | null {
  if (bitLen <= 0) return null;
  return { first: streamByteOf(bitOffset, emulation), last: streamByteOf(bitOffset + bitLen - 1, emulation) };
}
