import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { syntheticAlignment, syntheticDataEngine, syntheticFrameData, syntheticIndexTime } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticFrameItem, type SyntheticNav } from "../../test/fixtures/syntheticNav";
import { renderWithApp } from "../../test/render";
import type { RenderLocale } from "../../i18n/locale";
import type { JSX } from "react";
import { sheetFields } from "../../test/fixtures/engineSheets";
import { formatInt } from "../../i18n/format";
import type { AlignRuleName, TrackKindName, TrackUnitsView, UnitKindName } from "@contract";
import { makeBundles } from "../../i18n/bundles";
import { SheetProvider } from "../VideoSheet/SheetProvider";
import { DataPanel } from "./DataPanel";

// Rendus des lignes : l'infobulle de la clé est rendue avec sa ligne.
const rowRenders = vi.hoisted(() => ({ keys: [] as string[] }));
vi.mock("../Tooltip/Tooltip", async (orig) => {
  const actual = await orig<typeof import("../Tooltip/Tooltip")>();
  return {
    ...actual,
    Tooltip: (props: Parameters<typeof actual.Tooltip>[0]) => {
      const child = props.children as { props: { "data-testid"?: string; children?: unknown } };
      if (child.props["data-testid"] === "kv-key") rowRenders.keys.push(String(child.props.children));
      return actual.Tooltip(props);
    },
  };
});

/** Noms du contrat qui composent des identifiants Fluent (exhaustivité vérifiée à la compilation). */
const TRACK_KINDS: Record<TrackKindName["type"], true> = { audio: true, subtitles: true, teletext: true, scte35: true, video_other: true, data: true };
const RULES: Record<AlignRuleName, true> = { overlap: true, last_at_or_before: true, starts_in: true };
const UNIT_KINDS: Record<UnitKindName, true> = { audio_frame: true, pes: true, section: true };

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

