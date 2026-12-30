import type { AnalysisWait, FieldTarget, FramesWindow, JobInfo, SheetRow, UnjudgedReason, VideoSequences, VideoSheet as Sheet } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { RenderLocale } from "../../i18n/locale";
import type { AppState } from "../../store/app";
import { contrast, themeTokens } from "../../test/contrast";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { SHEET_VIDEO, sheetFields, sheetHdr10, sheetLevelRate, sheetLostPackets, sheetOnDemand, sheetSyntaxWarning } from "../../test/fixtures/engineSheets";
import { syntheticJob, syntheticReadySession, syntheticSettings, syntheticSettingsFor } from "../../test/fixtures/syntheticEngine";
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
    expect(plain(screen.getByTestId("sheet-sequence").textContent)).toBe("Séquence 1 / 3images 0 – 24 (ordre de décodage)");
    expect(screen.getByRole("button", { name: "Séquence précédente" })).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(screen.getByRole("button", { name: "Séquence suivante" }));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(25));
    await waitFor(() => expect(plain(screen.getByTestId("sheet-sequence").textContent)).toBe("Séquence 2 / 3images 25 – 49 (ordre de décodage)"));
    // Aller à une image d'une autre séquence change la fiche.
    act(() => store.getState().setCurrent(70));
    await waitFor(() => expect(plain(screen.getByTestId("sheet-sequence").textContent)).toBe("Séquence 3 / 3images 50 – 99 (ordre de décodage)"));
    // Le numéro s'écrit au rendu, la demande part dans l'effet qui le suit.
    await waitFor(() => expect(t.calls.filter((c) => c.method === "video_sheet").at(-1)?.request).toEqual({ session: 1, video: SHEET_VIDEO, sequence: 2 }));
    expect(screen.getByRole("button", { name: "Séquence suivante" })).toHaveAttribute("aria-disabled", "true");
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

  test("a value made only of names is marked not to translate, a written one is not", async () => {
    covers("I18N.PSEUDO.01");
    await show(engine(sheetHdr10));
    const value = (fact: string): HTMLElement => within(row(fact)).getByTestId("sheet-value");
    expect(value("profile")).toHaveAttribute("translate", "no");
    expect(value("aspect")).toHaveAttribute("translate", "no");
    expect(value("scan")).not.toHaveAttribute("translate");
    expect(screen.getByTestId("video-sheet").querySelector(".vsh-about")).toHaveAttribute("translate", "no");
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
    await show(t, { state: { settings: syntheticSettingsFor(wait) } });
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

describe("the true state of the check, everywhere", () => {
  const bare = <VideoSheet onField={() => undefined} onMessage={() => undefined} />;
  const conformance = { auto: true, order: true, profile: true, level: true, output: true, systems: true, dvb: false, hdr: true };
  const withRules = (over: Partial<typeof conformance>): Partial<AppState> => ({ settings: { ...syntheticSettings(), conformance: { ...conformance, ...over } } });
  const summary = (): string => plain(screen.getByTestId("sheet-summary").textContent);

  test("a reason the settings no longer give is not repeated", async () => {
    await show(engine(() => ({ ...sheetOnDemand(), wait: "conformance_off" })), { state: withRules({ auto: true }) });
    const text = plain(screen.getByTestId("sheet-banner").textContent);
    expect(text).toContain("les réglages ont changé depuis l'ouverture");
    expect(text).not.toContain("est coupé");
    expect(within(screen.getByTestId("sheet-banner")).getByRole("button", { name: "Lancer le contrôle" })).toBeEnabled();
  });

  test("rules turned on after the check: said, and launched again from there", async () => {
    const t = engine(sheetHdr10).on("start_analysis", (r) => ({ session: r.session, value: { jobs: [8] } }));
    await show(t, { state: withRules({ dvb: true }) });
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("Réglages changés depuis ce contrôle");
    fireEvent.mouseEnter(row("range"));
    const tip = plain(screen.getByRole("tooltip").textContent);
    expect(tip).toContain("Les règles DVB étaient coupées lors de ce contrôle");
    expect(tip).not.toContain("sont coupées");
    expect(tip).toContain("« Relancer le contrôle », en haut de la fiche");
    fireEvent.click(screen.getByRole("button", { name: "Relancer le contrôle" }));
    await waitFor(() => expect(t.calls.some((c) => c.method === "start_analysis")).toBe(true));
  });

  test("the banner names the rules turned on since", async () => {
    await show(engine(sheetHdr10), { state: withRules({ dvb: true }) });
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("règles DVB, activées depuis, n'ont pas été jugées");
  });

  test("rules turned off after the check: its verdicts still count them, which is said", async () => {
    covers("UI.CONF.SET.01");
    const t = engine(sheetLevelRate).on("start_analysis", (r) => ({ session: r.session, value: { jobs: [8] } }));
    const { store } = await show(t, { state: withRules({}) });
    expect(screen.queryByTestId("sheet-banner")).toBeNull();
    act(() => store.setState(withRules({ level: false })));
    const text = (): string => plain(screen.getByTestId("sheet-banner").textContent);
    expect(text()).toContain("règles de niveau, coupées depuis, comptent encore dans les verdicts et le rapport");
    expect(within(row("level")).getByRole("img", { name: "erreur" })).toBeInTheDocument();
    act(() => store.setState(withRules({ level: false, dvb: true })));
    expect(text()).toContain("règles DVB, activées depuis, n'ont pas été jugées");
    expect(text()).toContain("règles de niveau, coupées depuis");
    fireEvent.click(screen.getByRole("button", { name: "Relancer le contrôle" }));
    await waitFor(() => expect(t.calls.some((c) => c.method === "start_analysis")).toBe(true));
  });

  test("a rule that never applies to the content is no change", async () => {
    const mp4 = (): Sheet => {
      const s = sheetHdr10();
      return { ...s, rules: (s.rules ?? []).filter((r) => r.family !== "dvb" && r.family !== "systems") };
    };
    await show(engine(mp4), { state: withRules({ dvb: true, systems: false }) });
    expect(screen.queryByTestId("sheet-banner")).toBeNull();
  });

  test("an unreadable sequence says it too, though it has no row", async () => {
    renderWithApp(bare, { transport: engine(() => ({ ...sheetHdr10(), facts: "unread", rows: [] })), state: state(withRules({ dvb: true })) });
    await screen.findByText("Paramètres actifs illisibles");
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("activées depuis");
  });

  const PARTIAL = [
    ["running", { type: "running", percent: 40 }],
    ["cancelled", { type: "cancelled", percent: 40 }],
    ["failed", { type: "failed", percent: 40 }],
  ] as const;

  test.each(PARTIAL)("rules changed since the start of a check that is not finished are said (%s)", async (_name, pass) => {
    covers("UI.CONF.SET.01");
    const { store } = await show(engine(() => ({ ...sheetLevelRate(), pass })), { state: withRules({}) });
    const text = (): string => plain(screen.getByTestId("sheet-banner").textContent);
    expect(text()).toContain("40 %");
    expect(text()).not.toContain("Réglages changés");
    act(() => store.setState(withRules({ dvb: true })));
    expect(text()).toContain("40 %");
    expect(text()).toMatch(/Réglages changés depuis.* règles DVB, activées depuis/);
    act(() => store.setState(withRules({ level: false })));
    expect(text()).toMatch(/règles de niveau, coupées depuis/);
    expect(screen.queryAllByRole("button", { name: "Relancer le contrôle" })).toHaveLength(pass.type === "running" ? 0 : 1);
  });

  test("the DVB pill is what the check judged, the setting as long as there is none", async () => {
    covers("VCONF.DVB.01");
    const pill = (): string => plain(screen.getByTestId("sheet-dvb").textContent);
    for (const pass of [{ type: "done" } as const, ...PARTIAL.map((p) => p[1])]) {
      const judged = (on: boolean) => (): Sheet => {
        const s = sheetHdr10();
        return { ...s, pass, rules: (s.rules ?? []).map((r) => (r.family === "dvb" ? { ...r, on } : r)) };
      };
      const off = await show(engine(judged(false)), { state: withRules({ dvb: true }) });
      expect(pill(), pass.type).toBe("DVB : non");
      off.unmount();
      const on = await show(engine(judged(true)), { state: withRules({ dvb: false }) });
      expect(pill(), pass.type).toBe("DVB : oui");
      on.unmount();
    }
    const { store } = await show(engine(sheetOnDemand), { state: withRules({ dvb: true }) });
    expect(pill()).toBe("DVB : oui");
    act(() => store.setState(withRules({ dvb: false })));
    expect(pill()).toBe("DVB : non");
  });

  test("software decoding is no longer the reason once analyses always start", async () => {
    const launch = (l: "auto" | "always"): Partial<AppState> => ({ settings: { ...syntheticSettings(), analysis: { launch: l } } });
    const { store } = await show(engine(() => ({ ...sheetOnDemand(), wait: "software_decoding" })), { state: launch("auto") });
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("sans décodage matériel");
    act(() => store.setState(launch("always")));
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("les réglages ont changé depuis l'ouverture");
  });

  test("a finished check that matches the settings has no banner", async () => {
    await show(engine(sheetHdr10), { state: withRules({}) });
    expect(screen.queryByTestId("sheet-banner")).toBeNull();
  });

  test.each([
    ["running", { type: "running", percent: 12 }, null, "Contrôle de conformité en cours : 12 %"],
    ["waiting", { type: "waiting" }, null, "démarre"],
    ["failed", { type: "failed", percent: 10 }, null, "Contrôle en échec"],
    ["no_rule", { type: "off" }, "no_rule", "toutes les règles de conformité sont coupées"],
    ["index_incomplete", { type: "off" }, "index_incomplete", "l'indexation s'est arrêtée"],
  ] as const)("unreadable sequence: the check is still said (%s)", async (_name, pass, wait, text) => {
    renderWithApp(bare, {
      transport: engine(() => ({ ...sheetOnDemand(), facts: "unread", rows: [], pass, wait })),
      state: state({ settings: syntheticSettingsFor(wait ?? "software_decoding") }),
    });
    await screen.findByText("Paramètres actifs illisibles");
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain(text);
  });

  test("no sequence at all: a running check is said and can be stopped", async () => {
    const t = engine(sheetHdr10, { ...ONE, sequences: [] }).on("cancel_job", () => null);
    renderWithApp(bare, { transport: t, state: state({ jobs: { 7: syntaxJob({ progress: 0.3 }) } }) });
    await screen.findByText("Paramètres actifs illisibles");
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("en cours : 30 %");
    expect(screen.getByRole("button", { name: "Interrompre" })).toBeEnabled();
  });

  test("unreadable sequence: a message about something else is no cause, and the launch stays", async () => {
    const message = (seq: number, decode_idx: number) => ({
      seq,
      frame: { video: SHEET_VIDEO, decode_idx, pres_idx: null },
      description: { id: "syn-h264-pps-sps-missing", params: [["clause", { type: "text", value: "H.264 §7.4.1.2.1" }], ["value", { type: "int", value: 0 }]] },
    });
    const rows = [message(4, 3)];
    const t = engine(() => ({ ...sheetOnDemand(), facts: "unread", rows: [], wait: null, pass: { type: "cancelled", percent: 40 } }), THREE).on(
      "report_page",
      (r) => ({ type: "ready", session: r.session, value: { total: rows.length, first_row: 0, runs: [], rows } as never }),
    );
    const view = renderWithApp(bare, { transport: t, state: state({ current: { video: SHEET_VIDEO, presIdx: 30 } }) });
    await screen.findByText("Paramètres actifs illisibles");
    await waitFor(() => expect(t.calls.some((c) => c.method === "report_page")).toBe(true));
    // Que des messages sur des paramètres, et celui de l'image 3 est d'une autre séquence.
    const asked = t.calls.find((c) => c.method === "report_page")?.request as { filter: { ids: string[] } };
    expect(asked.filter.ids).toContain("vid-order-param-unavailable");
    expect(asked.filter.ids.some((id) => id.startsWith("vid-level"))).toBe(false);
    expect(screen.queryByTestId("sheet-empty-cause")).toBeNull();
    expect(screen.getByRole("button", { name: "Relancer le contrôle" })).toBeEnabled();
    view.unmount();
    rows.push(message(9, 31));
    renderWithApp(bare, { transport: t, state: state({ current: { video: SHEET_VIDEO, presIdx: 30 } }) });
    expect(await screen.findByTestId("sheet-empty-cause")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Relancer le contrôle" })).toBeEnabled();
  });

  test.each([
    [{ type: "cancelled", percent: 0 }, "pas encore contrôlé"],
    [{ type: "failed", percent: 0 }, "pas encore contrôlé"],
    [{ type: "running", percent: 0 }, "pas encore contrôlé"],
    [{ type: "running", percent: 3 }, "aucun défaut jusqu'ici"],
    [{ type: "cancelled", percent: 60 }, "aucun défaut jusqu'ici"],
  ] as const)("no count of zero before the end (%o)", async (pass, text) => {
    await show(engine(() => ({ ...sheetOnDemand(), wait: null, pass })));
    expect(summary()).toContain(text);
    expect(summary()).not.toContain("0erreur");
  });

  test.each([
    ["none", 0, 0, "le rapport n'a pas de message sur ces paramètres"],
    ["muted", 0, 3, "en sourdine"],
    ["beyond the first ones", 900, 0, "pas été trouvée parmi les 200 premiers messages"],
  ] as const)("no cause found: what was searched is said (%s)", async (_name, total, muted, text) => {
    const t = engine(() => ({ ...sheetHdr10(), facts: "unread", rows: [] }))
      .on("report_page", (r) => ({ type: "ready", session: r.session, value: { total, first_row: 0, rows: [], runs: [] } }))
      .on("report_counts", (r) => ({ type: "ready", session: r.session, value: { errors: total, warnings: 0, infos: 0, muted, runs: [] } }));
    renderWithApp(bare, { transport: t, state: state() });
    const empty = await screen.findByTestId("sheet-empty");
    await waitFor(() => expect(plain(empty.textContent)).toContain(text));
    const asked = t.calls.find((c) => c.method === "report_page")?.request as { filter: { ids: string[] } };
    expect(asked.filter.ids).toEqual(expect.arrayContaining(["syn-hevc-max-sub-layers", "syn-hevc-st-rps"]));
  });

  test("a finished check that judged nothing here is not a clean video", async () => {
    await show(engine(() => {
      const s = sheetHdr10();
      return { ...s, rows: s.rows.map((r): SheetRow => (r.verdict === "ok" ? { ...r, verdict: "not_applicable", unjudged: [{ rule: "vid-level-size", why: "encrypted", partial: false }] } : r)) };
    }));
    expect(summary()).toContain("séquence non jugée");
    expect(summary()).not.toContain("0erreur");
  });

  test("a theme with rows left unjudged is not marked compliant", async () => {
    covers("UI.SHEET.04");
    await show(engine(sheetLostPackets));
    const coding = screen.getAllByTestId("sheet-theme").find((b) => b.textContent?.includes("Codage")) as HTMLElement;
    expect(within(coding).queryByRole("img", { name: "conforme" })).toBeNull();
    expect(within(coding).getByRole("img", { name: "sans objet" })).toBeInTheDocument();
    expect(plain(coding.textContent)).toContain("5 non jugées");
  });

  test("a faulty row is never said to be without fault", async () => {
    await show(engine(() => {
      const s = sheetLostPackets();
      return { ...s, errors: 1, rows: s.rows.map((r): SheetRow => (r.fact === "profile" ? { ...r, verdict: "error", messages: 1, first_message: 3 } : r)) };
    }));
    fireEvent.mouseEnter(row("profile"));
    const tip = plain(screen.getByRole("tooltip").textContent);
    expect(tip).toContain("les images touchées ne sont pas jugées");
    expect(tip).not.toContain("sans rien trouver");
  });

  test("no measurement is promised when no check will come", async () => {
    await show(engine(() => ({ ...sheetOnDemand(), wait: "no_rule" })), { state: { settings: syntheticSettingsFor("no_rule") } });
    expect(cell("bitrate", "value")).not.toContain("en attente");
    expect(cell("rap_interval", "value")).toBe("pas mesuré");
  });

  test("end of the indexing: nothing is concluded from the list read before it", async () => {
    let finish: () => void = () => undefined;
    let ended = false;
    const t = engine(sheetHdr10).on("video_sequences", (r) => {
      const empty = { type: "ready" as const, session: r.session, value: { ...ONE, sequences: [] } };
      return ended ? new Promise((done) => (finish = () => done({ type: "ready", session: r.session, value: ONE }))) : empty;
    });
    const { store } = renderWithApp(bare, { transport: t, state: state({ index: { bytes_done: 1, bytes_total: 10, complete: false, cancelled: false } }) });
    await screen.findByText(/n'a pas encore trouvé/);
    ended = true;
    act(() => store.setState({ index: { bytes_done: 10, bytes_total: 10, complete: true, cancelled: false } }));
    expect(screen.queryByText("Paramètres actifs illisibles")).toBeNull();
    await act(async () => {
      finish();
      await Promise.resolve();
    });
    expect(await screen.findByTestId("sheet-body")).toBeInTheDocument();
  });

  test("beyond the listed sequences: the sheet says it is the one of another sequence", async () => {
    await show(engine(sheetHdr10, { ...ONE, truncated: true }), { state: { current: { video: SHEET_VIDEO, presIdx: 80 } } });
    expect(plain(screen.getByTestId("sheet-note-beyond").textContent)).toContain("dernière séquence listée");
  });

  test("a running check does not reread the sheet at every step", async () => {
    const t = engine(() => ({ ...sheetOnDemand(), wait: null, pass: { type: "running", percent: 42 } }));
    await show(t, { state: { jobs: { 7: syntaxJob() } } });
    const reads = (): number => t.calls.filter((c) => c.method === "video_sheet").length;
    const before = reads();
    for (let i = 0; i < 10; i++) {
      await act(async () => {
        t.emit({ type: "job", job: syntaxJob({ progress: 0.4 + i / 100 }) });
        await Promise.resolve();
      });
    }
    expect(reads() - before).toBeLessThanOrEqual(1);
  });

  test("launching keeps the keyboard focus on the state of the check", async () => {
    const t = engine(sheetOnDemand).on("start_analysis", (r) => ({ session: r.session, value: { jobs: [7] } }));
    await show(t);
    const button = screen.getByRole("button", { name: "Lancer le contrôle" });
    act(() => button.focus());
    fireEvent.click(button);
    expect(screen.getByTestId("sheet-banner")).toHaveFocus();
    expect(within(screen.getByTestId("sheet-banner")).getByRole("status")).toBeInTheDocument();
    await waitFor(() => expect(t.calls.some((c) => c.method === "start_analysis")).toBe(true));
  });
});

describe("answers of another content", () => {
  test("the sheet of the previous video is never shown for the next one", async () => {
    const other = 0x0200;
    let answer: () => void = () => undefined;
    const t = engine(sheetHdr10)
      .on("video_sequences", (r) => ({ type: "ready", session: r.session, value: { ...ONE, video: r.video } }))
      .on("video_sheet", (r) => {
        const ready = { type: "ready" as const, session: r.session, value: { ...sheetHdr10(), video: r.video } };
        return r.video === other ? new Promise((done) => (answer = () => done(ready))) : ready;
      });
    const { store } = await show(t);
    act(() => store.setState({ current: { video: other, presIdx: 0 }, selection: { video: other, pid: other } }));
    await waitFor(() => expect(t.calls.some((c) => c.method === "video_sheet" && (c.request as { video: number }).video === other)).toBe(true));
    expect(screen.queryByTestId("sheet-body")).toBeNull();
    await act(async () => {
      answer();
      await Promise.resolve();
    });
    expect(await screen.findByTestId("sheet-body")).toBeInTheDocument();
  });
});

describe("final review of the milestone", () => {
  const summary = (): string => plain(screen.getByTestId("sheet-summary").textContent);
  const frameData = (t: FakeTransport): FakeTransport =>
    t.on("frame_data", (r) => ({ type: "ready", session: r.session, value: { video: r.video, entry: { pres_idx: r.decode_idx, decode_idx: r.decode_idx } } }) as never);

  test("rules left unjudged are counted with their reason", async () => {
    covers("SHEET.VERDICT.01");
    await show(engine(() => ({ ...sheetLostPackets(), errors: 0, warnings: 0 })));
    expect(summary()).toContain("10 règles non jugées (perte dans le flux)");
  });

  test("the picture cut by the start of the capture is said, and is not a missed check; a lost start is one", async () => {
    covers("LOST.ANA.01");
    const of = (why: UnjudgedReason) => (): Sheet => ({ ...sheetHdr10(), errors: 0, warnings: 0, unjudged: [{ rule: null, why, partial: false }] });
    const view = await show(engine(of("capture_start")));
    expect(summary()).toContain("1 image non jugée, sans effet sur le verdict : première image, coupée par le début de la capture");
    expect(summary()).not.toContain("en entier");
    view.unmount();
    for (const [why, said] of [
      ["near_pmt", "1 image non jugée, sans effet sur le verdict : première image, commencée juste avant la table (PMT)"],
      ["before_access", "Images non jugées, sans effet sur le verdict : avant le premier point d'accès"],
    ] as const) {
      const edge = await show(engine(of(why)));
      expect(summary()).toContain(said);
      expect(summary()).not.toContain("en entier");
      edge.unmount();
    }
    const lost = await show(engine(of("start_lost")));
    expect(summary()).toContain("vidéo non jugée en entier (début d'image perdu)");
    lost.unmount();
    // Pas lu : jamais dit perdu, ni reçu.
    await show(engine(of("before_pmt")));
    expect(summary()).toContain("vidéo non jugée en entier (début de la vidéo avant la PMT)");
    expect(summary()).not.toContain("perdu");
  });

  test("rules turned off by the user are not a missed check", async () => {
    covers("SHEET.VERDICT.01");
    await show(engine(() => {
      const s = sheetHdr10();
      return { ...s, rows: s.rows.map((r): SheetRow => (r.fact === "level" ? { ...r, verdict: "not_applicable", unjudged: [{ rule: "vid-level-size", why: "disabled", partial: false }] } : r)) };
    }));
    expect(summary()).not.toContain("non jugée");
    expect(cell("level", "verdict")).toContain("coupées");
  });

  test("the next sequence keeps the focus and the folded themes, and never shows the values of the previous one", async () => {
    covers("UI.SHEET.01");
    let answer: () => void = () => undefined;
    const t = frameData(engine(sheetHdr10, THREE)).on("video_sheet", (r) => {
      const ready = { type: "ready" as const, session: r.session, value: { ...sheetHdr10(), sequence: r.sequence } };
      return r.sequence === 0 ? ready : new Promise((done) => (answer = () => done(ready)));
    });
    await show(t);
    const first = screen.getAllByTestId("sheet-theme")[0] as HTMLElement;
    fireEvent.click(first);
    const next = screen.getByRole("button", { name: "Séquence suivante" });
    act(() => next.focus());
    fireEvent.click(next);
    await waitFor(() => expect(t.calls.filter((c) => c.method === "video_sheet").at(-1)?.request).toMatchObject({ sequence: 1 }));
    expect(screen.queryByTestId("sheet-body")).toBeNull();
    expect(plain(document.querySelector(".vsh-about")?.textContent)).not.toContain("1280");
    expect(screen.getByRole("button", { name: "Séquence suivante" })).toHaveFocus();
    await act(async () => {
      answer();
      await Promise.resolve();
    });
    expect(await screen.findByTestId("sheet-body")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Séquence suivante" })).toHaveFocus();
    expect(screen.getAllByTestId("sheet-theme")[0]).toHaveAttribute("aria-expanded", "false");
  });

  test("a picture before the first parameters: the sheet is the one of the sequence that follows, and says so", async () => {
    covers("UI.SHEET.01");
    const later = (from: number, n: number): VideoSequences => ({
      video: SHEET_VIDEO,
      sequences: Array.from({ length: n }, (_, i) => ({ index: i, first: from + i * 20, last: from + i * 20 + 19 })),
      truncated: false,
    });
    for (const n of [1, 2]) {
      const view = await show(engine(sheetHdr10, later(5, n)));
      await waitFor(() => expect(screen.getByTestId("sheet-note-before")).toBeInTheDocument());
      expect(plain(screen.getByTestId("sheet-note-before").textContent)).toContain("Image reçue avant les premiers paramètres : fiche de la séquence qui suit.");
      expect(plain(screen.getByTestId("sheet-sequence").textContent)).toContain(`Séquence 1 / ${n}`);
      act(() => view.store.getState().setCurrent(7));
      await waitFor(() => expect(screen.queryByTestId("sheet-note-before")).toBeNull());
      view.unmount();
    }
  });

  test("a value declared by the container is not said to come from the stream", async () => {
    covers("UI.SHEET.03");
    await show(engine(() => {
      const s = sheetHdr10();
      return { ...s, rows: s.rows.map((r) => (r.fact === "mastering" ? { ...r, raw: [], container: true } : r)) };
    }));
    expect(cell("mastering", "raw")).toBe("déclaré par le conteneur");
  });

  test("a file written again: the failure is said even though the sheet cannot be read, with the way out", async () => {
    covers("VCONF.RUN.01", "UI.SHEET.01");
    let gone = false;
    const t = engine(sheetHdr10).on("video_sheet", (r) => (gone ? { type: "io", kind: "modified" } : { type: "ready", session: r.session, value: sheetHdr10() }));
    const { store } = await show(t);
    gone = true;
    const job = syntaxJob({ state: "failed", error: { type: "io", kind: "modified" } });
    act(() => store.setState({ jobs: { 7: job } }));
    act(() => t.emit({ type: "job", job }));
    await waitFor(() => expect(screen.getByTestId("sheet-banner")).toHaveAttribute("data-pass", "failed"));
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("Rouvrez-le pour l'analyser.");
    expect(screen.queryByRole("button", { name: "Relancer le contrôle" })).toBeNull();
    expect(summary()).not.toContain("0erreur");
  });

  test("rules changed while the check waits are said", async () => {
    const settings = { ...syntheticSettings(), conformance: { auto: true, order: true, profile: true, level: true, output: true, systems: true, dvb: true, hdr: true } };
    await show(engine(() => ({ ...sheetHdr10(), pass: { type: "waiting" }, unjudged: null })), { state: { settings } });
    expect(plain(screen.getByTestId("sheet-banner").textContent)).toContain("règles DVB, activées depuis");
  });

  test("a row asked while there is no parameter to show is not kept for the next video", async () => {
    covers("UI.SHEET.02");
    const t = engine(sheetHdr10, { ...ONE, sequences: [] });
    const { store } = renderWithApp(<VideoSheet onField={() => undefined} onMessage={() => undefined} />, { transport: t, state: state() });
    await screen.findByTestId("sheet-empty");
    act(() => store.getState().openSheet("profile"));
    expect(store.getState().sheetTarget).toBeNull();
  });
});
