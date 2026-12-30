import type { Analyses, AnalysisKind, AnalysisStatus, AnalysisWait, ApiError, RunState, Session, Settings, StartAnalysisRequest } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticSettings, syntheticSettingsFor } from "../../test/fixtures/syntheticEngine";
import { syntheticTrJob } from "../../test/fixtures/syntheticTransport";
import { renderWithApp } from "../../test/render";
import { AnalysisBanner } from "./AnalysisBanner";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** État des analyses : `started` déjà lancées. */
function analyses(started: AnalysisKind[]): Analyses {
  return {
    analyses: (["tr101290", "bitrate", "syntax"] as const).map((kind) => ({
      kind,
      available: true,
      current: started.includes(kind)
        ? { kind, run: 1, state: "running", bytes_done: 0, bytes_total: 100, job: 3 }
        : null,
      auto: false,
    })),
  };
}

function setup(started: AnalysisKind[] = [], decided = true) {
  const transport = new FakeTransport()
    .on("analyses", (r) => {
      const v = analyses(started);
      // Avant la décision du moteur, `auto` vaut `null` : rien à proposer.
      return { session: r.session, value: decided ? v : { analyses: v.analyses.map((a) => ({ ...a, auto: null })) } };
    })
    .on("start_analysis", (r) => ({ session: r.session, value: { jobs: [3, 4] } }))
    .on("session", () => syntheticReadySession(1));
  const settings = syntheticSettings();
  const r = renderWithApp(<AnalysisBanner />, {
    transport,
    state: { sessionId: 1, session: syntheticReadySession(1), settings },
  });
  return { ...r, transport };
}

const KINDS: AnalysisKind[] = ["tr101290", "bitrate", "syntax"];
const startCalls = (t: FakeTransport): StartAnalysisRequest[] =>
  t.calls.filter((c) => c.method === "start_analysis").map((c) => c.request as StartAnalysisRequest);

