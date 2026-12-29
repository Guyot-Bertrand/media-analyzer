// Groupe « Timing de l'image » du panneau Données (UI.TIMING.07).
import type { PictureTiming } from "@contract";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { syntheticDataEngine } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { TIMING_MS, syntheticTimingPicture } from "../../test/fixtures/syntheticTiming";
import { renderWithApp } from "../../test/render";
import { DataPanel } from "./DataPanel";

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

async function open(over: Partial<PictureTiming>) {
  const nav = syntheticDataEngine();
  nav.transport.on("timing_picture", (r) => ({ type: "ready", session: r.session, value: syntheticTimingPicture(r.video, r.decode_idx, over) }));
  renderWithApp(<DataPanel />, {
    transport: nav.transport,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx: 12 },
      published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      index: { bytes_done: 1, bytes_total: 1, complete: true, cancelled: false },
    },
  });
  fireEvent.click(screen.getByRole("tab", { name: /Transport/ }));
  const group = await screen.findByTestId("data-group-timing");
  const row = (key: string): HTMLElement => within(group).getAllByTestId("kv").find((e) => e.dataset["key"] === key) as HTMLElement;
  const value = (key: string): string => plain(within(row(key)).getByTestId("kv-text").textContent);
  return { transport: nav.transport, row, value };
}

const S = 27_000_000;

describe("picture timing group", () => {
  test("picture_group_values", async () => {
    covers("UI.TIMING.07");
    const { value, row, transport } = await open({
      arrival_first: 1.9 * S,
      arrival_last: 2 * S,
      dts: 2 * S - 20 * TIMING_MS,
      pts: 2 * S + 60 * TIMING_MS,
      margin: -20 * TIMING_MS,
      late: true,
      pes: 188_000,
      size: 12_345,
      eb_delay: 850 * TIMING_MS,
    });
    await waitFor(() => expect(value("data-timing-arrival")).toBe("180 000 · 2,000 s"));
    // En 90 kHz : ce que le message d'un défaut ne donne pas.
    expect(value("data-timing-dts")).toBe("178 200 · 1,980 s");
    expect(value("data-timing-pts")).toBe("185 400 · 2,060 s");
    expect(value("data-timing-margin")).toBe("−20,0 ms");
    expect(value("data-timing-pes")).toBe("188 000");
    expect(value("data-timing-size")).toBe("12 345 octets");
    expect(value("data-timing-delay")).toBe("850,0 ms");
    // Négative : en erreur, dite aussi par son voyant.
    expect(within(row("data-timing-margin")).getByRole("img", { name: "Erreur" })).toBeInTheDocument();
    const asked = transport.calls.filter((c) => c.method === "timing_picture").at(-1)?.request;
    expect(asked).toMatchObject({ video: SYNTHETIC_VIDEO, eb_delay: true });
  });

  test("a margin that is not judged is never an error, and says why", async () => {
    covers("UI.TIMING.07");
    const { value, row } = await open({ margin: -20 * TIMING_MS, margin_reason: "low_delay" });
    await waitFor(() => expect(value("data-timing-margin")).toMatch(/^−20,0 ms · non jugée : /));
    expect(within(row("data-timing-margin")).queryByRole("img")).toBeNull();
  });

  // Le moteur dit si l'image est en retard : l'arrondi des horodatages n'est connu que de lui.
  test("the rounding of timestamps is not a late picture", async () => {
    const { value, row } = await open({ margin: -300 });
    await waitFor(() => expect(value("data-timing-margin")).toBe("−0,011 ms"));
    expect(within(row("data-timing-margin")).queryByRole("img")).toBeNull();
  });

  test("a missing value is said missing, with its reason", async () => {
    const { value } = await open({ margin: null, margin_reason: "no_arrival", arrival_first: null, arrival_last: null, dts_derived: true, dts: S, pts: S, pes: null });
    await waitFor(() => expect(value("data-timing-margin")).toMatch(/^— · /));
    expect(value("data-timing-arrival")).toBe("—");
    expect(value("data-timing-pes")).toBe("—");
    expect(value("data-timing-delay")).toBe("—");
    expect(value("data-timing-dts")).toBe("90 000 · 1,000 s · égal au PTS");
  });
});
