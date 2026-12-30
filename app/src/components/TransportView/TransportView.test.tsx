import type {
  ApiError,
  Mp4Summary,
  StructureNode,
  RootInfo,
  Session,
  StartAnalysisRequest,
  TrDashboard,
  TrDashboardRequest,
  TrHistogramRequest,
} from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import type { RenderLocale } from "../../i18n/locale";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticSettings, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import {
  SYNTHETIC_TR_JOB,
  SYNTHETIC_TS_BYTES,
  syntheticDashboard,
  syntheticHistogram,
  syntheticNoDashboard,
  syntheticPcr,
  syntheticTrJob,
} from "../../test/fixtures/syntheticTransport";
import { syntheticCmafTree, syntheticMp4Tree } from "../../test/fixtures/syntheticTree";
import { renderWithApp } from "../../test/render";
import { TransportView } from "./TransportView";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** Moteur factice : tableau de bord rendu par `dash` (relu à chaque appel). */
function engine(dash: () => TrDashboard): FakeTransport {
  return new FakeTransport()
    .on("tr_dashboard", (r) => ({ type: "ready", session: r.session, value: dash() }))
    .on("tr_histogram", (r) => ({ type: "ready", session: r.session, value: syntheticHistogram(r.indicator, r.points) }))
    .on("pcr_info", (r) => ({ type: "ready", session: r.session, value: syntheticPcr(r.pid) }))
    .on("start_analysis", (r) => ({ session: r.session, value: { jobs: [SYNTHETIC_TR_JOB] } }))
    .on("cancel_job", () => null);
}

function renderView(transport: FakeTransport, locale: RenderLocale = "fr", session = syntheticReadySession(1)) {
  return renderWithApp(<TransportView root={syntheticStructure().root} />, {
    transport,
    locale,
    state: {
      sessionId: 1,
      session,
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
    },
  });
}

const row = (code: string): HTMLElement => {
  const r = screen.getAllByTestId("tr-row").find((x) => x.dataset["code"] === code);
  if (r === undefined) throw new Error(`ligne ${code} absente`);
  return r;
};
const histogramPids = (t: FakeTransport): (number[] | null | undefined)[] =>
  t.calls.filter((c) => c.method === "tr_histogram").map((c) => (c.request as TrHistogramRequest).pids);
const dashboardCalls = (t: FakeTransport): TrDashboardRequest[] =>
  t.calls.filter((c) => c.method === "tr_dashboard").map((c) => c.request as TrDashboardRequest);

