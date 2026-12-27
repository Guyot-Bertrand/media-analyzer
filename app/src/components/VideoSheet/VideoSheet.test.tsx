import type { AnalysisWait, FieldTarget, FramesWindow, JobInfo, SheetRow, UnjudgedReason, VideoSequences, VideoSheet as Sheet } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { RenderLocale } from "../../i18n/locale";
import type { AppState } from "../../store/app";
import { contrast, themeTokens } from "../../test/contrast";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { SHEET_VIDEO, sheetFields, sheetHdr10, sheetLevelRate, sheetLostPackets, sheetOnDemand, sheetSyntaxWarning } from "../../test/fixtures/engineSheets";
import { syntheticJob, syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { VerdictMark } from "./VerdictMark";
import { VideoSheet } from "./VideoSheet";
import { VERDICTS } from "./verdict";
import { WHY_TEXTS } from "./why";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const ONE: VideoSequences = { video: SHEET_VIDEO, sequences: [{ index: 0, first: 0, last: 49 }], truncated: false };
const THREE: VideoSequences = {
  video: SHEET_VIDEO,
  sequences: [
    { index: 0, first: 0, last: 24 },
    { index: 1, first: 25, last: 49 },
    { index: 2, first: 50, last: 99 },
  ],
  truncated: false,
};

let width = 0;
beforeEach(() => {
  width = 1300;
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => width);
});
afterEach(() => vi.restoreAllMocks());

/** Moteur : fiche `sheet`, séquences, image courante au même rang en décodage et en présentation. */
function engine(sheet: () => Sheet, sequences = ONE): FakeTransport {
  return new FakeTransport()
    .on("video_sequences", (r) => ({ type: "ready", session: r.session, value: sequences }))
    .on("video_sheet", (r) => ({ type: "ready", session: r.session, value: { ...sheet(), sequence: r.sequence } }))
    .on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, published: 100, items: [{ pres_idx: r.pres_idx, decode_idx: r.pres_idx }] } as unknown as FramesWindow,
    }))
    .on("report_page", (r) => ({ type: "ready", session: r.session, value: { total: 0, first_row: 0, rows: [], runs: [] } }));
}

function state(over: Partial<AppState> = {}): Partial<AppState> {
  const session = syntheticReadySession();
  return {
    session,
    sessionId: 1,
    index: session.file?.index ?? null,
    published: [{ video: SHEET_VIDEO, published: 100 }],
    current: { video: SHEET_VIDEO, presIdx: 0 },
    selection: { video: SHEET_VIDEO, pid: SHEET_VIDEO },
    settings: syntheticSettings(),
    ...over,
  };
}

const syntaxJob = (over: Partial<JobInfo> = {}): JobInfo => ({ ...syntheticJob(7, "running"), kind: "syntax_check", ...over });

async function show(
  transport: FakeTransport,
  o: { state?: Partial<AppState>; locale?: RenderLocale; onField?: (t: FieldTarget) => void; onMessage?: (seq: number) => void } = {},
) {
  const view = renderWithApp(<VideoSheet onField={o.onField ?? (() => undefined)} onMessage={o.onMessage ?? (() => undefined)} />, {
    transport,
    state: state(o.state),
    ...(o.locale === undefined ? {} : { locale: o.locale }),
  });
  await screen.findByTestId("sheet-body");
  return view;
}

const row = (fact: string): HTMLElement => screen.getByTestId(`sheet-row-${fact}`);
const cell = (fact: string, name: string): string => plain(within(row(fact)).getByTestId(`sheet-${name}`).textContent);

