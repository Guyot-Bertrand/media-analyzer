import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { MP4_DEFAULTS, NETWORK_DEFAULTS, OTT_DEFAULTS, WORKSPACE_DEFAULTS } from "./model";
import { overriddenLabel } from "./overridden";

/** Traduction factice : clé et arguments. */
const t = (id: string, args?: Record<string, string | number>): string => (args === undefined ? id : `${id}(${JSON.stringify(args)})`);

describe("overriddenLabel", () => {
  test("replaced settings are named as in the dialog", () => {
    expect(overriddenLabel("formats.extensions.es", t)).toBe('set-ovr-ext({"ext":"es"})');
    expect(overriddenLabel("ui.language", t)).toBe("set-language");
    expect(overriddenLabel("tr101290.pcr_interval_ms", t)).toBe("2.3a PCR_repetition_error · set-thr-interval");
    expect(overriddenLabel("tr101290.pcr_accuracy_ns", t)).toBe("2.4 PCR_accuracy_error · set-thr-tolerance");
    expect(overriddenLabel("tr101290.enabled", t)).toBe("set-ovr-indicators");
    expect(overriddenLabel("other.key", t)).toBe("other.key");
  });

  test("every tr 101 290 setting has a readable label", () => {
    const fields = Object.keys(syntheticSettings().tr101290);
    expect(fields.length).toBeGreaterThan(0);
    for (const f of fields) expect(overriddenLabel(`tr101290.${f}`, t), f).not.toBe(`tr101290.${f}`);
  });

  test("network, workspace, ott and mp4 settings have a readable label", () => {
    covers("UI.SET.01");
    const sections = { network: NETWORK_DEFAULTS, workspace: WORKSPACE_DEFAULTS, ott: OTT_DEFAULTS, mp4: MP4_DEFAULTS };
    for (const [section, fields] of Object.entries(sections)) {
      expect(overriddenLabel(section, t)).toBe(`set-sec-${section}`);
      for (const f of Object.keys(fields)) expect(overriddenLabel(`${section}.${f}`, t), f).not.toBe(`${section}.${f}`);
    }
  });
});