describe("transport view", () => {
  test("occurrences are read again once the engine has taken another video", async () => {
    covers("RPT.VIDEO.01");
    const transport = engine(() => syntheticDashboard("complete", SYNTHETIC_TS_BYTES)).on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = renderView(transport);
    await waitFor(() => expect(dashboardCalls(transport)).toHaveLength(1));
    act(() => store.getState().selectStream(0x0201, 0x0201));
    await waitFor(() => expect(dashboardCalls(transport)).toHaveLength(2));
  });

  test("results made with old settings say so and offer to run the analysis again", async () => {
    covers("VCONF.RUN.01");
    let outdated = false;
    const transport = engine(() => ({ ...syntheticDashboard("complete", SYNTHETIC_TS_BYTES), outdated }));
    const { store } = renderView(transport);
    await screen.findByTestId("tr-grid");
    expect(screen.queryByTestId("tr-outdated")).toBeNull();
    // Réglage changé : la vue est relue.
    outdated = true;
    const old = syntheticSettings();
    act(() => store.setState({ settings: { ...old, tr101290: { ...old.tr101290, pat_interval_ms: 321 } } }));
    expect(plain((await screen.findByTestId("tr-outdated")).textContent)).toMatch(/ont changé : ces résultats sont ceux des anciens/);
    outdated = false;
    fireEvent.click(screen.getByTestId("tr-rerun"));
    await waitFor(() => expect(transport.calls.some((c) => c.method === "start_analysis")).toBe(true));
    act(() => transport.emit({ type: "job", job: syntheticTrJob("running", 0.1) }));
    await waitFor(() => expect(screen.queryByTestId("tr-outdated")).toBeNull());
  });

  test("dashboard reloads on each transport progress event and shows partial state", async () => {
    covers("TS.TR.PARTIAL.01");
    let bytes = 0;
    const transport = engine(() => syntheticDashboard("running", bytes));
    renderView(transport);
    await waitFor(() => expect(screen.getByTestId("tr-state")).toHaveTextContent(/Analyse en cours/));
    expect(dashboardCalls(transport)).toHaveLength(1);
    // Trois événements de progression de la tâche de transport : trois relectures.
    for (const [k, progress] of [0.25, 0.5, 0.75].entries()) {
      bytes = Math.round(SYNTHETIC_TS_BYTES * progress);
      act(() => transport.emit({ type: "job", job: syntheticTrJob("running", progress) }));
      await waitFor(() => expect(dashboardCalls(transport)).toHaveLength(k + 2));
      await waitFor(() =>
        expect(plain(screen.getByTestId("tr-state").textContent)).toContain(`${Math.floor(progress * 100)} %`),
      );
    }
    // Un événement d'une autre tâche ne relit rien.
    act(() => transport.emit({ type: "job", job: { ...syntheticTrJob("running", 0.9), kind: "export", job: 99 } }));
    expect(dashboardCalls(transport)).toHaveLength(4);
    // État partiel : progression, résultats partiels, indicateur pas encore évalué « en cours ».
    expect(plain(screen.getByTestId("tr-state").textContent)).toMatch(/75 % · résultats partiels/);
    expect(within(row("1.6")).getByRole("img").getAttribute("aria-label")).toBe("Pas encore évalué");
    expect(screen.getByTestId("tr-stop")).toBeEnabled();
    expect(plain(screen.getByTestId("tr-kpi-progress").textContent)).toContain("75 %");
  });

  test("progress events during a read let it finish then read once more", async () => {
    const pending: (() => void)[] = [];
    const transport = engine(() => syntheticDashboard("running", 1000));
    transport.on(
      "tr_dashboard",
      (r) =>
        new Promise((resolve) => {
          pending.push(() => resolve({ type: "ready", session: r.session, value: syntheticDashboard("running", 1000) }));
        }),
    );
    renderView(transport);
    await waitFor(() => expect(dashboardCalls(transport)).toHaveLength(1));
    // Trois événements pendant la lecture : elle n'est pas abandonnée, rien n'est relu.
    for (const p of [0.1, 0.2, 0.3]) act(() => transport.emit({ type: "job", job: syntheticTrJob("running", p) }));
    expect(dashboardCalls(transport)).toHaveLength(1);
    await act(() => {
      pending.shift()?.();
      return Promise.resolve();
    });
    // Lecture finie : une seule relecture, puis plus rien.
    await waitFor(() => expect(dashboardCalls(transport)).toHaveLength(2));
    await act(() => {
      pending.shift()?.();
      return Promise.resolve();
    });
    await screen.findByTestId("tr-grid");
    expect(dashboardCalls(transport)).toHaveLength(2);
  });

  test("arrival times of occurrences are marked as estimated", async () => {
    covers("RPT.ARRIVAL.01");
    // 2.4 : dernière occurrence sans heure d'arrivée (avant la base de temps) : dite par son paquet, sans marque.
    const dash = (): TrDashboard => {
      const d = syntheticDashboard("complete");
      return {
        ...d,
        indicators: d.indicators.map((v) =>
          v.indicator === "2.4" && v.last !== null ? { ...v, last: { ...v.last, arrival: null } } : v,
        ),
      };
    };
    renderView(engine(dash));
    await waitFor(() => expect(row("1.4")).toBeInTheDocument());
    for (const cell of ["tr-first", "tr-last"]) {
      const at = within(row("1.4")).getByTestId(cell).closest("[role=gridcell]");
      if (!(at instanceof HTMLElement)) throw new Error("cellule absente");
      const mark = within(at).getByTestId("tr-arrival-estimated");
      expect(mark).toHaveTextContent("≈");
      expect(mark.getAttribute("data-tip")).toBe("Heure d’arrivée estimée d’après les PCR");
      expect(mark).toHaveAccessibleName("Heure d’arrivée estimée d’après les PCR");
    }
    const first = within(row("2.4")).getByTestId("tr-first").closest("[role=gridcell]");
    const last = within(row("2.4")).getByTestId("tr-last").closest("[role=gridcell]");
    if (!(first instanceof HTMLElement) || !(last instanceof HTMLElement)) throw new Error("cellule absente");
    expect(within(first).queryByTestId("tr-arrival-estimated")).not.toBeNull();
    expect(within(last).queryByTestId("tr-arrival-estimated")).toBeNull();
  });

  test("no estimated mark when the engine root info does not say the arrival is estimated", async () => {
    covers("RPT.ARRIVAL.01");
    // La marque vient de `RootInfo.arrival` (source donnée par le moteur), jamais de la seule présence
    // d'une heure : un RootInfo sans `arrival` ne donne aucune marque, l'heure reste affichée.
    const ready = syntheticReadySession(1);
    if (ready.file === null) throw new Error("fichier absent");
    const root = { type: "transport_stream", packet_size: 188 } as unknown as RootInfo;
    const session: Session = { ...ready, file: { ...ready.file, root } };
    renderView(engine(() => syntheticDashboard("complete")), "fr", session);
    await waitFor(() => expect(row("1.4")).toBeInTheDocument());
    const at = within(row("1.4")).getByTestId("tr-first").closest("[role=gridcell]");
    if (!(at instanceof HTMLElement)) throw new Error("cellule absente");
    expect(within(at).getByTestId("tr-first").textContent).not.toBe("");
    expect(screen.queryAllByTestId("tr-arrival-estimated")).toHaveLength(0);
  });

  test("dashboard shows engine states counts and jumps to the first occurrence", async () => {
    const transport = engine(() => syntheticDashboard("complete"));
    const { store } = renderView(transport);
    await waitFor(() => expect(row("1.4")).toBeInTheDocument());
    // Treize lignes, dans l'ordre de la norme, en deux sections.
    expect(screen.getAllByTestId("tr-row").map((r) => r.dataset["code"])).toEqual([
      "1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "2.1", "2.2", "2.3a", "2.3b", "2.4", "2.5", "2.6",
    ]);
    expect(row("1.4").dataset["led"]).toBe("err");
    expect(within(row("1.4")).getByTestId("tr-occ")).toHaveTextContent("3");
    expect(row("2.4").dataset["led"]).toBe("warn");
    expect(row("1.1").dataset["led"]).toBe("ok");
    // Sans objet pour ces PID : LED inactive, aucune occurrence.
    expect(row("2.6").dataset["led"]).toBe("off");
    expect(within(row("2.6")).getByTestId("tr-occ")).toHaveTextContent("—");
    // Première occurrence de 1.4 : image 40 courante ; la dernière n'a pas d'image située.
    fireEvent.click(within(row("1.4")).getByTestId("tr-first"));
    expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 40 });
    expect(within(row("1.4")).getByTestId("tr-last")).toBeDisabled();
    // Histogramme des seuls indicateurs qui ont des occurrences.
    await waitFor(() => expect(within(row("1.4")).getAllByTestId("tr-bin").filter((b) => b.dataset["hit"] === "true")).toHaveLength(1));
    const hist = transport.calls.filter((c) => c.method === "tr_histogram").map((c) => (c.request as { indicator: string }).indicator);
    expect(new Set(hist)).toEqual(new Set(["1.4", "2.4"]));
    // Synthèse : erreurs et avertissements comptés tels que le moteur les rend.
    expect(plain(screen.getByTestId("tr-kpi-p1").textContent)).toContain("1 erreur · 0 avertissement");
    expect(screen.getByTestId("tr-kpi-p1").dataset["led"]).toBe("err");
    expect(plain(screen.getByTestId("tr-kpi-p2").textContent)).toContain("0 erreur · 1 avertissement");
    // Sans objet hors filtre : « Sans objet », sans parler de PID choisis.
    expect(within(row("2.6")).getByRole("img").getAttribute("aria-label")).toBe("Sans objet");
    // Informations PCR du PID du PCR du programme.
    await waitFor(() => expect(screen.getAllByTestId("tr-pcr-row")).toHaveLength(2));
  });

  test("keyboard moves through indicators with one tab stop", async () => {
    const transport = engine(() => syntheticDashboard("complete"));
    const { store } = renderView(transport);
    await waitFor(() => expect(row("1.4")).toBeInTheDocument());
    const grid = screen.getByTestId("tr-grid");
    expect(grid.tabIndex).toBe(0);
    for (const b of within(grid).getAllByRole("button")) expect(b.tabIndex).toBe(-1);
    grid.focus();
    fireEvent.keyDown(grid, { key: "Home" });
    for (let i = 0; i < 3; i++) fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(grid.getAttribute("aria-activedescendant")).toBe(row("1.4").id);
    // Information de la ligne active atteignable : décrite par l'infobulle de l'indicateur.
    const described = row("1.4").getAttribute("aria-describedby") ?? "";
    expect(plain(document.getElementById(described)?.textContent)).toMatch(/continuité/i);
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 40 });
  });

  test("pid filter asks the engine for that pid only", async () => {
    const transport = engine(() => syntheticDashboard("complete"));
    renderView(transport);
    await waitFor(() => expect(row("1.4")).toBeInTheDocument());
    fireEvent.change(screen.getByTestId("tr-filter-pid"), { target: { value: String(0x0100) } });
    await waitFor(() => expect(dashboardCalls(transport).at(-1)?.pids).toEqual([0x0100]));
    // Histogrammes du même PID.
    await waitFor(() => expect(histogramPids(transport)).toContainEqual([0x0100]));
    // Sous un filtre, « sans objet » dit « pour les PID choisis ».
    await waitFor(() =>
      expect(within(row("2.6")).getByRole("img").getAttribute("aria-label")).toBe("Sans objet pour les PID choisis"),
    );
    // Retour à tous les PID.
    fireEvent.change(screen.getByTestId("tr-filter-pid"), { target: { value: "" } });
    await waitFor(() => expect(dashboardCalls(transport).at(-1)?.pids).toEqual([]));
  });

  test("program filter asks the engine for the pids the tree lists under the program", async () => {
    const transport = engine(() => syntheticDashboard("complete"));
    renderView(transport);
    await waitFor(() => expect(row("1.4")).toBeInTheDocument());
    // Programme 1 de l'arbre : PMT 0x1000, flux 0x0100 (porteur du PCR) et 0x0101.
    fireEvent.change(screen.getByTestId("tr-filter-program"), { target: { value: "1" } });
    await waitFor(() => expect(dashboardCalls(transport).at(-1)?.pids).toEqual([0x0100, 0x0101, 0x1000]));
    // Histogrammes : les PID du programme, sommés par le moteur.
    await waitFor(() => expect(histogramPids(transport)).toContainEqual([0x0100, 0x0101, 0x1000]));
    expect(screen.getByTestId("tr-filter-pid")).toHaveValue("");
    // Un PID choisi remplace le programme.
    fireEvent.change(screen.getByTestId("tr-filter-pid"), { target: { value: String(0x0101) } });
    await waitFor(() => expect(dashboardCalls(transport).at(-1)?.pids).toEqual([0x0101]));
    expect(screen.getByTestId("tr-filter-program")).toHaveValue("");
  });

  test("synthesis tiles never claim conformity without faults", async () => {
    // Analyse finie sans erreur ni avertissement, mais un indicateur jamais évalué.
    const transport = engine(() => {
      const d = syntheticDashboard("complete");
      return {
        ...d,
        indicators: d.indicators.map((v) =>
          v.indicator === "1.6"
            ? { ...v, state: "pending" as const }
            : v.state === "error" || v.state === "warning"
              ? { ...v, state: "correct" as const, total: 0, first: null, last: null }
              : v,
        ),
      };
    });
    renderView(transport);
    await waitFor(() => expect(row("1.4")).toBeInTheDocument());
    for (const p of ["p1", "p2"]) {
      const tile = screen.getByTestId(`tr-kpi-${p}`);
      expect(tile.dataset["led"]).toBe("info");
      expect(plain(tile.textContent)).toContain("Aucune faute relevée");
    }
    // Jamais évalué alors que l'analyse est finie : données insuffisantes, LED neutre.
    expect(row("1.6").dataset["led"]).toBe("off");
    expect(within(row("1.6")).getByRole("img").getAttribute("aria-label")).toMatch(/^Données insuffisantes/);
  });

  test("indicator names stay untranslated", async () => {
    covers("I18N.TERMS.01");
    for (const locale of ["fr", "en"] as const) {
      const transport = engine(() => syntheticDashboard("complete"));
      const { unmount } = renderView(transport, locale);
      await waitFor(() => expect(row("1.4")).toBeInTheDocument());
      const name = within(row("1.4")).getByTestId("tr-name");
      expect(name.textContent).toBe("Continuity_count_error");
      expect(name.getAttribute("translate")).toBe("no");
      expect(row("1.4").dataset["tip"]).toMatch(locale === "fr" ? /compteur de continuité/i : /continuity counter/i);
      unmount();
    }
  });

  test("without analysis the view offers to launch it", async () => {
    const transport = engine(() => syntheticNoDashboard());
    renderView(transport);
    const run = await screen.findByTestId("tr-run");
    expect(screen.queryAllByTestId("tr-row")).toHaveLength(0);
    fireEvent.click(run);
    await waitFor(() => expect(transport.calls.some((c) => c.method === "start_analysis")).toBe(true));
    const req = transport.calls.find((c) => c.method === "start_analysis")?.request as StartAnalysisRequest;
    expect(req.kinds).toEqual(["tr101290", "bitrate"]);
  });

  test("stop cancels the reflected analysis job and failed reads are shown in place", async () => {
    let fail = false;
    const transport = engine(() => syntheticDashboard("running", 1000));
    const io: ApiError = { type: "io", kind: "other" };
    transport.on("tr_dashboard", (r) => (fail ? io : { type: "ready", session: r.session, value: syntheticDashboard("running", 1000) }));
    renderView(transport);
    fireEvent.click(await screen.findByTestId("tr-stop"));
    await waitFor(() =>
      expect(transport.calls.find((c) => c.method === "cancel_job")?.request).toEqual({ session: 1, job: SYNTHETIC_TR_JOB }),
    );
    // Relecture en échec : l'erreur dans la vue, avec « Réessayer », jamais un tableau vide.
    fail = true;
    act(() => transport.emit({ type: "job", job: syntheticTrJob("cancelled", 0.1) }));
    await screen.findByRole("alert");
    expect(screen.getByRole("button", { name: "Réessayer" })).toBeInTheDocument();
    // Barre d'outils : l'état n'est plus connu, ni « en cours » ni « Interrompre ».
    expect(screen.getByTestId("tr-state")).not.toHaveTextContent(/en cours/);
    expect(screen.getByTestId("tr-state")).toHaveTextContent(/État de l’analyse inconnu/);
    expect(screen.queryByTestId("tr-stop")).toBeNull();
  });

  test("a histogram read failure is told by the common tooltip, never a native title", async () => {
    const transport = engine(() => syntheticDashboard("complete")).on("tr_histogram", () => ({
      type: "internal",
      message: { id: "err-internal-x", params: [] },
    }));
    renderView(transport);
    await waitFor(() => expect(within(row("1.4")).getByTestId("tr-hist").dataset["state"]).toBe("error"));
    const cell = within(row("1.4")).getByTestId("tr-hist");
    expect(cell).not.toHaveAttribute("title");
    const tip = cell.getAttribute("data-tip") ?? "";
    expect(tip).not.toBe("");
    fireEvent.mouseEnter(cell);
    expect(screen.getAllByRole("tooltip").map((t) => t.textContent)).toContain(tip);
  });
});