describe("sheet of a video", () => {
  test("seven themes fold and unfold", async () => {
    covers("UI.SHEET.01");
    await show(engine(sheetHdr10));
    const themes = screen.getAllByTestId("sheet-theme");
    expect(themes.map((b) => plain(b.querySelector(".vsh-theme-name")?.textContent))).toEqual(["Image", "Cadence", "Codage", "Couleur", "HDR", "Accès", "Débit"]);
    const first = themes[0] as HTMLElement;
    expect(first).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(first);
    expect(first).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTestId("sheet-row-size")).toBeNull();
    expect(row("frame_rate")).toBeInTheDocument();
    fireEvent.click(first);
    expect(row("size")).toBeInTheDocument();
  });

  test("six_marks_have_labels_and_shapes", () => {
    covers("UI.SHEET.04");
    renderWithApp(
      <>
        {VERDICTS.map((v) => (
          <VerdictMark key={v} verdict={v} />
        ))}
      </>,
    );
    const marks = screen.getAllByRole("img");
    expect(marks.map((m) => plain(m.getAttribute("aria-label")))).toEqual(["conforme", "avertissement", "erreur", "en attente", "sans objet", "non déclaré"]);
    // Formes : le dessin, couleurs retirées, diffère d'une marque à l'autre.
    const shape = (m: HTMLElement): string => (m.querySelector("svg")?.innerHTML ?? "").replace(/(fill|stroke)="[^"]*"/g, "");
    expect(new Set(marks.map(shape)).size).toBe(6);
  });

  test("the three neutral marks reach 4.5 to 1 in both themes", () => {
    covers("UI.SHEET.04");
    const faults: string[] = [];
    for (const theme of ["dark", "light"] as const) {
      const t = themeTokens()[theme];
      for (const mark of ["verdict-pending", "verdict-na", "verdict-undeclared"]) {
        for (const bg of ["bg-1", "bg-2", "bg-hover"]) {
          const ratio = contrast(t[mark] ?? "", t[bg] ?? "");
          if (ratio < 4.5) faults.push(`${theme} ${mark}/${bg} : ${ratio.toFixed(2)}`);
        }
      }
    }
    expect(faults).toEqual([]);
  });

  test("a row asked by another view is shown in its folded theme and focused", async () => {
    covers("UI.SHEET.02");
    const { store } = await show(engine(sheetHdr10));
    const theme = row("profile").closest('[role="rowgroup"]') as HTMLElement;
    fireEvent.click(within(theme).getByTestId("sheet-theme"));
    expect(screen.queryByTestId("sheet-row-profile")).toBeNull();
    act(() => store.getState().openSheet("profile"));
    expect(row("profile")).toHaveFocus();
    expect(store.getState().sheetTarget).toBeNull();
  });

  test("raw value in its column when there is room", async () => {
    covers("UI.SHEET.03");
    await show(engine(sheetLevelRate));
    expect(cell("level", "raw")).toBe("level_idc = 40");
    expect(cell("entropy", "raw")).toBe("entropy_coding_mode_flag = 1 · transform_8x8_mode_flag = 1");
    expect(cell("rap_interval", "raw")).toBe("mesuré sur le flux");
  });

  test("raw value in the tooltip, on hover and on focus, when there is not", async () => {
    covers("UI.SHEET.03");
    width = 800;
    await show(engine(sheetLevelRate));
    const r = row("level");
    expect(within(r).queryByTestId("sheet-raw")).toBeNull();
    fireEvent.mouseEnter(r);
    expect(plain(screen.getByRole("tooltip").textContent)).toContain("level_idc = 40");
    fireEvent.mouseLeave(r);
    expect(screen.queryByRole("tooltip")).toBeNull();
    act(() => r.focus());
    expect(plain(screen.getByRole("tooltip").textContent)).toContain("level_idc = 40");
  });

  test("a very narrow sheet keeps the value, the mark and its cause in the tooltip", async () => {
    covers("UI.SHEET.01", "UI.SHEET.03");
    width = 480;
    await show(engine(sheetHdr10));
    const r = row("range");
    expect(cell("range", "value")).toBe("limitée");
    expect(within(r).getByRole("img", { name: "sans objet" })).toBeInTheDocument();
    fireEvent.mouseEnter(r);
    expect(plain(screen.getByRole("tooltip").textContent)).toContain("Les règles DVB sont coupées dans les réglages");
  });

  test("a row leads to its message and to its field, by mouse and keyboard", async () => {
    const onField = vi.fn();
    const onMessage = vi.fn();
    const sheet = (): Sheet => {
      const s = sheetLevelRate();
      return { ...s, rows: s.rows.map((r) => (r.fact === "level" ? { ...r, messages: 3, first_message: 12 } : r)) };
    };
    await show(engine(sheet), { onField, onMessage });
    const r = row("level");
    const message = within(r).getByTestId("sheet-message");
    expect(plain(message.textContent)).toBe("Message3");
    // Un seul message : pas de compteur ; aucun : bouton inactif.
    expect(plain(within(row("bitrate")).getByTestId("sheet-message").textContent)).toBe("Message");
    expect(within(row("size")).getByTestId("sheet-message")).toBeDisabled();
    fireEvent.click(message);
    fireEvent.click(within(r).getByTestId("sheet-field"));
    expect(onMessage.mock.calls).toEqual([[12]]);
    expect(onField.mock.calls).toEqual([[{ decode_idx: 0, field: "level_idc", id: 0, kind: "sps" }]]);
    fireEvent.keyDown(r, { key: "Enter", ctrlKey: true });
    fireEvent.keyDown(r, { key: "Enter" });
    expect(onMessage).toHaveBeenCalledTimes(2);
    expect(onField).toHaveBeenCalledTimes(2);
    act(() => r.focus());
    fireEvent.keyDown(r, { key: "ArrowDown" });
    expect(row("chroma")).toHaveFocus();
  });

  test("arrows step from one sequence to the next, and the current picture with them", async () => {
    covers("UI.SHEET.01");
    const t = engine(sheetHdr10, THREE).on("frame_data", (r) => ({ type: "ready", session: r.session, value: { video: r.video, entry: { pres_idx: r.decode_idx, decode_idx: r.decode_idx } } }) as never);
    const { store } = await show(t);
    expect(plain(screen.getByTestId("sheet-sequence").textContent)).toBe("Séquence 1 / 3images 0 – 24");
    expect(screen.getByRole("button", { name: "Séquence précédente" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Séquence suivante" }));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(25));
    await waitFor(() => expect(plain(screen.getByTestId("sheet-sequence").textContent)).toBe("Séquence 2 / 3images 25 – 49"));
    // Aller à une image d'une autre séquence change la fiche.
    act(() => store.getState().setCurrent(70));
    await waitFor(() => expect(plain(screen.getByTestId("sheet-sequence").textContent)).toBe("Séquence 3 / 3images 50 – 99"));
    expect(t.calls.filter((c) => c.method === "video_sheet").at(-1)?.request).toEqual({ session: 1, video: SHEET_VIDEO, sequence: 2 });
    expect(screen.getByRole("button", { name: "Séquence suivante" })).toBeDisabled();
  });

  test("the summary counts the messages of the report, not the rows", async () => {
    covers("SHEET.VERDICT.01");
    await show(engine(sheetLevelRate));
    expect(plain(screen.getByTestId("sheet-summary").textContent)).toBe("1erreur0avertissement");
    expect(within(row("level")).getByRole("img", { name: "erreur" })).toBeInTheDocument();
    expect(within(row("bitrate")).getByRole("img", { name: "erreur" })).toBeInTheDocument();
    expect(screen.queryByTestId("sheet-note-syntax")).toBeNull();
  });

  test("a fault of the syntax family, which the summary does not count, is said", async () => {
    await show(engine(sheetSyntaxWarning));
    expect(plain(screen.getByTestId("sheet-summary").textContent)).toBe("0erreur0avertissement");
    expect(within(row("profile")).getByRole("img", { name: "avertissement" })).toBeInTheDocument();
    expect(plain(screen.getByTestId("sheet-note-syntax").textContent)).toContain("famille Syntaxe");
  });
});

describe("values", () => {
  test("values are written in French and in English", async () => {
    covers("UI.SHEET.01");
    const sheet = (): Sheet => {
      const s = sheetHdr10();
      const rows = s.rows.map((r): SheetRow =>
        r.fact === "bitrate"
          ? { ...r, value: { type: "bitrate", nal: [{ bit_rate: 25_000_000, cpb_size: 30_000_000, cbr: false }], vcl: [], vbv: null, measured_max: 23_800_000 } }
          : r,
      );
      return { ...s, rows };
    };
    const fr = await show(engine(sheet));
    const all = (): Record<string, string> => Object.fromEntries(["size", "aspect", "frame_rate", "output_order", "level", "transfer", "hdr_nature", "mastering", "content_light", "rap_interval", "bitrate"].map((f) => [f, cell(f, "value")]));
    expect(all()).toEqual({
      size: "1280 × 720 px",
      aspect: "SAR 1:1 · 16:9",
      frame_rate: "25 im/s",
      output_order: "2 images réordonnées au plus · latence max 4 images",
      level: "Main · 3.1",
      transfer: "PQ (SMPTE ST 2084)",
      hdr_nature: "HDR10",
      mastering: "P3-D65 · 1 000 / 0,0050 cd/m²",
      content_light: "MaxCLL 1 000 · MaxFALL 400 cd/m²",
      rap_interval: "max 1 s · moyenne 1 s",
      bitrate: "HRD 25 Mb/s (VBR, CPB 30 Mbit) · mesuré max 23,8 Mb/s",
    });
    fr.unmount();
    await show(engine(sheet), { locale: "en" });
    expect(all()).toEqual({
      size: "1280 × 720 px",
      aspect: "SAR 1:1 · 16:9",
      frame_rate: "25 fps",
      output_order: "up to 2 pictures reordered · max latency 4 pictures",
      level: "Main · 3.1",
      transfer: "PQ (SMPTE ST 2084)",
      hdr_nature: "HDR10",
      mastering: "P3-D65 · 1,000 / 0.0050 cd/m²",
      content_light: "MaxCLL 1,000 · MaxFALL 400 cd/m²",
      rap_interval: "max 1 s · average 1 s",
      bitrate: "HRD 25 Mb/s (VBR, CPB 30 Mbit) · measured max 23.8 Mb/s",
    });
  });

  test("HEVC coded as fields: the size is said to be the one of a field", async () => {
    await show(engine(sheetFields));
    expect(cell("size", "value")).toBe("1920 × 540 px (une trame) · codé 1920 × 544");
    expect(cell("aspect", "value")).toBe("SAR 1:1 · 32:9 (une trame)");
    expect(cell("frame_rate", "value")).toBe("25 im/s (50 trames/s)");
    expect(cell("scan", "value")).toBe("entrelacé · une trame par image codée");
  });
});

describe("why a row has no verdict", () => {
  test("every reason has its text, short and long, in both languages", async () => {
    covers("SHEET.VERDICT.01");
    for (const locale of ["fr", "en"] as const) {
      for (const why of Object.keys(WHY_TEXTS) as UnjudgedReason[]) {
        const sheet = (): Sheet => {
          const s = sheetHdr10();
          return { ...s, rows: s.rows.map((r) => (r.fact === "size" ? { ...r, verdict: "not_applicable", unjudged: [{ rule: "vid-level-size", why, partial: false }] } : r)) };
        };
        const view = await show(engine(sheet), { locale });
        const short = cell("size", "verdict");
        expect(short, why).toMatch(locale === "fr" ? /^sans objet · \S/ : /^not applicable · \S/);
        expect(short, why).not.toContain("sheet-");
        fireEvent.mouseEnter(row("size"));
        const tip = plain(screen.getByRole("tooltip").textContent);
        expect(tip, why).not.toContain("sheet-");
        expect(tip.length, why).toBeGreaterThan(60);
        view.unmount();
      }
    }
  }, 30_000);

  test("lost packets: intact pictures without fault are said", async () => {
    await show(engine(sheetLostPackets));
    expect(cell("profile", "verdict")).toBe("sans objet · perte dans le flux, le reste sans défaut");
    fireEvent.mouseEnter(row("profile"));
    expect(plain(screen.getByRole("tooltip").textContent)).toContain("Les images intactes ont été contrôlées, sans rien trouver.");
  });

  test("an optional descriptor that is absent is not a missed check", async () => {
    await show(engine(sheetHdr10));
    // Balayage : descripteur absent (permis) et règles DVB coupées, c'est la seconde qui compte.
    expect(cell("scan", "verdict")).toBe("sans objet · règles DVB coupées");
    expect(cell("profile", "verdict")).toBe("conforme");
    expect(cell("mastering", "verdict")).toBe("sans objet · aucune règle ne la juge");
  });
});

describe("the check of the whole stream", () => {
  const off = (wait: AnalysisWait) => (): Sheet => ({ ...sheetOnDemand(), pass: { type: "off" }, wait });

  test.each([
    ["remote_media", "contenu distant", true],
    ["on_demand", "« À la demande »", true],
    ["conformance_off", "coupé dans les réglages", true],
    ["software_decoding", "décodage matériel", true],
    ["no_rule", "toutes les règles", false],
    ["index_incomplete", "l'indexation s'est arrêtée", false],
  ] as const)("not launched (%s): the reason and where to launch it", async (wait, text, launchable) => {
    const t = engine(off(wait)).on("start_analysis", (r) => ({ session: r.session, value: { jobs: [7] } }));
    await show(t);
    const banner = screen.getByTestId("sheet-banner");
    expect(plain(banner.textContent)).toContain(text);
    expect(cell("size", "verdict")).toMatch(/^en attente · /);
    // Jamais « 0 erreur » sans contrôle.
    expect(plain(screen.getByTestId("sheet-summary").textContent)).toContain("pas encore contrôlé");
    const button = within(banner).queryByRole("button", { name: "Lancer le contrôle" });
    if (!launchable) {
      expect(button).toBeNull();
      return;
    }
    expect(button).not.toBeNull();
    // Ligne en attente : renvoi vers le bouton.
    fireEvent.click(within(row("size")).getByRole("button", { name: "contrôle pas lancé" }));
    expect(button).toHaveFocus();
    fireEvent.mouseEnter(row("size"));
    expect(plain(screen.getByRole("tooltip").textContent)).toContain("« Lancer le contrôle », en haut de la fiche");
    expect(cell("bitrate", "value")).toBe("déclaré 9 Mb/s · VBV 224 Kio · mesuré : en attente");
    fireEvent.click(within(banner).getByRole("button", { name: "Lancer le contrôle" }));
    await waitFor(() => expect(t.calls.at(-1)).toEqual({ method: "start_analysis", request: { session: 1, kinds: ["syntax"] } }));
  });

  test("a refused launch is said", async () => {
    await show(engine(off("on_demand")).on("start_analysis", () => ({ type: "session_closed", session: 1 })));
    fireEvent.click(screen.getByRole("button", { name: "Lancer le contrôle" }));
    expect(await screen.findByRole("alert")).toBeInTheDocument();
  });

  test("running: progress, and it can be stopped; read again as it goes", async () => {
    covers("UI.SHEET.01");
    let percent = 42;
    let done = false;
    const sheet = (): Sheet => ({ ...sheetOnDemand(), wait: null, pass: done ? { type: "done" } : { type: "running", percent } });
    const t = engine(sheet).on("cancel_job", () => null);
    await show(t, { state: { jobs: { 7: syntaxJob({ progress: 0.42 }) } } });
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("Contrôle de conformité en cours : 42 %");
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "42");
    expect(cell("size", "verdict")).toBe("en attente · contrôle en cours");
    fireEvent.click(screen.getByRole("button", { name: "Interrompre" }));
    await waitFor(() => expect(t.calls.at(-1)).toEqual({ method: "cancel_job", request: { session: 1, job: 7 } }));
    percent = 80;
    act(() => t.emit({ type: "job", job: syntaxJob({ progress: 0.8 }) }));
    await waitFor(() => expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "80"));
    done = true;
    act(() => t.emit({ type: "job", job: syntaxJob({ state: "done", progress: 1 }) }));
    await waitFor(() => expect(screen.queryByTestId("sheet-banner")).toBeNull());
  });

  test("cancelled and failed: launched again, with the cause of the failure", async () => {
    covers("UI.SHEET.01");
    const cancelled = await show(engine(() => ({ ...sheetOnDemand(), wait: null, pass: { type: "cancelled", percent: 63 } })));
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("Contrôle interrompu à 63 %");
    expect(cell("size", "verdict")).toBe("en attente · contrôle interrompu");
    expect(screen.getByRole("button", { name: "Relancer le contrôle" })).toBeEnabled();
    cancelled.unmount();
    await show(engine(() => ({ ...sheetOnDemand(), wait: null, pass: { type: "failed", percent: 10 } })), {
      state: { jobs: { 7: syntaxJob({ state: "failed", error: { type: "io", kind: "truncated" } }) } },
    });
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toMatch(/Contrôle en échec à 10 % : .*fichier/);
    expect(screen.getByRole("button", { name: "Relancer le contrôle" })).toBeEnabled();
  });

  test("waiting: said to start by itself, at the end of the indexing if it runs", async () => {
    const sheet = (): Sheet => ({ ...sheetOnDemand(), wait: null, pass: { type: "waiting" } });
    const view = await show(engine(sheet));
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("démarre");
    expect(plain(screen.getByTestId("sheet-summary").textContent)).toContain("pas encore contrôlé");
    expect(plain(screen.getByTestId("sheet-banner").textContent)).not.toContain("indexation");
    view.unmount();
    await show(engine(sheet), { state: { index: { bytes_done: 1, bytes_total: 10, complete: false, cancelled: false } } });
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("à la fin de l'indexation");
  });
});