describe("analysis banner", () => {
  test("analysis banner proposes the received kinds and launches only on demand", async () => {
    const { transport } = setup([], false);
    await waitFor(() => expect(transport.calls.some((c) => c.method === "analyses")).toBe(true));
    expect(screen.queryByTestId("analysis-banner")).toBeNull();
    transport.on("analyses", (r) => ({ session: r.session, value: analyses([]) }));
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    const banner = await screen.findByTestId("analysis-banner");
    // Raison dite d'après les réglages (décodage matériel désactivé), jamais déduite.
    expect(plain(banner.textContent)).toContain("Décodage matériel désactivé");
    expect(plain(banner.textContent)).toContain("À lancer : TR 101 290, débits, syntaxe et conformité vidéo");
    // Jamais de lancement implicite.
    await waitFor(() => expect(transport.calls.some((c) => c.method === "analyses")).toBe(true));
    expect(startCalls(transport)).toEqual([]);
    fireEvent.click(screen.getByTestId("analysis-launch"));
    await waitFor(() => expect(startCalls(transport)).toEqual([{ session: 1, kinds: KINDS }]));
    await waitFor(() => expect(screen.queryByTestId("analysis-banner")).toBeNull());
  });

  test("later hides the proposal for the session without launching", async () => {
    const { transport } = setup();
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    fireEvent.click(await screen.findByTestId("analysis-later"));
    expect(screen.queryByTestId("analysis-banner")).toBeNull();
    expect(startCalls(transport)).toEqual([]);
    // Un événement d'une autre session est ignoré.
    act(() => transport.emit({ type: "analysis_available", session: 9, kinds: KINDS }));
    expect(screen.queryByTestId("analysis-banner")).toBeNull();
  });

  test("proposal leaves out the analyses already started", async () => {
    const { transport } = setup(["tr101290", "bitrate"]);
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    await waitFor(() => expect(plain(screen.getByTestId("analysis-banner").textContent)).toContain("À lancer : syntaxe"));
    fireEvent.click(screen.getByTestId("analysis-launch"));
    await waitFor(() => expect(startCalls(transport)).toEqual([{ session: 1, kinds: ["syntax"] }]));
  });

  test("proposal is rebuilt from the engine state without the event", async () => {
    // Page rechargée : l'événement est passé, `analyses` suffit à retrouver la proposition.
    setup(["tr101290"]);
    const banner = await screen.findByTestId("analysis-banner");
    expect(plain(banner.textContent)).toContain("À lancer : débits, syntaxe et conformité vidéo");
  });

  test("an unreadable analysis state proposes nothing and says so", async () => {
    const { transport } = setup();
    const io: ApiError = { type: "io", kind: "other" };
    transport.on("analyses", () => io);
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    expect(await screen.findByTestId("analysis-banner-failed")).toHaveTextContent(/n’a pas pu être lu/);
    expect(screen.queryByTestId("analysis-launch")).toBeNull();
    // « Réessayer » relit l'état ; lu, la proposition revient.
    transport.on("analyses", (r) => ({ session: r.session, value: analyses(["tr101290", "bitrate"]) }));
    fireEvent.click(screen.getByTestId("analysis-reread"));
    await waitFor(() => expect(plain(screen.getByTestId("analysis-banner").textContent)).toContain("À lancer : syntaxe"));
    expect(startCalls(transport)).toEqual([]);
  });

  test("a refused launch is said in the banner", async () => {
    const { transport } = setup();
    const refused: ApiError = { type: "not_ready", reason: "index_incomplete" };
    transport.on("start_analysis", () => refused);
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    fireEvent.click(await screen.findByTestId("analysis-launch"));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Indexation pas encore terminée/);
    expect(screen.getByTestId("analysis-launch")).toBeEnabled();
  });

  test("a pass just launched from a view disables launch until the analyses are read again", async () => {
    const { transport } = setup();
    const banner = await screen.findByTestId("analysis-banner");
    expect(plain(banner.textContent)).toContain("À lancer : TR 101 290, débits, syntaxe et conformité vidéo");
    expect(screen.getByTestId("analysis-launch")).toBeEnabled();
    // Passe transport lancée depuis la vue : relecture en attente, « Lancer » inactif.
    let answer: (() => void) | null = null;
    transport.on(
      "analyses",
      (r) =>
        new Promise((resolve) => {
          answer = () => resolve({ session: r.session, value: analyses(["tr101290", "bitrate"]) });
        }),
    );
    act(() => transport.emit({ type: "job", job: syntheticTrJob("running", 0) }));
    await waitFor(() => expect(answer).not.toBeNull());
    expect(screen.getByTestId("analysis-launch")).toBeDisabled();
    // Relue : seule la syntaxe reste proposée, « Lancer » de nouveau actif.
    act(() => answer?.());
    await waitFor(() => expect(plain(screen.getByTestId("analysis-banner").textContent)).toContain("À lancer : syntaxe"));
    expect(screen.getByTestId("analysis-launch")).toBeEnabled();
    expect(startCalls(transport)).toEqual([]);
  });

  test("a lifecycle step of the session reads the analyses again", async () => {
    const { transport } = setup();
    await screen.findByTestId("analysis-banner");
    const reads = transport.calls.filter((c) => c.method === "analyses").length;
    transport.on("analyses", (r) => ({ session: r.session, value: analyses(["tr101290", "bitrate", "syntax"]) }));
    act(() =>
      transport.emit({ type: "lifecycle", message: { seq: 7, severity: "info", message: { id: "lifecycle-x", params: [] } } }),
    );
    await waitFor(() => expect(transport.calls.filter((c) => c.method === "analyses").length).toBeGreaterThan(reads));
    await waitFor(() => expect(screen.queryByTestId("analysis-banner")).toBeNull());
  });
});

/** État d'une analyse : `state` de sa dernière passe (`null` : jamais lancée). */
function status(kind: AnalysisKind, state: RunState | null, auto: boolean | null, available = true): AnalysisStatus {
  return {
    kind,
    available,
    current: state === null ? null : { kind, run: 1, state, bytes_done: 0, bytes_total: 100, job: 3 },
    auto,
  };
}

/** Bandeau seul, `analyses` rendu tel quel ; session `session` (TS par défaut), décodage `decode`. */
function setupWith(value: AnalysisStatus[] | (() => Promise<never>), o: { session?: Session; decode?: "hardware" | "software"; launch?: "auto" | "always" } = {}) {
  const transport = new FakeTransport().on("analyses", (r) =>
    typeof value === "function" ? value() : { session: r.session, value: { analyses: value } },
  );
  const settings = syntheticSettings();
  const r = renderWithApp(<AnalysisBanner />, {
    transport,
    state: {
      sessionId: 1,
      session: o.session ?? syntheticReadySession(1),
      settings: { ...settings, analysis: { ...settings.analysis, launch: o.launch ?? "auto" }, video: { ...settings.video, hw_decode: "auto" } },
      decodeMode: { [SYNTHETIC_VIDEO]: o.decode ?? "hardware" },
    },
  });
  return { ...r, transport };
}

/** Session d'un MP4 : racine `bmff`. */
function mp4Session(): Session {
  const base = syntheticReadySession(1);
  return { ...base, file: base.file === null ? null : { ...base.file, root: { type: "bmff", kind: "mp4" } } };
}