function renderPanel(nav: SyntheticNav, presIdx = 12, locale: RenderLocale = "fr", wrap: (panel: JSX.Element) => JSX.Element = (panel) => panel) {
  return renderWithApp(wrap(<DataPanel />), {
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
  test("profile_row_of_data_panel_opens_sheet", async () => {
    covers("UI.SHEET.02");
    const { store } = renderPanel(syntheticDataEngine());
    await waitFor(() => expect(value("data-poc")).toBe("12"));
    for (const [key, fact] of [
      ["data-profile", "profile"],
      ["data-level", "level"],
    ] as const) {
      fireEvent.click(within(row(key)).getByTestId("data-open-sheet"));
      expect(store.getState().viewRequest?.tab).toBe("syntax");
      expect(store.getState().sheetTarget?.fact).toBe(fact);
    }
    expect(within(row("data-codec")).queryByTestId("data-open-sheet")).toBeNull();
  });

  let writeText: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  });
  afterEach(() => vi.restoreAllMocks());

  test("size and aspect of a stream coded in fields are said to be those of one field", async () => {
    covers("DATA.SEQ.01");
    const nav = syntheticDataEngine();
    nav.transport
      .on("video_sequences", (r) => ({ type: "ready", session: r.session, value: { video: r.video, sequences: [{ index: 0, first: 0, last: 24 }], truncated: false } }))
      .on("video_sheet", (r) => ({ type: "ready", session: r.session, value: { ...sheetFields(), video: r.video } }));
    renderPanel(nav, 12, "fr", (panel) => <SheetProvider>{panel}</SheetProvider>);
    await waitFor(() => expect(value("data-resolution")).toMatch(/^\d+ × \d+ \(une trame\)$/));
    expect(value("data-aspect")).toMatch(/DAR \d+:\d+ \(une trame\)$/);
    // La mention n'est pas copiée avec la valeur.
    fireEvent.click(within(screen.getAllByTestId("kv").find((el) => el.dataset["key"] === "data-resolution") as HTMLElement).getByTestId("kv-value"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(expect.stringMatching(/^\d+ × \d+$/)));
  });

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
    // Une seule ligne copiée à la fois.
    await act(async () => {
      fireEvent.click(within(row("data-decode")).getByTestId("kv-copy"));
      await Promise.resolve();
    });
    await waitFor(() => expect(row("data-decode").dataset["copied"]).toBe("true"));
    expect(poc.dataset["copied"]).toBe("false");
    expect(screen.getAllByTestId("kv").filter((el) => el.dataset["copied"] === "true")).toHaveLength(1);
    // L'infobulle de la valeur explique la clé, puis la copie ; une valeur non copiable reste focalisable.
    const tip = within(poc).getByTestId("kv-value").getAttribute("data-tip") ?? "";
    expect(tip).toContain("PicOrderCntVal");
    expect(tip).toContain("copier");
    const stat = within(screen.getByTestId("data-group-stats")).getAllByTestId("kv-value")[0];
    expect(stat?.tabIndex).toBe(0);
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

  test("data panel ids built from engine names exist in both catalogs", () => {
    const ids = [
      ...Object.keys(TRACK_KINDS).map((k) => `data-track-${k}`),
      ...Object.keys(RULES).map((r) => `data-rule-${r}-tip`),
      ...Object.keys(UNIT_KINDS).map((u) => `data-units-${u}`),
      ...["intra", "inter", "skip"].map((k) => `data-stat-${k}`),
      ...["seq", "ts"].flatMap((tab) => [`data-tab-${tab}`, `data-tab-${tab}-tip`]),
    ];
    for (const l of ["fr", "en"] as const) {
      const [ui] = makeBundles(l);
      for (const id of ids) expect(ui?.hasMessage(id), `${l} ${id}`).toBe(true);
    }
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

  test("pts delta is marked estimated and hidden across a discontinuity", async () => {
    const nav = syntheticDataEngine();
    // Image 12 : PTS estimé ; image 13 : PTS revenu avant celui de l'image 0.
    nav.transport.on("frames_window", (r) => {
      const item = syntheticFrameItem(r.pres_idx);
      const over =
        r.pres_idx === 12 ? { pts_estimated: true, dts: null } : r.pres_idx === 13 ? { pts: 1_000 } : {};
      return { type: "ready", session: r.session, value: { video: r.video, mode: r.mode, published: 25, items: [{ ...item, ...over }] } };
    });
    const r = renderPanel(nav);
    await openTab(/Transport/);
    await waitFor(() => expect(value("data-pts-delta")).toBe("21 600 · 0,240 s (estimé, absent du flux)"));
    expect(value("data-dts")).toBe("—");
    act(() => r.store.getState().setCurrent(13));
    await waitFor(() => expect(value("data-pts")).toContain("1 000"));
    expect(value("data-pts-delta")).toBe("—");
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

  test("a step renders again only the rows whose value changes", async () => {
    const nav = syntheticDataEngine();
    const r = renderPanel(nav);
    await waitFor(() => expect(value("data-poc")).toBe("12"));
    const texts = (): Map<string, string> =>
      new Map(screen.getAllByTestId("kv").map((el) => [el.querySelector('[data-testid="kv-key"]')?.textContent ?? "", plain(within(el).getByTestId("kv-text").textContent)]));
    const before = texts();
    rowRenders.keys.length = 0;
    act(() => r.store.getState().setCurrent(13));
    await waitFor(() => expect(value("data-poc")).toBe("13"));
    const changed = [...texts()].filter(([k, v]) => before.get(k) !== v).map(([k]) => k);
    expect(changed.length).toBeGreaterThan(0);
    expect(changed.length).toBeLessThan(before.size / 2);
    // La ligne du type d'image porte un badge (élément neuf à chaque rendu) : elle change aussi.
    expect([...new Set(rowRenders.keys)].sort()).toEqual([...changed].sort());
  });

  test("only normative names are marked untranslatable in the sequence data", async () => {
    renderPanel(syntheticDataEngine());
    await waitFor(() => expect(value("data-level")).toBe("4.0 · Main tier"));
    const text = (keyId: string): HTMLElement => within(row(keyId)).getByTestId("kv-text");
    // Profil nommé par la norme : jamais traduit ; niveau rendu par un message du moteur
    // (`syn-level`) : traduisible, comme un profil qui serait un message.
    expect(text("data-profile")).toHaveAttribute("translate", "no");
    expect(text("data-level")).not.toHaveAttribute("translate");
    expect(text("data-codec")).toHaveAttribute("translate", "no");
  });

  // Tâche 17c (relevé de la Tâche 3) : `alignment` en `not_published` pendant l'indexation est relu
  // quand l'index avance, sans attendre le pas suivant.
  test("alignment not yet published is read again when the index moves", async () => {
    const nav = syntheticDataEngine();
    let published = false;
    nav.transport.on("alignment", (r) =>
      published
        ? { type: "ready", session: r.session, value: syntheticAlignment(r.video, r.pres_idx, { type: "complete" }) }
        : { type: "not_ready", reason: "not_published" },
    );
    renderPanel(nav);
    await openTab(/Transport/);
    await waitFor(() => expect(screen.getByRole("alert")).toBeInTheDocument());
    published = true;
    act(() =>
      nav.transport.emit({
        type: "index_progress",
        session: 1,
        index: { bytes_done: 10, bytes_total: 1_000, complete: false, cancelled: false },
        frames: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      }),
    );
    await waitFor(() => expect(value("data-track-audio")).toContain("0x0101"));
    expect(screen.queryAllByRole("alert")).toEqual([]);
  });

  // Revue finale de M8a (T20) : une piste ID3 (`stream_type` 0x15) est faite de PES ; sans unité
  // dans l'image, elle dit « 0 PES », jamais « 0 section ».
  test("an id3 data track counts pes units, never sections", async () => {
    const nav = syntheticDataEngine();
    nav.transport.on("alignment", (r) => {
      const a = syntheticAlignment(r.video, r.pres_idx, { type: "complete" });
      const id3: TrackUnitsView = {
        pid: 0x01f5,
        kind: { type: "data" },
        unit: "pes",
        rule: "starts_in",
        status: { type: "complete" },
        units: [],
        unplaced: 0,
      };
      return { type: "ready", session: r.session, value: { ...a, tracks: [...a.tracks, id3] } };
    });
    renderPanel(nav);
    await openTab(/Transport/);
    await waitFor(() => expect(value("data-track-data")).toContain("0x01F5"));
    expect(value("data-track-data")).toContain("0 PES");
    expect(value("data-track-data")).not.toContain("section");
  });

  test("near discontinuity of a track is shown in its row", async () => {
    renderPanel(syntheticDataEngine({ audioStatus: { type: "near_discontinuity", unaligned: 3 } }));
    await openTab(/Transport/);
    await waitFor(() => expect(value("data-track-audio")).toContain("jusqu’à 3 unités"));
    expect(value("data-track-audio")).toContain("0x0101 AC-3");
    expect(value("data-track-scte35")).toContain("arrivée");
  });

  test("a picture missing from the window waits for the index and never takes another picture", async () => {
    const nav = syntheticDataEngine();
    let indexed = false;
    nav.transport.on("frames_window", (r) => {
      // Avant l'index : la fenêtre rend une autre image (la plus proche publiée), jamais la courante.
      const items = indexed ? [syntheticFrameItem(r.pres_idx)] : r.pres_idx === 0 ? [syntheticFrameItem(0)] : [syntheticFrameItem(24)];
      return { type: "ready", session: r.session, value: { video: r.video, mode: r.mode, published: 25, items } };
    });
    const { store } = renderPanel(nav, 30);
    expect(await screen.findByText("Image 30 pas encore indexée")).toBeInTheDocument();
    expect(screen.queryAllByTestId("kv")).toEqual([]);
    // L'index avance : la fenêtre est relue et l'image 30 se montre.
    indexed = true;
    act(() => store.setState({ published: [{ video: SYNTHETIC_VIDEO, published: 31 }] }));
    await waitFor(() => expect(value("data-poc")).toBe("30"));
    expect(screen.queryByText("Image 30 pas encore indexée")).toBeNull();
  });

  test("a picture the cancelled indexing never reached is said so, not loading", async () => {
    const nav = syntheticDataEngine();
    nav.transport.on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 25, items: [] },
    }));
    const { store } = renderPanel(nav, 30);
    expect(await screen.findByText("Image 30 pas encore indexée")).toBeInTheDocument();
    act(() => store.setState({ index: { bytes_done: 900_000, bytes_total: 1_880_000, complete: false, cancelled: true } }));
    expect(await screen.findByText("Image 30 non indexée")).toBeInTheDocument();
    expect(plain(screen.getByText(/L’indexation s’est arrêtée/).textContent)).toContain("annulée ou en échec");
  });

  test("sequence statistics are read again each time the published frames double, and at the end", async () => {
    // Machine chargée simulée : l'horloge du planificateur de React avance de 50 ms à chaque
    // lecture, il rend donc la main entre l'affichage d'une lecture et ses effets différés. Un
    // événement reçu entre les deux ne doit pas être jugé d'après la lecture d'avant (cause de
    // l'instabilité de ce test, relevée en Tâche 8). Espion retiré après le test.
    let clock = 0;
    vi.spyOn(performance, "now").mockImplementation(() => (clock += 50));
    const nav = syntheticDataEngine();
    let published = 10;
    nav.transport.on("seq_stats", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, published, duration: published * 1_800, mean_bps: 800_000 },
    }));
    renderPanel(nav, 0);
    await waitFor(() => expect(value("data-frames")).toBe("10"));
    const reads = (): number => nav.transport.calls.filter((c) => c.method === "seq_stats").length;
    const progress = (n: number, complete = false): void => {
      published = n;
      act(() =>
        nav.transport.emit({
          type: "index_progress",
          session: 1,
          index: { bytes_done: n, bytes_total: 1_000, complete, cancelled: false },
          frames: [{ video: SYNTHETIC_VIDEO, published: n }],
        }),
      );
    };
    const first = reads();
    // 15 < 2 × 10 : pas de relecture ; 20 : relue.
    progress(15);
    progress(19);
    expect(reads()).toBe(first);
    progress(20);
    await waitFor(() => expect(value("data-frames")).toBe("20"));
    expect(reads()).toBe(first + 1);
    // 30 < 2 × 20 : rien ; 40 : relue ; fin de l'index : relue.
    progress(30);
    expect(reads()).toBe(first + 1);
    progress(40);
    await waitFor(() => expect(value("data-frames")).toBe("40"));
    progress(41, true);
    await waitFor(() => expect(value("data-frames")).toBe("41"));
    expect(reads()).toBe(first + 3);
  });

  test("the statistics cadence starts again from the new track when the video changes", async () => {
    const nav = syntheticDataEngine();
    const OTHER = SYNTHETIC_VIDEO + 1;
    let release: (() => void) | null = null;
    nav.transport.on("seq_stats", (r) =>
      r.video === OTHER
        ? new Promise((resolve) => {
            release = () =>
              resolve({ type: "ready", session: r.session, value: { video: OTHER, published: 15, duration: 0, mean_bps: 0 } });
          })
        : { type: "ready", session: r.session, value: { video: r.video, published: 10, duration: 0, mean_bps: 0 } },
    );
    const { store } = renderPanel(nav, 0);
    await waitFor(() => expect(value("data-frames")).toBe("10"));
    const reads = (): number =>
      nav.transport.calls.filter((c) => c.method === "seq_stats" && (c.request as { video: number }).video === OTHER).length;
    act(() => store.setState({ current: { video: OTHER, presIdx: 0 }, published: [{ video: OTHER, published: 25 }] }));
    await waitFor(() => expect(reads()).toBe(1));
    // Pendant la lecture de la nouvelle piste, 20 images publiées : jamais comparées aux 10 de l'autre.
    act(() =>
      nav.transport.emit({
        type: "index_progress",
        session: 1,
        index: { bytes_done: 1, bytes_total: 1_000, complete: false, cancelled: false },
        frames: [{ video: OTHER, published: 20 }],
      }),
    );
    act(() => release?.());
    await waitFor(() => expect(value("data-frames")).toBe("15"));
    expect(reads()).toBe(1);
  });
});