describe("no sheet", () => {
  const noVideo = (): Partial<AppState> => {
    const session = syntheticReadySession();
    return { ...state(), session: { ...session, file: session.file && { ...session.file, videos: [], video: null } }, current: null, selection: { video: null, pid: null } };
  };
  const bare = <VideoSheet onField={() => undefined} onMessage={() => undefined} />;

  test("content without video", async () => {
    covers("UI.SHEET.01");
    const { store } = renderWithApp(bare, { state: { ...noVideo() }, prefs: { hidden: { structure: true, data: false, report: false } } });
    expect(await screen.findByText("Aucune vidéo dans ce contenu")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Voir la structure" }));
    expect(store.getState().prefs.hidden?.structure).toBe(false);
  });

  test("not ready yet: asked again, never an error", async () => {
    let ready = false;
    const t = engine(sheetHdr10).on("video_sheet", (r) => (ready ? { type: "ready", session: r.session, value: sheetHdr10() } : { type: "not_ready", reason: "not_committed" }));
    renderWithApp(bare, { transport: t, state: state() });
    expect(await screen.findByText(/Fiche en préparation/)).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    ready = true;
    expect(await screen.findByTestId("sheet-body", {}, { timeout: 3000 })).toBeInTheDocument();
  });

  test("no parameter set in the whole stream: said, with the message of the report, not waited for", async () => {
    covers("UI.SHEET.01");
    const onMessage = vi.fn();
    const t = engine(sheetHdr10, { ...ONE, sequences: [] }).on("report_page", (r) => ({
      type: "ready",
      session: r.session,
      value: { total: 1, first_row: 0, runs: [], rows: [{ seq: 5, description: { id: "syn-h264-pps-sps-missing", params: [["clause", { type: "text", value: "H.264 §7.4.1.2.1" }], ["value", { type: "int", value: 0 }]] } }] } as never,
    }));
    renderWithApp(<VideoSheet onField={() => undefined} onMessage={onMessage} />, { transport: t, state: state() });
    expect(await screen.findByText("Paramètres actifs illisibles")).toBeInTheDocument();
    expect(plain(screen.getByTestId("sheet-empty").textContent)).toContain("Aucun SPS lisible");
    expect(await screen.findByText(/SPS/, { selector: "[data-testid=sheet-empty-cause]" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Aller au message" }));
    expect(onMessage).toHaveBeenCalledWith(5);
    expect(t.calls.some((c) => c.method === "video_sheet")).toBe(false);
  });

  test("no parameter set yet while the indexing runs: said so", async () => {
    const t = engine(sheetHdr10, { ...ONE, sequences: [] });
    renderWithApp(bare, { transport: t, state: state({ index: { bytes_done: 1, bytes_total: 10, complete: false, cancelled: false } }) });
    expect(await screen.findByText(/n'a pas encore trouvé/)).toBeInTheDocument();
  });

  test("unreadable sequence: the check that would tell why can be launched from there", async () => {
    const t = engine(() => ({ ...sheetOnDemand(), facts: "unread", rows: [] })).on("start_analysis", (r) => ({ session: r.session, value: { jobs: [7] } }));
    renderWithApp(bare, { transport: t, state: state() });
    expect(await screen.findByText("Paramètres actifs illisibles")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Lancer le contrôle" }));
    await waitFor(() => expect(t.calls.some((c) => c.method === "start_analysis")).toBe(true));
  });
});
