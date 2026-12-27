// Section Conformité vidéo des réglages (UI.CONF.SET.01, VCONF.DVB.01).
import type { Settings } from "@contract";
import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { CONFORMANCE_DEFAULTS } from "../VideoSheet/check";
import { overriddenLabel } from "./overridden";
import { SettingsDialog } from "./SettingsDialog";

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

async function open(initial: Settings = syntheticSettings()) {
  const written: Settings[] = [];
  const transport = new FakeTransport()
    .on("settings", () => written.at(-1) ?? initial)
    .on("set_settings", (r) => {
      written.push(r.settings);
      return r.settings;
    });
  const onClose = vi.fn();
  const view = renderWithApp(<SettingsDialog initialSection="conformance" onClose={onClose} />, { transport });
  const panel = await screen.findByRole("tabpanel", { name: "Conformité vidéo" });
  return { ...view, panel, written, onClose };
}
const boxes = (panel: HTMLElement): [string, boolean][] =>
  within(panel)
    .getAllByRole<HTMLInputElement>("checkbox")
    .filter((b) => b.dataset["testid"] !== "settings-check-all")
    .map((b) => [plain(b.closest("label")?.textContent), b.checked]);

describe("compliance settings", () => {
  test("everything is on by default, except DVB", async () => {
    covers("UI.CONF.SET.01", "VCONF.DVB.01");
    const { panel } = await open();
    expect(boxes(panel)).toEqual([
      ["Contrôler la conformité après l'indexation", true],
      ["Ordre des unités", true],
      ["Profil", true],
      ["Niveau", true],
      ["Ordre de sortie", true],
      ["Systèmes (AUD et descripteur)", true],
      ["DVB (ETSI TS 101 154)", false],
      ["HDR", true],
    ]);
    expect(plain(panel.textContent)).toContain("Sans effet hors d'un Transport Stream");
    expect(plain(screen.getByRole("dialog").textContent)).toContain("« Relancer le contrôle »");
  });

  test("a rule turned on is written with the others kept; nothing changed writes nothing", async () => {
    covers("VCONF.DVB.01");
    const { panel, written, onClose } = await open();
    fireEvent.click(screen.getByRole("button", { name: "OK" }));
    await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(written).toEqual([]);
    fireEvent.click(within(panel).getByRole("checkbox", { name: "DVB (ETSI TS 101 154)" }));
    fireEvent.click(screen.getByRole("button", { name: "Appliquer" }));
    await vi.waitFor(() => expect(written).toHaveLength(1));
    expect(written[0]?.conformance).toEqual({ ...CONFORMANCE_DEFAULTS, dvb: true });
  });

  test("the DVB tooltip does not send to the settings from the settings", async () => {
    const { panel } = await open();
    const tip = plain(within(panel).getByTestId("set-conf-dvb").getAttribute("data-tip") ?? within(panel).getByTestId("set-conf-dvb").closest("[data-tip]")?.getAttribute("data-tip"));
    expect(tip).toContain("ETSI TS 101 154");
    expect(tip).not.toContain("réglages");
  });

  test("« Tout cocher » checks the whole section, then unchecks it", async () => {
    covers("UI.CONF.SET.01");
    const { panel } = await open();
    const all = screen.getByTestId<HTMLInputElement>("settings-check-all");
    expect(all.checked).toBe(false);
    fireEvent.click(all);
    expect(boxes(panel).every((b) => b[1])).toBe(true);
    fireEvent.click(all);
    expect(boxes(panel).some((b) => b[1])).toBe(false);
  });

  test("every setting has a label when another writer changed it", () => {
    const t = (id: string): string => id;
    expect(overriddenLabel("conformance", t)).toBe("set-sec-conformance");
    for (const k of Object.keys(CONFORMANCE_DEFAULTS)) expect(overriddenLabel(`conformance.${k}`, t), k).not.toContain(".");
  });
});