describe("data panel of an mp4", () => {
  function renderMp4(nav: SyntheticNav, locale: RenderLocale = "fr") {
    const base = syntheticReadySession(1);
    const session = { ...base, file: base.file === null ? null : { ...base.file, root: { type: "bmff" as const, kind: "mp4" as const } } };
    nav.transport.on("frame_data", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        ...syntheticFrameData(r.decode_idx, r.video),
        mp4: { track_id: 1, sample: r.decode_idx + 1, dts: 6_400, timescale: 12_800, cts_offset: 1_024, offset: 0x2e1c40b8, size: 9_000, chunk: 3_600, fragment: null },
      },
    }));
    nav.transport.on("alignment", (r) => {
      const a = syntheticAlignment(r.video, r.pres_idx, { type: "complete" });
      const audio = a.tracks[0]!;
      return {
        type: "ready",
        session: r.session,
        value: { ...a, tracks: [{ ...audio, pid: 2, units: audio.units.map((u, i) => ({ ...u, pid: 2, pts33: null, raw_time: 24_000 + i * 1_024 })) }] },
      };
    });
    return renderWithApp(<DataPanel />, {
      transport: nav.transport,
      locale,
      state: {
        sessionId: 1,
        session,
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 12 },
        published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
        index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
      },
    });
  }

  test("the Transport tab of the panel has the MP4 group with its six fields and tips", async () => {
    renderMp4(syntheticDataEngine());
    await openTab(/Transport/);
    await waitFor(() => expect(value("data-mp4-track")).toBe("1"));
    const group = screen.getByTestId("data-group-mp4");
    expect(within(group).getAllByTestId("kv").map((r) => r.dataset["key"])).toEqual([
      "data-mp4-track",
      "data-mp4-sample",
      "data-mp4-timestamp",
      "data-mp4-cts",
      "data-mp4-position",
      "data-mp4-chunk",
    ]);
    expect(value("data-mp4-sample")).toBe("13");
    expect(value("data-mp4-timestamp")).toBe("6 400 · 0,500 s");
    expect(value("data-mp4-cts")).toBe("+1 024 · 0,080 s");
    // Espace insécable avant l'unité.
    expect(within(row("data-mp4-timestamp")).getByTestId("kv-text").textContent).toBe("6\u202f400 · 0,500\u00a0s");
    expect(value("data-mp4-position")).toBe("0x2E1C40B8");
    expect(value("data-mp4-chunk")).toBe("3 600");
    expect(within(row("data-mp4-track")).getByTestId("kv-key").getAttribute("data-tip")).toBe("track_ID (tkhd)");
    keyTips();
    // Pas de groupe Transport du TS (PID, PTS) pour un MP4.
    expect(screen.queryByTestId("data-group-ts")).toBeNull();
    // Unités des autres pistes : leur instant brut dans le repère de la piste.
    await waitFor(() => expect(screen.getByTestId("data-group-tracks").textContent).toContain("24"));
    expect(plain(screen.getByTestId("data-group-tracks").textContent)).toContain("t 24 000");
    expect(plain(screen.getByTestId("data-group-tracks").textContent)).toContain("track_ID 2");
  });

  test("the MP4 group is in english too", async () => {
    renderMp4(syntheticDataEngine(), "en");
    await openTab(/Transport/);
    await waitFor(() => expect(value("data-mp4-track")).toBe("1"));
    expect(screen.getAllByTestId("kv-key").map((k) => k.textContent).slice(0, 6)).toEqual([
      "Track ID",
      "Sample ID",
      "Timestamp",
      "CTS offset",
      "Position",
      "Chunk",
    ]);
    expect(value("data-mp4-timestamp")).toBe("6,400 · 0.500 s");
  });
});
