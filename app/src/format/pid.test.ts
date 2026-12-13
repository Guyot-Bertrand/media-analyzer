import { describe, expect, test } from "vitest";
import { formatPid } from "./pid";

describe("pid format", () => {
  test("pid is written on four hexadecimal digits in the chosen case", () => {
    expect(formatPid(500, true)).toBe("0x01F4");
    expect(formatPid(500, false)).toBe("0x01f4");
    expect(formatPid(0, true)).toBe("0x0000");
    expect(formatPid(0x1fff, true)).toBe("0x1FFF");
  });
});