describe("transport view of an mp4", () => {
  const summary = (o: Partial<Mp4Summary> = {}): Mp4Summary => ({
    kind: "mp4",
    tracks: [
      { track_id: 1, kind: { type: "video" }, handler: "vide", codec: "avc1", duration_s: 1800, samples: 45_000, mean_bps: 7_460_000, encrypted: false, timescale: 12_800, edits: 1 },
      { track_id: 2, kind: { type: "audio", codec: "aac" }, handler: "soun", codec: "mp4a", duration_s: 1800, samples: 84_375, mean_bps: 192_000, encrypted: false, timescale: 48_000, edits: 1 },
    ],
    fragments: null,
    untracked: null,
    layout: { moov_offset: 0x6ac1e171, moov_size: 2_000_000, moov_after_mdat: true, mdat_count: 1, mdat_bytes: 1_920_000_000 },
    ...o,
  });
  function renderMp4(root: StructureNode, value: Mp4Summary, locale: RenderLocale = "fr") {
    const transport = engine(() => syntheticDashboard()).on("mp4_summary", (r) => ({ type: "ready", session: r.session, value }));
    renderWithApp(<TransportView root={root} />, {
      transport,
      locale,
      state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: 1, pid: 1 }, current: { video: 1, presIdx: 0 } },
    });
    return transport;
  }
  const cells = (tr: HTMLElement): string[] => within(tr).getAllByRole("cell").map((c) => plain(c.textContent));

  test("an mp4 shows « TR 101 290 sans objet » and its track table, never a TR 101 290 indicator", async () => {
    const transport = renderMp4(syntheticMp4Tree().root, summary());
    await waitFor(() => expect(screen.getAllByTestId("mp4-track-row")).toHaveLength(2));
    expect(plain(screen.getByTestId("transport-na").textContent)).toContain("TR 101 290 sans objet pour ce conteneur");
    expect(plain(screen.getByTestId("transport-na").textContent)).toContain("conteneur MP4 (ISO/IEC 14496-12)");
    const headers = screen.getAllByRole("columnheader").map((h) => plain(h.textContent));
    expect(headers).toEqual(["track_ID", "Type", "Codec", "timescale", "Durée", "Échantillons", "Débit moyen"]);
    const [video, audio] = screen.getAllByTestId("mp4-track-row");
    expect(cells(video!)).toEqual(["1", "vidéo", "avc1", "12 800", "00:30:00.000", "45 000", "7,5 Mbit/s"]);
    expect(cells(audio!)).toEqual(["2", "audio", "mp4a", "48 000", "00:30:00.000", "84 375", "192,0 kbit/s"]);
    // Ni indicateur, ni tableau de bord, ni lancement d'analyse TR 101 290.
    expect(screen.queryByTestId("tr-grid")).toBeNull();
    expect(screen.queryByTestId("tr-run")).toBeNull();
    expect(transport.calls.some((c) => c.method === "tr_dashboard")).toBe(false);
    expect(plain(screen.getByTestId("mp4-fragmentation").textContent)).toContain("aucune");
    // `moov` après le `mdat` (sans +faststart) : « fin de fichier » en avertissement, offset en infobulle.
    const moov = screen.getByTestId("mp4-moov");
    expect(plain(moov.textContent)).toBe("moovfin de fichier");
    expect(within(moov).getByRole("img")).toHaveAccessibleName("Avertissement");
    expect(moov.getAttribute("data-tip")).toContain("0x6AC1E171");
    expect(plain(screen.getByTestId("mp4-mdat").textContent)).toBe("mdat1,79 Go");
    expect(plain(screen.getByTestId("mp4-edits").textContent)).toBe("edts / elst1 entrée");
  });

  test("an mp4 with its moov first says so without warning", async () => {
    renderMp4(syntheticMp4Tree().root, summary({ layout: { moov_offset: 32, moov_size: 900, moov_after_mdat: false, mdat_count: 1, mdat_bytes: 10_000 } }));
    await waitFor(() => expect(screen.getByTestId("mp4-moov")).toBeInTheDocument());
    expect(plain(screen.getByTestId("mp4-moov").textContent)).toBe("moovdébut de fichier");
    expect(within(screen.getByTestId("mp4-moov")).getByRole("img")).toHaveAccessibleName("Conforme");
  });

  test("an fMP4 adds its fragments, and samples of undeclared tracks when there are some", async () => {
    renderMp4(
      syntheticMp4Tree({ kind: "fragmented", fragments: 500 }).root,
      summary({
        kind: "fragmented",
        fragments: { count: 500, min_s: 2, max_s: 2.002, sidx: true, cmaf: true, tfdt_gaps: 1, events: 4 },
        untracked: { trafs: 3, samples: 150, bytes: 90_000 },
      }),
    );
    await waitFor(() => expect(screen.getByTestId("mp4-fragments")).toBeInTheDocument());
    const frags = plain(screen.getByTestId("mp4-fragments").textContent);
    expect(frags).toContain("500");
    expect(frags).toContain("2,000 s – 2,002 s");
    expect(frags).toContain("sidx");
    expect(plain(screen.getByTestId("mp4-tfdt").textContent)).toBe("tfdt1 discontinuité");
    expect(within(screen.getByTestId("mp4-tfdt")).getByRole("img")).toHaveAccessibleName("Erreur");
    expect(plain(screen.getByTestId("mp4-emsg").textContent)).toBe("emsg4");
    expect(plain(screen.getByTestId("mp4-untracked").textContent)).toBe(
      "3 traf hors des pistes déclarées : 150 échantillons, 87,9 Ko",
    );
  });

  test("a variant's event count includes its manifest's: labelled « Événements », not emsg", async () => {
    renderMp4(syntheticCmafTree().root, summary({ kind: "fragmented", fragments: { count: 10, min_s: 6, max_s: 6, sidx: false, cmaf: true, events: 3 } }));
    await waitFor(() => expect(screen.getByTestId("mp4-emsg")).toBeInTheDocument());
    expect(plain(screen.getByTestId("mp4-emsg").textContent)).toBe("Événements3");
  });

  test("an fMP4 variant says TR 101 290 does not apply, in english too", async () => {
    renderMp4(syntheticCmafTree().root, summary({ kind: "fragmented", fragments: { count: 10, min_s: 6, max_s: 6, sidx: false, cmaf: true } }), "en");
    await waitFor(() => expect(screen.getAllByTestId("mp4-track-row")).toHaveLength(2));
    const na = plain(screen.getByTestId("transport-na").textContent);
    expect(na).toContain("TR 101 290 does not apply to this container");
    expect(na).toContain("fragmented MP4 (CMAF)");
    expect(cells(screen.getAllByTestId("mp4-track-row")[0]!)).toEqual(["1", "video", "avc1", "12,800", "00:30:00.000", "45,000", "7.5 Mbit/s"]);
  });
});
