// Section Timing et buffers des réglages (UI.TIMING.08).
import type { Settings } from "@contract";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { timingEngine } from "../../test/fixtures/syntheticTiming";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { TimingView } from "../TimingView/TimingView";
import { renderWithApp } from "../../test/render";
import { overriddenLabel } from "./overridden";
import { SettingsDialog } from "./SettingsDialog";
import { sectionOfTab } from "./settingsFlow";

vi.mock("uplot", async () => ({ default: (await import("../../test/fixtures/fakePlot")).FakePlot }));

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
  renderWithApp(<SettingsDialog initialSection="timing" onClose={onClose} />, { transport });
  const panel = await screen.findByRole("tabpanel", { name: "Timing et buffers" });
  return { panel, written, onClose };
}
const DEFAULTS = { drift_threshold_ms: 40, buffers: "on_open", timing: true, buffer: true };

describe("timing settings", () => {
  test("threshold_applies_at_once", async () => {
    covers("UI.TIMING.08");
    let settings = syntheticSettings();
    const transport = timingEngine(new FakeTransport())
      .on("settings", () => settings)
      .on("set_settings", (r) => (settings = r.settings));
    renderWithApp(
      <OpenFlowProvider>
        <TimingView root={syntheticStructure().root} />
        <SettingsDialog initialSection="timing" onClose={() => {}} />
      </OpenFlowProvider>,
      {
        transport,
        state: {
          sessionId: 1,
          session: syntheticReadySession(1),
          selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
          current: { video: SYNTHETIC_VIDEO, presIdx: 1000 },
          index: { bytes_done: 10, bytes_total: 10, complete: true, cancelled: false },
        },
      },
    );
    const line = async (): Promise<string> => plain((await screen.findByTestId("timing-threshold")).textContent);
    expect(await line()).toContain("40 ms");
    const box = within(await screen.findByRole("tabpanel", { name: "Timing et buffers" }));
    fireEvent.change(box.getByRole("textbox"), { target: { value: "120" } });
    fireEvent.click(screen.getByRole("button", { name: "Appliquer" }));
    // La vue du moteur garde ici ses anciennes règles : le trait n'attend pas ses messages.
    await waitFor(async () => expect(await line()).toContain("120 ms"));
    // Rien n'est relu du fichier.
    expect(transport.calls.filter((c) => /^start_|^open/.test(c.method))).toEqual([]);
  });

  test("settings_defaults", async () => {
    covers("UI.TIMING.08");
    const { panel, written, onClose } = await open();
    const box = within(panel);
    expect(box.getByRole("textbox")).toHaveValue("40");
    expect(box.getByRole("radio", { name: "À l'ouverture de l'onglet" })).toBeChecked();
    expect(box.getByTestId("set-timing-timing")).toBeChecked();
    expect(box.getByTestId("set-timing-buffer")).toBeChecked();
    // À 0, trois règles sont coupées, et le dialogue dit lesquelles.
    expect(plain(panel.textContent)).toContain("À 0, trois règles sont coupées : marge basse, écart à la cadence et écart audio/vidéo");
    // Un défaut laissé tel quel n'est pas écrit comme un choix.
    fireEvent.click(screen.getByRole("button", { name: "OK" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(written).toEqual([]);
  });

  test("a change is written with the others kept", async () => {
    covers("UI.TIMING.08");
    const { panel, written } = await open();
    fireEvent.change(within(panel).getByRole("textbox"), { target: { value: "0" } });
    fireEvent.click(within(panel).getByRole("radio", { name: "Après l'indexation" }));
    fireEvent.click(within(panel).getByTestId("set-timing-buffer"));
    fireEvent.click(screen.getByRole("button", { name: "Appliquer" }));
    await waitFor(() => expect(written).toHaveLength(1));
    expect(written[0]?.timing).toEqual({ ...DEFAULTS, drift_threshold_ms: 0, buffers: "after_index", buffer: false });
  });

  test("changed_settings_say_rerun", async () => {
    covers("UI.TIMING.08");
    await open();
    const text = plain(screen.getByRole("dialog").textContent);
    expect(text).toContain("s'applique tout de suite");
    expect(text).toContain("« Contrôler à nouveau »");
  });

  test("the section opens from the Timing tab, and its paths have a label", () => {
    expect(sectionOfTab("timing")).toBe("timing");
    const t = (id: string): string => id;
    expect(overriddenLabel("timing", t)).toBe("set-sec-timing");
    for (const k of Object.keys(DEFAULTS)) expect(overriddenLabel(`timing.${k}`, t), k).not.toContain(".");
  });
});
