import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { syntheticDataEngine, syntheticIndexTime } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticFrameItem, type SyntheticNav } from "../../test/fixtures/syntheticNav";
import { renderWithApp } from "../../test/render";
import type { RenderLocale } from "../../i18n/locale";
import { formatInt } from "../../i18n/format";
import type { AlignRuleName, TrackKindName, UnitKindName } from "@contract";
import { makeBundles } from "../../i18n/bundles";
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

  /** `frames_window` retenue pour les images de `held` jusqu'à `release`. */
  function holdWindows(nav: SyntheticNav, held: (video: number, pres: number) => boolean): { release: () => void } {
    const waiting: (() => void)[] = [];
    nav.transport.on("frames_window", (r) => {
      const answer = {
        type: "ready" as const,
        session: r.session,
        value: { video: r.video, mode: r.mode, published: 25, items: [syntheticFrameItem(r.pres_idx)] },
      };
      return held(r.video, r.pres_idx) ? new Promise((resolve) => waiting.push(() => resolve(answer))) : answer;
    });
    return { release: () => waiting.splice(0).forEach((f) => f()) };
  }

  test("a step keeps the rows mounted while the next picture is read", async () => {
    const nav = syntheticDataEngine();
    const { release } = holdWindows(nav, (_, pres) => pres === 13);
    const r = renderPanel(nav);
    await waitFor(() => expect(value("data-poc")).toBe("12"));
    const body = screen.getByRole("tabpanel");
    expect(body).not.toHaveAttribute("aria-busy");
    const before = screen.getAllByTestId("kv");
    act(() => r.store.getState().setCurrent(13));
    // Image 13 en lecture : lignes de l'image 12 gardées (dites en cours), pas d'état « Chargement ».
    expect(screen.queryAllByTestId("kv")).toEqual(before);
    expect(body).toHaveAttribute("aria-busy", "true");
    await act(async () => {
      release();
      await Promise.resolve();
    });
    await waitFor(() => expect(value("data-poc")).toBe("13"));
    expect(body).not.toHaveAttribute("aria-busy");
    expect(screen.getAllByTestId("kv")).toEqual(before);
    const reads = nav.transport.calls.filter((c) => c.method === "frame_data").map((c) => (c.request as { decode_idx: number }).decode_idx);
    expect(reads).toEqual([syntheticFrameItem(12).decode_idx, syntheticFrameItem(13).decode_idx]);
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

  test("rows of another track are never kept while the new one is read", async () => {
    const nav = syntheticDataEngine();
    const OTHER = SYNTHETIC_VIDEO + 1;
    holdWindows(nav, (video) => video === OTHER);
    const { store } = renderPanel(nav);
    await waitFor(() => expect(value("data-poc")).toBe("12"));
    act(() => store.setState({ current: { video: OTHER, presIdx: 12 }, published: [{ video: OTHER, published: 25 }] }));
    expect(screen.queryAllByTestId("kv")).toEqual([]);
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

