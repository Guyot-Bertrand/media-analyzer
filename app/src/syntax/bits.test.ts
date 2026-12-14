import type { SyntaxNodeView } from "@contract";
import { describe, expect, test } from "vitest";
import { bitsInByte, firstNodeStartingIn, streamByteOf, streamBytesOf, unwrappedByteOf } from "./bits";

function node(name: string, bit_offset: number, bit_len: number, field = true): SyntaxNodeView {
  return {
    name,
    idx: [],
    bit_offset,
    bit_len,
    value: field ? { type: "u", value: 0 } : null,
    interp: null,
    fault: null,
    more_faults: [],
    severity: null,
    children: [0, 0],
  };
}

describe("syntax bits", () => {
  test("stream bytes skip emulation prevention bytes", () => {
    // Sans émulation : octet = bit / 8.
    expect(streamByteOf(0, [])).toBe(0);
    expect(streamByteOf(23, [])).toBe(2);
    // Octet d'émulation à la position 2 du flux : le 3e octet désemballé est l'octet 3 du flux.
    expect(streamByteOf(15, [2])).toBe(1);
    expect(streamByteOf(16, [2])).toBe(3);
    // Deux octets d'émulation (2 et 5) : désemballé 4 = flux 6.
    expect(streamByteOf(32, [2, 5])).toBe(6);
    expect(unwrappedByteOf(2, [2])).toBeNull();
    expect(unwrappedByteOf(3, [2])).toBe(2);
    expect(unwrappedByteOf(6, [2, 5])).toBe(4);
  });

  test("bits in a byte are those of the element only", () => {
    // Élément de 3 bits aux bits 9 à 11 : octet 1, bits de rang 1 à 3.
    expect(bitsInByte(9, 3, 1, [])).toEqual([1, 2, 3]);
    expect(bitsInByte(9, 3, 0, [])).toEqual([]);
    expect(bitsInByte(9, 3, 2, [])).toEqual([]);
    // Même élément après un octet d'émulation en 1 : porté par l'octet 2 du flux.
    expect(bitsInByte(9, 3, 1, [1])).toEqual([]);
    expect(bitsInByte(9, 3, 2, [1])).toEqual([1, 2, 3]);
    // Élément à cheval sur deux octets.
    expect(bitsInByte(6, 4, 0, [])).toEqual([6, 7]);
    expect(bitsInByte(6, 4, 1, [])).toEqual([0, 1]);
    expect(streamBytesOf(6, 4, [])).toEqual({ first: 0, last: 1 });
    expect(streamBytesOf(6, 4, [1])).toEqual({ first: 0, last: 2 });
    expect(streamBytesOf(6, 0, [])).toBeNull();
  });

  test("first element starting in a byte prefers fields over groups", () => {
    const nodes = [node("nal_unit", 0, 24, false), node("forbidden_zero_bit", 0, 1), node("nal_unit_type", 3, 5), node("profile_idc", 8, 8), node("level_idc", 16, 8)];
    expect(firstNodeStartingIn(0, nodes, [])).toBe(1);
    expect(firstNodeStartingIn(1, nodes, [])).toBe(3);
    // Octet d'émulation : aucun élément.
    expect(firstNodeStartingIn(1, nodes, [1])).toBeNull();
    expect(firstNodeStartingIn(2, nodes, [1])).toBe(3);
    expect(firstNodeStartingIn(9, nodes, [])).toBeNull();
    // Seul un groupe commence dans l'octet.
    expect(firstNodeStartingIn(0, [node("g", 0, 8, false)], [])).toBe(0);
  });
});
