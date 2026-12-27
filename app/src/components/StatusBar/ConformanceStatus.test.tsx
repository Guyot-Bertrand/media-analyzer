// Résumé de conformité de la barre d'état (UI.CONF.STATUS.01).
import type { AnalysisWait, FramesWindow, JobInfo, ReportCounts, UnjudgedReason, VideoCheck, VideoSheet as Sheet } from "@contract";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { SHEET_VIDEO, sheetHdr10, sheetLevelRate, sheetLostPackets, sheetOnDemand } from "../../test/fixtures/engineSheets";
import { syntheticJob, syntheticReadySession, syntheticSettings, syntheticSettingsFor } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { SheetProvider } from "../VideoSheet/SheetProvider";
import { CONFORMANCE_DEFAULTS, WAIT_TEXTS } from "../VideoSheet/check";
import { StatusBar } from "./StatusBar";

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** Comptes du rapport filtré sur les règles vidéo de cette vidéo. */
const REPORT: ReportCounts = { errors: 2, warnings: 1, infos: 0, muted: 0, runs: [0, 1] };

/** `checks` : contrôle de chaque vidéo du fichier, qui en a alors plusieurs. */
function show(sheet: () => Sheet, empty = false, settings = syntheticSettings(), jobs: JobInfo[] = [], checks: VideoCheck[] = []) {
  const transport = new FakeTransport()
    .on("video_sequences", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: SHEET_VIDEO, sequences: empty ? [] : [{ index: 0, first: 0, last: 49 }], truncated: false },
    }))
    .on("video_sheet", (r) => ({ type: "ready", session: r.session, value: sheet() }))
    .on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, published: 100, items: [{ pres_idx: r.pres_idx, decode_idx: r.pres_idx }] } as unknown as FramesWindow,
    }))
    .on("analyses", (r) => ({ session: r.session, value: { analyses: [], videos: checks } }));
  const session = syntheticReadySession();
  const first = session.file?.videos[0];
  if (session.file != null && first !== undefined && checks.length > 0) session.file.videos = checks.map((c) => ({ ...first, video: c.video }));
  return renderWithApp(
    <SheetProvider>
      <StatusBar />
    </SheetProvider>,
    {
      transport,
      state: {
        connection: "up",
        session,
        sessionId: 1,
        index: { bytes_done: 10, bytes_total: 10, complete: true, cancelled: false },
        published: [{ video: SHEET_VIDEO, published: 100 }],
        current: { video: SHEET_VIDEO, presIdx: 0 },
        selection: { video: SHEET_VIDEO, pid: SHEET_VIDEO },
        settings,
        jobs: Object.fromEntries(jobs.map((j) => [j.job, j])),
      },
    },
  );
}

const item = (): Promise<HTMLElement> => screen.findByTestId("status-conformance");

