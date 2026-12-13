import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { syntheticDataEngine, syntheticIndexTime } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticFrameItem, type SyntheticNav } from "../../test/fixtures/syntheticNav";
import { renderWithApp } from "../../test/render";
import type { RenderLocale } from "../../i18n/locale";
import { formatInt } from "../../i18n/format";
import { DataPanel } from "./DataPanel";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

function renderPanel(nav: SyntheticNav, presIdx = 12, locale: RenderLocale = "fr") {
  return renderWithApp(<DataPanel />, {
    transport: nav.transport,
    locale,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx },
      published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
    },
  });
}

/** Ligne clé / valeur de clé `keyId`. */
const row = (keyId: string): HTMLElement => {
  const r = screen.getAllByTestId("kv").find((el) => el.dataset["key"] === keyId);
  if (r === undefined) throw new Error(`ligne ${keyId} absente`);
  return r;
};
const value = (keyId: string): string => plain(within(row(keyId)).getByTestId("kv-text").textContent);

async function openTab(name: RegExp): Promise<void> {
  fireEvent.click(screen.getByRole("tab", { name }));
  await screen.findAllByTestId("kv");
}

/** Infobulles des clés affichées : texte non vide, jamais un identifiant Fluent. */
function keyTips(): string[] {
  return screen.getAllByTestId("kv-key").map((k) => {
    const tip = k.getAttribute("data-tip") ?? "";
    expect(tip.trim(), k.textContent ?? "").not.toBe("");
    expect(tip, k.textContent ?? "").not.toMatch(/^data-/);
    return tip;
  });
}

describe("data panel", () => {
  let writeText: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  });
  afterEach(() => vi.restoreAllMocks());

  test("copy icon puts the value in the clipboard and every key has a tooltip in both languages", async () => {
    covers("DATA.UI.01");
    const tips: Record<string, string[]> = {};
    for (const locale of ["fr", "en"] as const) {
      const r = renderPanel(syntheticDataEngine(), 12, locale);
      await waitFor(() => expect(value("data-poc")).toBe("12"));
      const seqTips = keyTips();
      await openTab(/Transport/);
      await waitFor(() => expect(screen.getAllByTestId("kv").some((el) => el.dataset["key"] === "data-track-audio")).toBe(true));
      tips[locale] = [...seqTips, ...keyTips()];
      r.unmount();
    }
    // Mêmes clés dans les deux langues, infobulles traduites.
    expect(tips["en"]?.length).toBe(tips["fr"]?.length);
    expect(tips["en"]).not.toEqual(tips["fr"]);

    renderPanel(syntheticDataEngine());
    await waitFor(() => expect(value("data-poc")).toBe("12"));
    const poc = row("data-poc");
    // Valeurs en police à chasse fixe, copiables par l'icône.
    expect(within(poc).getByTestId("kv-value").className).toContain("mono");
    await act(async () => {
      fireEvent.click(within(poc).getByTestId("kv-copy"));
      await Promise.resolve();
    });
    expect(writeText).toHaveBeenCalledWith("12");
    await waitFor(() => expect(poc.dataset["copied"]).toBe("true"));
    // Une valeur refusée par le presse-papiers est signalée.
    writeText.mockRejectedValueOnce(new Error("refus"));
    await act(async () => {
      fireEvent.click(within(row("data-size")).getByTestId("kv-copy"));
      await Promise.resolve();
    });
    expect(writeText).toHaveBeenLastCalledWith(within(row("data-size")).getByTestId("kv-text").textContent);
    expect(value("data-size")).toBe("12 357 octets");
    await waitFor(() => expect(screen.getByTestId("data-copy-status").textContent).toMatch(/refus/i));
  });

  test("prediction statistics are announced as coming soon without numbers", async () => {
    covers("DATA.UI.02");
    renderPanel(syntheticDataEngine());
    await waitFor(() => expect(value("data-poc")).toBe("12"));
    const group = screen.getByTestId("data-group-stats");
    expect(within(group).getByTestId("data-soon").textContent).toBe("bientôt");
    const rows = within(group).getAllByTestId("kv");
    expect(rows.map((r) => r.dataset["key"])).toEqual(["data-stat-intra", "data-stat-inter", "data-stat-skip"]);
    expect(group.textContent).not.toMatch(/\d/);
  });

  test("frame data shows stream pts never the index instant", async () => {
    renderPanel(syntheticDataEngine());
    await openTab(/Transport/);
    const item = syntheticFrameItem(12);
    await waitFor(() => expect(value("data-pts")).toContain(plain(formatInt(item.pts ?? 0, "fr"))));
    expect(value("data-pts")).toContain("1,680 s");
    expect(value("data-pts")).not.toContain(plain(formatInt(syntheticIndexTime(12), "fr")));
    expect(value("data-dts")).toContain(plain(formatInt(item.dts ?? 0, "fr")));
    // PTS − PTS0 : par rapport au PTS de la première image du flux.
    expect(value("data-pts-delta")).toBe("21 600 · 0,240 s");
    expect(value("data-pid")).toBe("0x0100 (256)");
    expect(value("data-packet")).toBe(plain(formatInt(item.packet ?? 0, "fr")));
    expect(value("data-offset")).toBe(plain(formatInt(item.offset, "fr")));
    expect(value("data-offset-hex")).toBe(`0x${item.offset.toString(16).toUpperCase()}`);
  });

  test("picture data follows the current frame through its decode index", async () => {
    const nav = syntheticDataEngine();
    const r = renderPanel(nav);
    await waitFor(() => expect(value("data-poc")).toBe("12"));
    expect(value("data-type")).toBe("IDR_W_RADL (19)");
    expect(value("data-params")).toBe("VPS · SPS · PPS · SEI");
    expect(value("data-level")).toBe("4.0 · Main tier");
    expect(value("data-resolution")).toBe("1280 × 720");
    expect(value("data-fps")).toBe("50 i/s · progressif");
    expect(value("data-aspect")).toBe("SAR 1:1 / DAR 16:9");
    expect(value("data-ctb")).toBe("32 × 32");
    expect(value("data-depth")).toBe("10 bits luma / chroma");
    expect(value("data-frames")).toBe("25");
    expect(value("data-duration")).toBe("00:00:00.500");
    act(() => r.store.getState().setCurrent(13));
    await waitFor(() => expect(value("data-poc")).toBe("13"));
    expect(value("data-type")).toBe("TRAIL_R (1)");
    const frameReqs = nav.transport.calls.filter((c) => c.method === "frame_data").map((c) => (c.request as { decode_idx: number }).decode_idx);
    expect(frameReqs).toContain(13);
  });

  test("near discontinuity of a track is shown in its row", async () => {
    renderPanel(syntheticDataEngine({ audioStatus: { type: "near_discontinuity", unaligned: 3 } }));
    await openTab(/Transport/);
    await waitFor(() => expect(value("data-track-audio")).toContain("jusqu’à 3 unités"));
    expect(value("data-track-audio")).toContain("0x0101 AC-3");
    expect(value("data-track-scte35")).toContain("arrivée");
  });
});