describe("analysis status line (Ruling 41)", () => {
  test("analyses launched automatically and running are said on one discreet line", async () => {
    setupWith([status("tr101290", "running", true), status("bitrate", "running", true), status("syntax", "complete", true)]);
    const line = await screen.findByTestId("analysis-status");
    expect(plain(line.textContent)).toBe("Analyses en cours : TR 101 290, débits · lancées automatiquement (décodage matériel VA-API)");
    expect(screen.queryByTestId("analysis-banner")).toBeNull();
    expect(screen.getByTestId("analysis-slot")).toContainElement(line);
  });

  test("the line follows the end and the interruption of the analyses (job events)", async () => {
    for (const [end, text] of [
      ["done", "Analyses terminées : TR 101 290, débits"],
      ["cancelled", "Analyses interrompues : TR 101 290, débits"],
    ] as const) {
      const states: { tr: RunState } = { tr: "running" };
      const r = setupWith([]);
      r.transport.on("analyses", (q) => ({
        session: q.session,
        value: { analyses: [status("tr101290", states.tr, true), status("bitrate", states.tr, true), status("syntax", null, true, false)] },
      }));
      act(() => r.transport.emit({ type: "job", job: syntheticTrJob("running", 0.5) }));
      await waitFor(() => expect(plain(screen.getByTestId("analysis-status").textContent)).toContain("Analyses en cours : TR 101 290, débits"));
      // Fin de la tâche (le nombre de tâches ne change pas) : l'état est relu.
      states.tr = end === "done" ? "complete" : "cancelled";
      act(() => r.transport.emit({ type: "job", job: syntheticTrJob(end, 1) }));
      await waitFor(() => expect(plain(screen.getByTestId("analysis-status").textContent)).toContain(text));
      r.unmount();
    }
  });

  test("automatic launch decided, no job yet: said as being started, not as waiting", async () => {
    setupWith([status("tr101290", null, true), status("bitrate", null, true), status("syntax", null, true)]);
    const line = await screen.findByTestId("analysis-status");
    expect(plain(line.textContent)).toBe("Analyses en cours de lancement · lancées automatiquement (décodage matériel VA-API)");
  });

  test("finished analyses, and analyses always launched by the settings", async () => {
    setupWith([status("tr101290", "complete", true), status("bitrate", "complete", true), status("syntax", "complete", true)], {
      launch: "always",
      decode: "software",
    });
    const line = await screen.findByTestId("analysis-status");
    expect(plain(line.textContent)).toBe("Analyses terminées : TR 101 290, débits, syntaxe et conformité vidéo · lancées d’office (réglages)");
  });

  test("interrupted analyses are said as such", async () => {
    setupWith([status("tr101290", "cancelled", false), status("bitrate", "cancelled", false), status("syntax", null, false)]);
    // Syntaxe jamais lancée : proposée ; « Plus tard » laisse la ligne d'état.
    fireEvent.click(await screen.findByTestId("analysis-later"));
    expect(plain(screen.getByTestId("analysis-status").textContent)).toBe("Analyses interrompues : TR 101 290, débits");
  });

  test("later, with nothing launched, says how to launch them", async () => {
    setupWith([status("tr101290", null, false), status("bitrate", null, false), status("syntax", null, false)], { decode: "software" });
    fireEvent.click(await screen.findByTestId("analysis-later"));
    expect(plain(screen.getByTestId("analysis-status").textContent)).toBe(
      "Analyses non lancées : menu Analyse, ou vues Transport et Syntaxe",
    );
  });

  test("before the engine decides, the line says the analyses come at the end of indexing", async () => {
    setupWith([status("tr101290", null, null), status("bitrate", null, null), status("syntax", null, null)]);
    const line = await screen.findByTestId("analysis-status");
    expect(plain(line.textContent)).toBe("Analyses : proposées ou lancées à la fin de l’indexation");
  });

  test("a source without analyses reserves no slot; a TS keeps its slot while the state is read", async () => {
    // MP4 : aucune place, ni avant la réponse ni après (rien de disponible).
    const none = [status("tr101290", null, false, false), status("bitrate", null, false, false), status("syntax", null, false, false)];
    const mp4 = setupWith(none, { session: mp4Session() });
    await waitFor(() => expect(mp4.transport.calls.some((c) => c.method === "analyses")).toBe(true));
    expect(screen.queryByTestId("analysis-slot")).toBeNull();
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.queryByTestId("analysis-slot")).toBeNull();
    mp4.unmount();
    // TS : place réservée dès l'ouverture, réponse encore attendue (la vue ne saute pas).
    setupWith(() => new Promise<never>(() => undefined));
    expect(screen.getByTestId("analysis-slot")).toBeInTheDocument();
    expect(screen.queryByTestId("analysis-status")).toBeNull();
  });
});