describe("conformance summary of the status bar", () => {
  test("status_counts_equal_report", async () => {
    covers("UI.CONF.STATUS.01");
    const { store } = show(() => ({ ...sheetLevelRate(), errors: REPORT.errors, warnings: REPORT.warnings }));
    const b = await item();
    expect(plain(b.textContent)).toBe("Conformité vidéo : 2 erreurs · 1 avertissement");
    expect(b.querySelector(".led")).toHaveAttribute("data-state", "err");
    // Clic : la fiche, dans l'onglet Syntaxe.
    fireEvent.click(b);
    expect(store.getState().viewRequest?.tab).toBe("syntax");
    expect(store.getState().sheetTarget).not.toBeNull();
  });

  test("status_says_running", async () => {
    covers("UI.CONF.STATUS.01");
    let sheet: Sheet = { ...sheetHdr10(), pass: { type: "running", percent: 42 }, errors: 0, warnings: 0 };
    const { transport } = show(() => sheet);
    const b = await item();
    expect(plain(b.textContent)).toBe("Conformité vidéo : contrôle en cours");
    expect(b.querySelector(".led")).toHaveAttribute("data-state", "run");
    sheet = { ...sheet, pass: { type: "done" } };
    transport.emit({ type: "resync" });
    await waitFor(async () => expect(plain((await item()).textContent)).toBe("Conformité vidéo : 0 erreur · 0 avertissement"));
  });

  test("rules changed while the check runs are said", async () => {
    const settings = { ...syntheticSettings(), conformance: { ...CONFORMANCE_DEFAULTS, dvb: true } };
    show(() => ({ ...sheetHdr10(), pass: { type: "running", percent: 42 } }), false, settings);
    expect(plain((await item()).getAttribute("data-tip"))).toContain("règles DVB, activées depuis");
  });

  test("a check that waits is never shown as clean and says why", async () => {
    covers("UI.CONF.STATUS.01");
    for (const wait of Object.keys(WAIT_TEXTS) as AnalysisWait[]) {
      const view = show(() => ({ ...sheetOnDemand(), wait }), false, syntheticSettingsFor(wait));
      const b = await item();
      expect(plain(b.textContent), wait).toBe("Conformité vidéo : pas contrôlée");
      const tip = plain(b.getAttribute("data-tip"));
      expect(tip, wait).toMatch(/^(Contrôle|Aucun contrôle)/);
      expect(tip.includes("« Lancer le contrôle »"), wait).toBe(WAIT_TEXTS[wait].launch);
      view.unmount();
    }
  });

  test("an interrupted check and unreadable parameters are said", async () => {
    covers("UI.CONF.STATUS.01");
    const view = show(() => ({ ...sheetLevelRate(), pass: { type: "cancelled", percent: 40 }, errors: 1, warnings: 0 }));
    expect(plain((await item()).textContent)).toBe("Conformité vidéo : contrôle interrompu · 1 erreur · 0 avertissement");
    view.unmount();
    // Rien de contrôlé, ou rien de jugé : jamais « 0 erreur ».
    for (const [sheet, text] of [
      [{ ...sheetHdr10(), errors: 0, warnings: 0, pass: { type: "cancelled", percent: 0 } }, "contrôle interrompu"],
      [{ ...sheetHdr10(), errors: 0, warnings: 0, pass: { type: "cancelled", percent: 40 } }, "contrôle interrompu · aucun défaut jusqu'ici"],
      [{ ...sheetLevelRate(), errors: 0, warnings: 0, facts: "unread", rows: [] }, "paramètres illisibles"],
    ] as [Sheet, string][]) {
      const one = show(() => sheet);
      expect(plain((await item()).textContent)).toBe(`Conformité vidéo : ${text}`);
      expect((await item()).querySelector(".led")).not.toHaveAttribute("data-state", "ok");
      one.unmount();
    }
    show(sheetLevelRate, true);
    expect(plain((await item()).textContent)).toBe("Conformité vidéo : paramètres illisibles");
  });

  test("a check is said once, with its live percentage and its cancel button", async () => {
    covers("UI.CONF.STATUS.01");
    const job = (state: JobInfo["state"], progress: number | null = null): JobInfo => ({ ...syntheticJob(7, state), session: 1, kind: "syntax_check", progress });
    // La fiche date du lancement : la tâche donne l'avancement.
    const running = show(() => ({ ...sheetHdr10(), pass: { type: "running", percent: 0 }, errors: 0, warnings: 0 }), false, syntheticSettings(), [job("running", 0.42)]);
    running.transport.on("cancel_job", () => null);
    const b = await item();
    expect(plain(b.textContent)).toBe("Conformité vidéo : contrôle en cours, 42 %");
    expect(plain(b.getAttribute("data-tip"))).not.toContain("0 %");
    expect(screen.queryByTestId("status-job-syntax_check")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Annuler" }));
    await waitFor(() => expect(running.transport.calls.filter((c) => c.method === "cancel_job").map((c) => c.request)).toEqual([{ session: 1, job: 7 }]));
    running.unmount();
    for (const type of ["cancelled", "failed"] as const) {
      const one = show(() => ({ ...sheetLevelRate(), pass: { type, percent: 40 }, errors: 1, warnings: 0 }), false, syntheticSettings(), [job(type)]);
      expect(plain((await item()).textContent)).toContain("· 1 erreur · 0 avertissement");
      expect(screen.queryByTestId("status-job-syntax_check")).toBeNull();
      one.unmount();
    }
    // Contrôle de la syntaxe seule (règles vidéo coupées) : le résumé n'en parle pas, sa tâche reste montrée.
    show(() => ({ ...sheetOnDemand(), wait: "no_rule" }), false, syntheticSettingsFor("no_rule"), [job("running", 0.1)]);
    await item();
    expect(screen.getByTestId("status-job-syntax_check")).toBeInTheDocument();
  });

  test("a row at fault by a syntax message is never shown as clean", async () => {
    covers("UI.CONF.STATUS.01");
    show(() => ({ ...sheetLevelRate(), errors: 0, warnings: 0 }));
    const b = await item();
    expect(b.querySelector(".led")).toHaveAttribute("data-state", "err");
    expect(plain(b.textContent)).toBe("Conformité vidéo : faute de syntaxe");
    expect(plain(b.getAttribute("data-tip"))).toContain("famille Syntaxe");
  });

  test("without any readable parameter the state of the check is still said", async () => {
    covers("UI.CONF.STATUS.01");
    show(sheetLevelRate, true, syntheticSettingsFor("on_demand"));
    const tip = plain((await item()).getAttribute("data-tip"));
    expect(tip).toContain("Contrôle pas lancé");
    expect(tip).toContain("« Lancer le contrôle »");
  });

  test("a click closes its own tooltip", async () => {
    covers("UI.CONF.STATUS.01");
    show(sheetLevelRate);
    const b = await item();
    fireEvent.mouseEnter(b);
    expect(screen.getByRole("tooltip")).toBeInTheDocument();
    fireEvent.click(b);
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  test("a syntax fault lights the led whatever the state of the check", async () => {
    covers("UI.CONF.STATUS.01");
    for (const pass of [{ type: "off" }, { type: "waiting" }, { type: "cancelled", percent: 40 }] as Sheet["pass"][]) {
      const one = show(() => ({ ...sheetLevelRate(), errors: 0, warnings: 0, pass }));
      expect((await item()).querySelector(".led"), pass.type).toHaveAttribute("data-state", "err");
      one.unmount();
    }
  });

  test("rules left unjudged are counted with their reason, never green", async () => {
    covers("UI.CONF.STATUS.01");
    show(() => ({ ...sheetLostPackets(), errors: 0, warnings: 0, rows: sheetHdr10().rows }));
    const b = await item();
    expect(b.querySelector(".led")).toHaveAttribute("data-state", "info");
    expect(plain(b.textContent)).toBe("Conformité vidéo : 0 erreur · 0 avertissement · 10 règles non jugées (perte dans le flux)");
  });

  test("a rule with nothing to compare is not a missed check, one that could not compare is", async () => {
    covers("UI.CONF.STATUS.01", "SHEET.VERDICT.01");
    // Flux tout IDR : la ligne de l'ordre de sortie le dit, la vidéo reste jugée.
    const of = (why: UnjudgedReason) => (): Sheet => {
      const s = sheetHdr10();
      const unjudged = [{ rule: "vid-output-pts-order", why, partial: false }];
      return { ...s, errors: 0, warnings: 0, unjudged: [], rows: s.rows.map((r) => (r.fact === "output_order" ? { ...r, verdict: "not_applicable" as const, unjudged } : r)) };
    };
    const green = show(of("not_compared"));
    const b = await item();
    expect(b.querySelector(".led")).toHaveAttribute("data-state", "ok");
    expect(plain(b.textContent)).toBe("Conformité vidéo : 0 erreur · 0 avertissement");
    green.unmount();
    show(of("uncomparable"));
    const c = await item();
    expect(c.querySelector(".led")).toHaveAttribute("data-state", "info");
    expect(plain(c.textContent)).toBe("Conformité vidéo : 0 erreur · 0 avertissement · 1 règle non jugée (images non comparables)");
  });

  describe("two videos", () => {
    const other = SHEET_VIDEO + 1;
    const done: VideoCheck = { video: SHEET_VIDEO, pass: { type: "done" }, unjudged: [] };
    const job = (state: JobInfo["state"], progress: number | null = null): JobInfo => ({ ...syntheticJob(7, state), session: 1, kind: "syntax_check", progress });

    test("the check of another video is still said, and can be cancelled", async () => {
      covers("UI.CONF.STATUS.01", "VCONF.RUN.01");
      const view = show(sheetHdr10, false, syntheticSettings(), [job("running", 0.6)], [done, { video: other, pass: { type: "running", percent: 20 } }]);
      view.transport.on("cancel_job", () => null);
      expect(plain((await item()).textContent)).toBe("Conformité vidéo : 0 erreur · 0 avertissement");
      expect(screen.getByTestId("status-job-syntax_check")).toHaveAttribute("data-state", "running");
      fireEvent.click(screen.getByRole("button", { name: "Annuler" }));
      await waitFor(() => expect(view.transport.calls.filter((c) => c.method === "cancel_job")).toHaveLength(1));
      view.unmount();
      for (const state of ["cancelled", "failed"] as const) {
        const one = show(sheetHdr10, false, syntheticSettings(), [job(state)], [done, { video: other, pass: { type: state, percent: 20 } }]);
        await item();
        expect(screen.getByTestId("status-job-syntax_check")).toHaveAttribute("data-state", state);
        one.unmount();
      }
    });

    test("the percentage is the one of the shown video", async () => {
      covers("UI.CONF.STATUS.01");
      const running: Sheet = { ...sheetHdr10(), pass: { type: "running", percent: 0 }, unjudged: null };
      show(() => running, false, syntheticSettings(), [job("running", 0.6)], [{ video: SHEET_VIDEO, pass: { type: "running", percent: 20 } }, { ...done, video: other }]);
      await waitFor(async () => expect(plain((await item()).textContent)).toBe("Conformité vidéo : contrôle en cours, 20 %"));
    });
  });
});