describe("reason given by the engine", () => {
  test("each reason of the engine is said once and remote content is never blamed on the settings", async () => {
    covers("UI.SHEET.01");
    const waiting = (kind: AnalysisKind, wait: AnalysisWait): AnalysisStatus => ({ ...status(kind, null, false), wait });
    const r = setupWith([waiting("tr101290", "software_decoding"), waiting("bitrate", "software_decoding"), waiting("syntax", "conformance_off")], { decode: "software" });
    act(() => r.store.setState({ settings: syntheticSettingsFor("conformance_off") }));
    const text = plain((await screen.findByTestId("analysis-banner")).textContent);
    expect(text.match(/Décodage logiciel/g)).toHaveLength(1);
    expect(text).toContain("Contrôle de la vidéo : son lancement automatique est coupé (réglages).");
    // Le lancement automatique remis depuis : la raison d'alors n'est plus vraie.
    act(() => r.store.setState({ settings: syntheticSettingsFor("software_decoding") }));
    expect(plain(screen.getByTestId("analysis-banner").textContent)).toContain("les réglages ont changé depuis l'ouverture");
    r.unmount();
    setupWith([waiting("syntax", "remote_media")]);
    expect(plain((await screen.findByTestId("analysis-banner")).textContent)).toContain("Contenu distant");
  });

  test("a TS read over HTTP: no analysis starts alone, the cause is said once and one button launches them all", async () => {
    covers("VCONF.RUN.01", "BUF.PASS.01");
    const kinds = ["tr101290", "bitrate", "syntax", "buffers"] as const;
    const r = setupWith(kinds.map((k) => ({ ...status(k, null, false), wait: "remote_media" as const })));
    // `syntheticSettings` : analyses toujours lancées.
    act(() => r.store.setState({ settings: syntheticSettings() }));
    r.transport.on("start_analysis", (q) => ({ session: q.session, value: { jobs: [3] } }));
    const text = plain((await screen.findByTestId("analysis-banner")).textContent);
    expect(text.match(/Contenu distant : ces analyses doivent relire tout le média/g)).toHaveLength(1);
    expect(text).not.toContain("réglages");
    fireEvent.click(screen.getByTestId("analysis-launch"));
    await waitFor(() => expect(startCalls(r.transport)).toEqual([{ session: 1, kinds: [...kinds] }]));
  });

  describe("buffers, checked when the Timing tab is opened", () => {
    const waiting = (kind: AnalysisKind, wait: AnalysisWait): AnalysisStatus => ({ ...status(kind, null, false), wait });
    const done = (["tr101290", "bitrate", "syntax", "timing"] as const).map((k) => status(k, "complete", true));
    const TAB = "buffers : contrôlés à l'ouverture de l'onglet Timing";
    const settingsOf = (launch: "auto" | "always" | "on_demand", buffers: "on_open" | "after_index"): Settings => {
      const s = syntheticSettings();
      return { ...s, analysis: { ...s.analysis, launch }, timing: { drift_threshold_ms: 40, timing: true, buffer: true, buffers } };
    };

    test("waiting for the tab is no proposal and no change of settings", async () => {
      covers("BUF.PASS.01");
      for (const launch of ["always", "auto"] as const) {
        const r = setupWith([...done, waiting("buffers", "on_demand")]);
        act(() => r.store.setState({ settings: settingsOf(launch, "on_open") }));
        const line = plain((await screen.findByTestId("analysis-status")).textContent);
        expect(line).toMatch(/^Analyses terminées : /);
        expect(line.endsWith(` · ${TAB}`), line).toBe(true);
        expect(screen.queryByTestId("analysis-banner")).toBeNull();
        expect(line).not.toContain("réglages ont changé");
        r.unmount();
      }
    });

    test("alone, they are said alone, never as awaiting the end of the indexing", async () => {
      const r = setupWith([status("tr101290", null, false, false), waiting("buffers", "on_demand")]);
      act(() => r.store.setState({ settings: settingsOf("auto", "on_open") }));
      expect(plain((await screen.findByTestId("analysis-status")).textContent)).toBe(TAB);
    });

    test("analyses run on demand: the others are proposed without them", async () => {
      covers("BUF.PASS.01");
      const r = setupWith([waiting("tr101290", "on_demand"), waiting("timing", "on_demand"), waiting("buffers", "on_demand")]);
      act(() => r.store.setState({ settings: settingsOf("on_demand", "on_open") }));
      r.transport.on("start_analysis", (q) => ({ session: q.session, value: { jobs: [3] } }));
      const text = plain((await screen.findByTestId("analysis-banner")).textContent);
      expect(text).toContain("Analyses lancées à la demande (réglages).");
      expect(text).not.toContain("buffers");
      fireEvent.click(screen.getByTestId("analysis-launch"));
      await waitFor(() => expect(startCalls(r.transport)).toEqual([{ session: 1, kinds: ["tr101290", "timing"] }]));
    });

    test("asked for after the indexing, or on remote content, they stay proposed with their own reason", async () => {
      covers("BUF.PASS.01");
      const demand = setupWith([...done, waiting("buffers", "on_demand")]);
      act(() => demand.store.setState({ settings: settingsOf("on_demand", "after_index") }));
      const text = plain((await screen.findByTestId("analysis-banner")).textContent);
      expect(text).toContain("Analyses lancées à la demande (réglages). À lancer : buffers");
      demand.unmount();
      const remote = setupWith([...done, waiting("buffers", "remote_media")]);
      act(() => remote.store.setState({ settings: settingsOf("auto", "on_open") }));
      const far = plain((await screen.findByTestId("analysis-banner")).textContent);
      expect(far).toContain("À lancer : buffers");
      // Le sujet est ce qui est proposé, pas le contrôle de la vidéo.
      expect(far).toContain("Contenu distant : ces analyses doivent relire tout le média");
      expect(far).not.toContain("contrôle de la vidéo");
    });
  });

  test("a reason the settings no longer give: the video check is named only when it alone is concerned", async () => {
    const waiting = (kind: AnalysisKind, wait: AnalysisWait): AnalysisStatus => ({ ...status(kind, null, false), wait });
    for (const [kinds, wait, named] of [
      [["tr101290", "bitrate", "syntax"], "on_demand", false],
      [["tr101290", "bitrate"], "software_decoding", false],
      [["syntax"], "on_demand", true],
    ] as const) {
      const r = setupWith(kinds.map((k) => waiting(k, wait)));
      // `syntheticSettings` : analyses toujours lancées.
      act(() => r.store.setState({ settings: syntheticSettings() }));
      const text = plain((await screen.findByTestId("analysis-banner")).textContent);
      expect(text.match(/réglages ont changé/gi), wait).toHaveLength(1);
      expect(text.includes("Contrôle de la vidéo :")).toBe(named);
      r.unmount();
    }
  });

  test("an indexing that stopped is said instead of analyses still to come", async () => {
    covers("UI.SHEET.01");
    const r = setupWith([status("syntax", null, null)]);
    await screen.findByTestId("analysis-status");
    act(() => r.store.setState({ index: { bytes_done: 1, bytes_total: 10, complete: false, cancelled: true } }));
    expect(plain(screen.getByTestId("analysis-status").textContent)).toContain("l'indexation s'est arrêtée avant la fin");
  });

  test("software decoding is blamed only when there is a video decoded in software", async () => {
    covers("VCONF.RUN.01");
    const auto = { ...syntheticSettings(), analysis: { launch: "auto" as const } };
    const on = { ...auto, video: { ...auto.video, hw_decode: "auto" as const } };
    const ready = syntheticReadySession(1);
    const noVideo: Session = { ...ready, file: ready.file === null ? null : { ...ready.file, videos: [], video: null } };
    for (const [session, settings, mode, blamed] of [
      [noVideo, on, undefined, "générique"],
      [noVideo, auto, undefined, "générique"],
      [ready, on, "unavailable", "générique"],
      [ready, on, "software", "Décodage logiciel"],
      [ready, auto, "software", "Décodage matériel désactivé"],
    ] as const) {
      const transport = new FakeTransport().on("analyses", (r) => ({
        session: r.session,
        value: { analyses: analyses([]).analyses.map((a) => ({ ...a, wait: "software_decoding" as const })) },
      }));
      const view = renderWithApp(<AnalysisBanner />, {
        transport,
        state: { sessionId: 1, session, settings, decodeMode: mode === undefined ? {} : { [SYNTHETIC_VIDEO]: mode } },
      });
      const text = plain((await screen.findByTestId("analysis-banner")).textContent);
      if (blamed === "générique") expect(text).toMatch(/^Les analyses de ce fichier/);
      else expect(text).toContain(blamed);
      view.unmount();
    }
  });
});
