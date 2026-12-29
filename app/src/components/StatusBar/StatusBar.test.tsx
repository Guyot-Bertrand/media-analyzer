import type {
  IndexInfo,
  JobInfo,
  MsgRef,
  Session,
  StructureNode,
} from "@contract";
import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import {
  SYNTHETIC_VIDEO,
  syntheticJob,
  syntheticOpeningSession,
  syntheticReadySession,
  syntheticSettings,
  syntheticStructure,
} from "../../test/fixtures/syntheticEngine";
import { ottVariant, syntheticCmafTree, syntheticMp4Tree, syntheticOttTree } from "../../test/fixtures/syntheticTree";
import { syntheticDashTree } from "../../test/fixtures/syntheticDash";
import { renderWithApp } from "../../test/render";
import { StatusBar } from "./StatusBar";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string =>
  (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const RUNNING: IndexInfo = {
  bytes_done: 752_000,
  bytes_total: 1_880_000,
  complete: false,
  cancelled: false,
};

function indexJob(job: number, state: JobInfo["state"], session = 1): JobInfo {
  return {
    ...syntheticJob(job, state, session),
    kind: "index",
    progress: state === "done" ? 1 : 0.4,
  };
}

function renderBar(
  o: {
    transport?: FakeTransport;
    index?: IndexInfo | null;
    jobs?: JobInfo[];
    locale?: "fr" | "en";
    root?: StructureNode | null;
    session?: Session;
  } = {},
) {
  const transport = o.transport ?? new FakeTransport();
  // Moteur simulé pour la relecture faite à la connexion (réglages, session, journal, tâches) :
  // aucun échec de relecture inventé par l'absence de gestionnaire (revue finale V-I9).
  transport
    .on("settings", () => syntheticSettings())
    .on("session", () => syntheticReadySession(1))
    .on("lifecycle", () => ({ messages: [] }))
    .on("jobs", (r) => ({ session: r.session, value: { jobs: o.jobs ?? [] } }))
    .on("structure", (r) => ({
      type: "ready",
      session: r.session,
      value: syntheticStructure(),
    }))
    .on("select_video", (r) => ({ session: r.session, value: null }));
  const jobs: Record<number, JobInfo> = {};
  for (const j of o.jobs ?? []) jobs[j.job] = j;
  const r = renderWithApp(
    <StatusBar {...(o.root === undefined ? {} : { root: o.root })} />,
    {
      transport,
      ...(o.locale === undefined ? {} : { locale: o.locale }),
      state: {
        connection: "up",
        sessionId: 1,
        session: o.session ?? syntheticReadySession(1),
        index: o.index === undefined ? RUNNING : o.index,
        jobs,
        settings: syntheticSettings(),
        current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
      },
    },
  );
  return { ...r, transport };
}

describe("status bar", () => {
  test("indexing shows percent and cancel then disappears", () => {
    covers("UI.STATUS.01");
    const transport = new FakeTransport().on("cancel_job", () => null);
    renderBar({ transport, jobs: [indexJob(5, "running")] });
    expect(plain(screen.getByTestId("status-file").textContent)).toBe(
      "one_program.ts",
    );
    expect(plain(screen.getByTestId("status-size").textContent)).toBe(
      "1,79 Mo",
    );
    expect(plain(screen.getByTestId("status-index-text").textContent)).toBe(
      "Indexation 40 %",
    );
    expect(screen.getByRole("progressbar")).toHaveAttribute(
      "aria-valuenow",
      "40",
    );
    expect(plain(screen.getByTestId("status-index").textContent)).toContain(
      "734 Ko / 1,79 Mo",
    );
    const cancel = screen.getByRole("button", { name: "Annuler" });
    fireEvent.click(cancel);
    expect(transport.calls).toContainEqual({
      method: "cancel_job",
      request: { session: 1, job: 5 },
    });
    expect(cancel).toHaveAttribute("aria-disabled", "true");
    // Fin de l'indexation : la progression et « Annuler » disparaissent, la fin est dite.
    act(() =>
      transport.emit({
        type: "index_progress",
        session: 1,
        index: { ...RUNNING, bytes_done: RUNNING.bytes_total, complete: true },
        frames: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      }),
    );
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.queryByRole("button", { name: "Annuler" })).toBeNull();
    expect(plain(screen.getByTestId("status-index-text").textContent)).toBe(
      "Indexation terminée",
    );
  });

  test("cancelled indexing says so and failed indexing gives its reason", () => {
    const transport = new FakeTransport();
    renderBar({ transport, jobs: [indexJob(5, "running")] });
    act(() => transport.emit({ type: "job", job: indexJob(5, "cancelled") }));
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.getByTestId("status-index")).toHaveAttribute(
      "data-state",
      "cancelled",
    );
    expect(plain(screen.getByTestId("status-index-text").textContent)).toBe(
      "Indexation annulée",
    );
    expect(plain(screen.getByTestId("status-live").textContent)).toBe(
      "Indexation annulée",
    );

    act(() =>
      transport.emit({
        type: "job",
        job: {
          ...indexJob(6, "failed"),
          error: { type: "io", kind: "truncated" },
        },
      }),
    );
    expect(screen.getByTestId("status-index")).toHaveAttribute(
      "data-state",
      "failed",
    );
    expect(plain(screen.getByTestId("status-index-text").textContent)).toMatch(
      /^Indexation en échec : \S/,
    );
  });

  test("a refused index cancellation is shown and a late refusal of a replaced session is ignored", async () => {
    const pending: { refuse: (() => void) | null } = { refuse: null };
    const transport = new FakeTransport()
      .on("session", () => syntheticOpeningSession(2))
      .on(
        "cancel_job",
        (r) =>
          new Promise((resolve) => {
            pending.refuse = () => resolve({ type: "unknown_job", job: r.job });
          }),
      );
    renderBar({ transport, jobs: [indexJob(5, "running")] });
    fireEvent.click(screen.getByRole("button", { name: "Annuler" }));
    act(() => pending.refuse?.());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /^Annulation refusée/,
    );

    // Nouvelle session pendant une seconde demande : son refus tardif n'est pas affiché.
    act(() => transport.emit({ type: "job", job: indexJob(5, "running") }));
    fireEvent.click(screen.getByRole("button", { name: "Annuler" }));
    act(() =>
      transport.emit({
        type: "session",
        session: 2,
        state: "opening",
        error: null,
      }),
    );
    // Session 2 : indexation en cours, tâche `index` de même numéro que celle de la session 1.
    act(() => {
      transport.emit({ type: "job", job: indexJob(5, "running", 2) });
      transport.emit({
        type: "index_progress",
        session: 2,
        index: RUNNING,
        frames: [{ video: SYNTHETIC_VIDEO, published: 3 }],
      });
    });
    expect(screen.getByRole("button", { name: "Annuler" })).not.toHaveAttribute(
      "aria-disabled",
    );
    await act(async () => {
      pending.refuse?.();
      await Promise.resolve();
    });
    expect(screen.queryByRole("alert")).toBeNull();
  });

  test("background tasks show progress cancel cancelled and failed with their message", () => {
    const transport = new FakeTransport().on("cancel_job", () => null);
    renderBar({
      transport,
      index: { ...RUNNING, bytes_done: RUNNING.bytes_total, complete: true },
    });
    act(() =>
      transport.emit({
        type: "job",
        job: { ...syntheticJob(9, "running"), progress: 0.426 },
      }),
    );
    const job = screen.getByTestId("status-job-transport");
    expect(plain(job.textContent)).toContain("Analyse du transport : 42 %");
    fireEvent.click(within(job).getByRole("button", { name: "Annuler" }));
    expect(transport.calls).toContainEqual({
      method: "cancel_job",
      request: { session: 1, job: 9 },
    });

    act(() =>
      transport.emit({
        type: "job",
        job: { ...syntheticJob(9, "cancelled"), progress: 0.426 },
      }),
    );
    expect(plain(screen.getByTestId("status-job-transport").textContent)).toBe(
      "Analyse du transport : tâche annulée",
    );
    expect(
      within(screen.getByTestId("status-job-transport")).queryByRole("button"),
    ).toBeNull();
    // Coupé faute de place, son texte reste entier dans l'infobulle.
    expect(plain(screen.getByText(/tâche annulée/).closest("[data-tip]")?.getAttribute("data-tip"))).toContain("Analyse du transport : tâche annulée");

    act(() =>
      transport.emit({
        type: "job",
        job: {
          ...syntheticJob(11, "failed"),
          kind: "syntax_check",
          error: { type: "io", kind: "truncated" },
        },
      }),
    );
    expect(
      plain(screen.getByTestId("status-job-syntax_check").textContent),
    ).toMatch(/^Contrôle de syntaxe : tâche en échec \(\S.*\)$/);

    // Une tâche finie s'efface ; les requêtes différées ne sont jamais montrées.
    act(() =>
      transport.emit({
        type: "job",
        job: { ...syntheticJob(12, "running"), kind: "query", progress: null },
      }),
    );
    act(() => transport.emit({ type: "job", job: syntheticJob(13, "done") }));
    expect(screen.queryByTestId("status-job-transport")).toBeNull();
    expect(screen.queryByTestId("status-job-query")).toBeNull();
  });

  /** Fichier à deux vidéos, dont `buffers` et `timings` disent les tâches. */
  function twoVideos(jobs: JobInfo[], owners: { buffers?: [number, number][]; timings?: [number, number][] }) {
    const session = syntheticReadySession(1);
    const [first] = session.file?.videos ?? [];
    if (session.file === null || first === undefined) throw new Error("vidéo attendue");
    const videos = [first, { ...first, video: 0x0200 }];
    const list = (l: [number, number][] = []) => l.map(([video, job]) => ({ video, job }));
    const transport = new FakeTransport()
      .on("cancel_job", () => null)
      .on("analyses", (r) => ({ session: r.session, value: { analyses: [], videos: [], buffers: list(owners.buffers), timings: list(owners.timings) } }));
    return renderBar({ transport, jobs, session: { ...session, file: { ...session.file, videos } }, index: { ...RUNNING, bytes_done: RUNNING.bytes_total, complete: true } });
  }

  test("status_bar_progress", () => {
    covers("BUF.PASS.01");
    const { transport } = renderBar({ transport: new FakeTransport().on("cancel_job", () => null), jobs: [{ ...syntheticJob(9, "running"), kind: "buffers", progress: 0.426 }] });
    const job = screen.getByTestId("status-job-buffers");
    // Une seule vidéo : son nom n'apprendrait rien.
    expect(plain(job.textContent)).toBe("Contrôle des buffers : 42 %Annuler");
    fireEvent.click(within(job).getByRole("button", { name: "Annuler" }));
    expect(transport.calls).toContainEqual({ method: "cancel_job", request: { session: 1, job: 9 } });
  });

  test("status_bar_names_video", async () => {
    covers("BUF.PASS.01");
    twoVideos([{ ...syntheticJob(9, "running"), kind: "buffers", progress: 0.426 }], { buffers: [[0x0200, 9]] });
    await waitFor(() => expect(plain(screen.getByTestId("status-job-buffers").textContent)).toContain("Contrôle des buffers (0x0200) : 42 %"));
  });

  test("two passes at once are both shown, each with its video and its own cancel", async () => {
    covers("BUF.PASS.01");
    const jobs: JobInfo[] = [
      { ...syntheticJob(8, "cancelled"), kind: "buffers", progress: 0.1 },
      { ...syntheticJob(9, "running"), kind: "buffers", progress: 0.426 },
      { ...syntheticJob(10, "pending"), kind: "buffers", progress: null },
    ];
    const { transport } = twoVideos(jobs, { buffers: [[SYNTHETIC_VIDEO, 9], [0x0200, 10]] });
    await waitFor(() => expect(plain(screen.getAllByTestId("status-job-buffers")[1]?.textContent)).toContain("(0x0200)"));
    const [one, two, ...rest] = screen.getAllByTestId("status-job-buffers");
    // L'ancienne passe, arrêtée, n'est plus dite.
    expect(rest).toEqual([]);
    expect(plain(one?.textContent)).toContain("42 %");
    expect(plain(two?.textContent)).toContain("en attente");
    fireEvent.click(within(two as HTMLElement).getByRole("button", { name: "Annuler" }));
    expect(transport.calls).toContainEqual({ method: "cancel_job", request: { session: 1, job: 10 } });
  });

  test("decode mode is the one the engine reports for the shown track", () => {
    const transport = new FakeTransport();
    renderBar({ transport });
    // Aucun mode rendu : rien n'est affiché (ni « matériel » ni « logiciel » supposé).
    expect(screen.queryByTestId("status-decode")).toBeNull();
    act(() =>
      transport.emit({
        type: "decode_mode",
        session: 1,
        video: SYNTHETIC_VIDEO,
        mode: "hardware",
      }),
    );
    expect(plain(screen.getByTestId("status-decode").textContent)).toBe(
      "Décodage : matériel",
    );
    act(() =>
      transport.emit({
        type: "decode_mode",
        session: 1,
        video: SYNTHETIC_VIDEO,
        mode: "unavailable",
      }),
    );
    expect(plain(screen.getByTestId("status-decode").textContent)).toBe(
      "Décodage : indisponible",
    );
    act(() =>
      transport.emit({
        type: "decode_mode",
        session: 1,
        video: SYNTHETIC_VIDEO,
        mode: "software",
      }),
    );
    expect(plain(screen.getByTestId("status-decode").textContent)).toBe(
      "Décodage : logiciel",
    );
  });

  test("bridge disconnection is shown with a reconnect button", async () => {
    const transport = new FakeTransport();
    const { store } = renderBar({ transport });
    expect(screen.getByTestId("connection")).toHaveAttribute(
      "data-state",
      "up",
    );
    expect(screen.queryByRole("button", { name: "Reconnecter" })).toBeNull();

    act(() => transport.connect(false));
    expect(screen.getByTestId("connection")).toHaveAttribute(
      "data-state",
      "down",
    );
    expect(plain(screen.getByTestId("connection").textContent)).toBe(
      "Moteur déconnecté",
    );
    expect(plain(screen.getByTestId("status-live").textContent)).toBe(
      "Moteur déconnecté",
    );

    // Reconnexion en échec : dite, le bouton reste.
    transport.reconnectResult = false;
    const button = screen.getByRole("button", { name: "Reconnecter" });
    button.focus();
    expect(button).toHaveFocus();
    fireEvent.click(button);
    expect(
      await screen.findByTestId("status-reconnect-failed"),
    ).toHaveTextContent("Reconnexion en échec");
    expect(store.getState().connection).toBe("down");

    // Reconnexion réussie : la liaison est dite rétablie, le bouton disparaît.
    transport.reconnectResult = null;
    fireEvent.click(screen.getByRole("button", { name: "Reconnecter" }));
    expect(screen.getByTestId("connection")).toHaveAttribute(
      "data-state",
      "connecting",
    );
    expect(screen.getByRole("button", { name: "Reconnecter" })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    await act(async () => {
      transport.settleReconnect(true);
      await Promise.resolve();
    });
    await waitFor(() =>
      expect(screen.getByTestId("connection")).toHaveAttribute(
        "data-state",
        "up",
      ),
    );
    expect(plain(screen.getByTestId("connection").textContent)).toBe(
      "Moteur connecté",
    );
    expect(screen.queryByRole("button", { name: "Reconnecter" })).toBeNull();
    expect(screen.queryByTestId("status-reconnect-failed")).toBeNull();
  });

  test("a takeover by another tab is shown with a take-back button", async () => {
    const transport = new FakeTransport();
    renderBar({ transport });
    act(() => transport.connect(false, "taken-over"));
    expect(screen.getByTestId("connection")).toHaveAttribute(
      "data-state",
      "taken-over",
    );
    expect(plain(screen.getByTestId("connection").textContent)).toBe(
      "Application ouverte dans un autre onglet",
    );
    expect(plain(screen.getByTestId("status-live").textContent)).toBe(
      "Application ouverte dans un autre onglet",
    );
    expect(screen.queryByRole("button", { name: "Reconnecter" })).toBeNull();
    transport.reconnectResult = null;
    fireEvent.click(screen.getByRole("button", { name: "Reprendre ici" }));
    expect(transport.reconnects).toBe(1);
    // Pendant la tentative : le libellé de la prise de main reste, bouton désactivé.
    expect(screen.getByTestId("connection")).toHaveAttribute(
      "data-state",
      "connecting",
    );
    expect(
      screen.getByRole("button", { name: "Reprendre ici" }),
    ).toHaveAttribute("aria-disabled", "true");
    expect(screen.queryByRole("button", { name: "Reconnecter" })).toBeNull();
    await act(async () => {
      transport.connect(true);
      transport.settleReconnect(true);
      await Promise.resolve();
    });
    await waitFor(() =>
      expect(screen.getByTestId("connection")).toHaveAttribute(
        "data-state",
        "up",
      ),
    );
    expect(screen.queryByRole("button", { name: "Reprendre ici" })).toBeNull();
  });

  test("a missing or refused token is shown and announced with where to find the url", () => {
    const transport = new FakeTransport();
    renderBar({ transport });
    act(() => transport.connect(false, "token"));
    expect(screen.getByTestId("connection")).toHaveAttribute(
      "data-state",
      "token",
    );
    expect(plain(screen.getByTestId("connection").textContent)).toBe(
      "Jeton du pont requis",
    );
    expect(plain(screen.getByTestId("status-live").textContent)).toBe(
      "Jeton du pont absent ou refusé : relancer « media-analyzer --browser » et ouvrir l’URL qu’il imprime.",
    );
    expect(
      screen.getByRole("button", { name: "Reconnecter" }),
    ).toBeInTheDocument();
  });

  test("the live region announces only the latest useful change", () => {
    const transport = new FakeTransport();
    renderBar({ transport, jobs: [indexJob(5, "running")] });
    const live = screen.getByTestId("status-live");
    act(() => transport.emit({ type: "job", job: indexJob(5, "cancelled") }));
    expect(plain(live.textContent)).toBe("Indexation annulée");
    act(() => transport.connect(false));
    expect(plain(live.textContent)).toBe("Moteur déconnecté");
    act(() => transport.connect(true));
    // Liaison rétablie : rien de nouveau à annoncer, la dernière annonce reste seule.
    expect(plain(live.textContent)).toBe("Moteur déconnecté");
  });

  test("a lost link shows indexing as uncertain with an inactive cancel", () => {
    const transport = new FakeTransport().on("cancel_job", () => null);
    renderBar({
      transport,
      jobs: [
        indexJob(5, "running"),
        { ...syntheticJob(9, "running"), progress: 0.5 },
      ],
    });
    act(() => transport.connect(false));
    const index = screen.getByTestId("status-index");
    expect(index).toHaveAttribute("data-state", "stale");
    expect(plain(screen.getByTestId("status-index-text").textContent)).toBe(
      "Indexation : 40 % au dernier relevé",
    );
    expect(within(index).getByRole("img")).toHaveAttribute(
      "aria-label",
      "Inactif",
    );
    expect(screen.queryByRole("progressbar")).toBeNull();
    const cancels = screen.getAllByRole("button", { name: "Annuler" });
    expect(cancels).toHaveLength(2);
    for (const c of cancels) {
      expect(c).toHaveAttribute("aria-disabled", "true");
      fireEvent.click(c);
      expect(plain(c.getAttribute("data-tip"))).toMatch(
        /^Moteur déconnecté : l’annulation sera possible/,
      );
      act(() => c.focus());
      expect(screen.getByRole("tooltip")).toHaveTextContent(
        /^Moteur déconnecté/,
      );
      act(() => c.blur());
    }
    expect(
      transport.calls.filter((c) => c.method === "cancel_job"),
    ).toHaveLength(0);
  });

  test("the live region ignores percent changes", () => {
    const transport = new FakeTransport();
    renderBar({ transport, jobs: [indexJob(5, "running")] });
    const live = screen.getByTestId("status-live");
    expect(live).toHaveAttribute("aria-live", "polite");
    expect(live.textContent).toBe("");
    act(() =>
      transport.emit({
        type: "index_progress",
        session: 1,
        index: { ...RUNNING, bytes_done: 1_500_000 },
        frames: [{ video: SYNTHETIC_VIDEO, published: 20 }],
      }),
    );
    expect(plain(screen.getByTestId("status-index-text").textContent)).toBe(
      "Indexation 79 %",
    );
    expect(live.textContent).toBe("");
    expect(screen.getByTestId("statusbar")).not.toHaveAttribute("aria-live");
    expect(screen.getByTestId("statusbar")).not.toHaveAttribute(
      "role",
      "status",
    );
  });

  test("no open file is said and the language buttons save the setting", async () => {
    const transport = new FakeTransport()
      .on("settings", () => syntheticSettings())
      .on("set_settings", (r) => r.settings);
    const { store } = renderWithApp(<StatusBar />, {
      transport,
      state: {
        connection: "up",
        sessionId: 1,
        session: syntheticOpeningSession(1),
        settings: syntheticSettings(),
      },
    });
    expect(screen.getByText("Aucun fichier ouvert")).toBeInTheDocument();
    const fr = screen.getByRole("button", { name: "FR" });
    const en = screen.getByRole("button", { name: "EN" });
    expect(fr).toHaveAttribute("aria-pressed", "true");
    expect(en).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(en);
    await waitFor(() =>
      expect(store.getState().settings?.ui.language).toBe("en"),
    );
    expect(transport.calls.at(-1)).toMatchObject({
      method: "set_settings",
      request: { settings: { ui: { language: "en" } } },
    });
  });

  test("a refused language change is shown in the bar until the language changes", async () => {
    const transport = new FakeTransport()
      .on("settings", () => syntheticSettings())
      .on("set_settings", () => ({ type: "io", kind: "access_denied" }));
    const { store } = renderBar({ transport });
    fireEvent.click(screen.getByRole("button", { name: "EN" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /^Langue non enregistrée/,
    );
    // Langue changée ailleurs (réglages) : l'alerte s'efface.
    const settings = syntheticSettings();
    act(() =>
      store.setState({
        settings: { ...settings, ui: { ...settings.ui, language: "system" } },
      }),
    );
    expect(screen.queryByRole("alert")).toBeNull();
  });

  test("file format gives the container the packet size and the programs of the tree", () => {
    const root = syntheticStructure().root;
    const { unmount } = renderBar({ root });
    expect(plain(screen.getByTestId("status-format").textContent)).toBe(
      "MPEG-2 TS · 188 o · 1 programme",
    );
    unmount();
    // Trois programmes dans l'arbre du moteur.
    const prog = root.children[1];
    if (prog === undefined) throw new Error("programme absent");
    const three = {
      ...root,
      children: [
        ...root.children,
        { ...prog, id: "prog:2" },
        { ...prog, id: "prog:3" },
      ],
    };
    renderBar({ root: three, locale: "en" });
    expect(plain(screen.getByTestId("status-format").textContent)).toBe(
      "MPEG-2 TS · 188 B · 3 programs",
    );
  });

  test("the tooltip of the file name also gives its size and its format", () => {
    covers("UI.STATUS.01");
    renderBar({ transport: new FakeTransport() });
    const tip = plain(screen.getByTestId("status-file").getAttribute("data-tip"));
    expect(tip).toContain(plain(screen.getByTestId("status-size").textContent));
    expect(tip).toContain(plain(screen.getByTestId("status-size").getAttribute("data-tip")));
    expect(tip).toContain(plain(screen.getByTestId("status-format").textContent));
    expect(tip).toContain("Heure d’arrivée");
  });

  test("file format tooltip says the arrival time is estimated", () => {
    covers("RPT.ARRIVAL.01");
    const { unmount } = renderBar({ root: null });
    expect(
      plain(screen.getByTestId("status-format").getAttribute("data-tip")),
    ).toContain("Heure d’arrivée : estimée d’après les PCR");
    unmount();
    // TS de 192 octets : l'horodatage n'est pas lu, l'arrivée y est estimée aussi (ce que rend le moteur).
    const session = syntheticReadySession(1);
    if (session.file === null) throw new Error("fichier absent");
    const tts: Session = {
      ...session,
      file: {
        ...session.file,
        root: {
          type: "transport_stream",
          packet_size: 192,
          arrival: "estimated",
        },
      },
    };
    renderBar({ session: tts, root: null, locale: "en" });
    expect(plain(screen.getByTestId("status-format").textContent)).toBe(
      "MPEG-2 TS · 192 B",
    );
    expect(
      plain(screen.getByTestId("status-format").getAttribute("data-tip")),
    ).toContain("Arrival time: estimated from the PCRs");
  });

  test("file format waits for the tree before counting programs", () => {
    renderBar({ root: null });
    expect(plain(screen.getByTestId("status-format").textContent)).toBe(
      "MPEG-2 TS · 188 o",
    );
  });

  test("an elementary stream shows its format alone", () => {
    const session = syntheticReadySession(1);
    if (session.file === null) throw new Error("fichier absent");
    const es: Session = {
      ...session,
      file: { ...session.file, root: { type: "raw_es", codec: "h264" } },
    };
    renderBar({
      session: es,
      root: {
        id: "file",
        kind: { type: "raw_es", codec: "h264", video: 0 },
        state: "ok",
        errors: 0,
        warnings: 0,
        children: [],
      },
    });
    expect(plain(screen.getByTestId("status-format").textContent)).toBe(
      "ES H.264",
    );
  });

  test("an mp4 file shows its form", () => {
    const session = syntheticReadySession(1);
    if (session.file === null) throw new Error("fichier absent");
    const of = (kind: "mp4" | "mov" | "fragmented" | "fragment"): Session => ({
      ...session,
      file: { ...session.file!, root: { type: "bmff", kind } },
    });
    const expected = [
      ["mp4", "fr", "MP4"],
      ["mov", "fr", "MOV"],
      ["fragmented", "fr", "fMP4"],
      ["fragment", "fr", "fMP4 · fragment seul"],
      ["fragment", "en", "fMP4 · lone fragment"],
    ] as const;
    for (const [kind, locale, text] of expected) {
      const { unmount } = renderBar({ session: of(kind), root: null, locale });
      expect(plain(screen.getByTestId("status-format").textContent)).toBe(text);
      expect(
        screen.getByTestId("status-format").getAttribute("data-tip"),
      ).not.toBeNull();
      unmount();
    }
  });

  test("the bar is complete in english", () => {
    const transport = new FakeTransport();
    renderBar({ transport, jobs: [indexJob(5, "running")], locale: "en" });
    expect(plain(screen.getByTestId("status-index-text").textContent)).toBe(
      "Indexing 40%",
    );
    expect(screen.getByRole("button", { name: "Cancel" })).toBeInTheDocument();
    expect(plain(screen.getByTestId("status-size").textContent)).toBe(
      "1.79 MB",
    );
    expect(plain(screen.getByTestId("connection").textContent)).toBe(
      "Engine connected",
    );
  });
});

/** Message du moteur au format du contrat. */
function message(id: string, params: MsgRef["params"]): MsgRef {
  return { id, params };
}

describe("encrypted mark", () => {
  const manifest = (encrypted: boolean): StructureNode => ({
    id: "manifest",
    kind: { type: "manifest", format: "hls", live: false, encrypted },
    state: "ok",
    errors: 0,
    warnings: 0,
    children: [],
  });

  test("a lock with its tooltip is shown for an encrypted manifest only", () => {
    covers("HLS.ENC.01");
    const { unmount } = renderBar({ root: manifest(true) });
    const mark = screen.getByTestId("status-encrypted");
    expect(mark).toHaveTextContent("Chiffré");
    expect(mark.getAttribute("data-tip")).toBe(
      "Contenu chiffré\u00a0: images indexées et navigables, jamais décodées",
    );
    unmount();
    renderBar({ root: manifest(false) });
    expect(screen.queryByTestId("status-encrypted")).toBeNull();
  });

  test("an mp4 or an fMP4 variant with an encrypted track has the mark, never without one", () => {
    for (const root of [syntheticMp4Tree({ encrypted: true }).root, syntheticCmafTree(true).root]) {
      const { unmount } = renderBar({ root });
      expect(screen.getByTestId("status-encrypted")).toHaveTextContent("Chiffré");
      unmount();
    }
    for (const root of [syntheticMp4Tree().root, syntheticCmafTree().root]) {
      const { unmount } = renderBar({ root });
      expect(screen.queryByTestId("status-encrypted")).toBeNull();
      unmount();
    }
  });
});

describe("DASH marks", () => {
  test("live_mark_in_root_and_status: type and Periods of the MPD, live and protected marks named", () => {
    covers("DASH.LIVE.01", "DASH.ENC.01");
    for (const [locale, format, live, prot] of [
      ["fr", "DASH · dynamic · 2 Period", "DIRECT", "Protégé"],
      ["en", "DASH · dynamic · 2 Periods", "LIVE", "Protected"],
    ] as const) {
      const { unmount } = renderBar({ root: syntheticDashTree({ protected: true }).root, locale });
      expect(plain(screen.getByTestId("status-format").textContent)).toBe(format);
      expect(screen.getByTestId("status-live-mark")).toHaveTextContent(live);
      expect(screen.getByTestId("status-live-mark").getAttribute("data-tip")).not.toBeNull();
      expect(screen.getByTestId("status-encrypted")).toHaveTextContent(prot);
      unmount();
    }
    renderBar({ root: syntheticDashTree({ live: false }).root });
    expect(plain(screen.getByTestId("status-format").textContent)).toBe("DASH · static · 2 Period");
    expect(screen.queryByTestId("status-live-mark")).toBeNull();
    expect(screen.queryByTestId("status-encrypted")).toBeNull();
  });

  test("a network source shows its host, never « 0 o »; an unknown size is left out", () => {
    covers("UI.STATUS.01", "DASH.OPEN.01");
    const of = (path: string, size: number): Session => {
      const s = syntheticReadySession(1);
      if (s.file === null) throw new Error("fichier absent");
      return { ...s, file: { ...s.file, path, name: "live.mpd", size } };
    };
    const url = "https://user:secret@cdn.example:8443/a/live.mpd?token=1";
    for (const [locale, tip, known] of [
      ["fr", "Hôte de la source réseau ; taille totale inconnue", "Hôte de la source réseau"],
      ["en", "Network source host; total size unknown", "Network source host"],
    ] as const) {
      const first = renderBar({ session: of(url, 0), root: syntheticDashTree().root, locale });
      const host = screen.getByTestId("status-host");
      expect(host).toHaveTextContent("cdn.example:8443");
      expect(host.textContent).not.toContain("secret");
      expect(plain(host.getAttribute("data-tip"))).toBe(`cdn.example:8443\n${tip}`);
      expect(host).toHaveAttribute("tabindex", "0");
      expect(screen.queryByTestId("status-size")).toBeNull();
      first.unmount();
      const second = renderBar({ session: of(url, 2_000_000), root: syntheticDashTree().root, locale });
      expect(plain(screen.getByTestId("status-host").getAttribute("data-tip"))).toBe(`cdn.example:8443\n${known}`);
      expect(screen.getByTestId("status-size")).toBeInTheDocument();
      second.unmount();
    }
    // MPD local sans Representation analysée : ni hôte, ni taille inventée.
    renderBar({ session: of("/home/demo/live.mpd", 0), root: syntheticDashTree().root });
    expect(screen.queryByTestId("status-host")).toBeNull();
    expect(screen.queryByTestId("status-size")).toBeNull();
  });

  test("an HLS manifest keeps its bar unchanged", () => {
    covers("HLS.ENC.01");
    renderBar({ root: syntheticOttTree([ottVariant(1)], { live: true, encrypted: true }).root });
    expect(screen.queryByTestId("status-live-mark")).toBeNull();
    expect(screen.getByTestId("status-encrypted")).toHaveTextContent("Chiffré");
  });
});

describe("lifecycle panel", () => {
  test("lifecycle messages name cleanup and search rebuild causes", () => {
    renderWithApp(<StatusBar />, {
      state: {
        connection: "up",
        lifecycle: [
          {
            seq: 1,
            severity: "warning",
            message: message("lifecycle-cleanup-refused", [
              ["count", { type: "uint", value: 2 }],
            ]),
          },
          {
            seq: 2,
            severity: "warning",
            message: message("lifecycle-cleanup-unreadable", [
              ["count", { type: "uint", value: 3 }],
            ]),
          },
          {
            seq: 3,
            severity: "warning",
            message: message("lifecycle-cleanup-failed", [
              ["count", { type: "uint", value: 4 }],
            ]),
          },
          {
            seq: 4,
            severity: "error",
            message: message("lifecycle-search-rebuild-failed", [
              ["cause", { type: "text", value: "store" }],
            ]),
          },
        ],
      },
    });
    const toggle = screen.getByRole("button", { name: "Journal (4)" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toggle);
    const panel = screen.getByTestId("lifecycle-panel");
    expect(toggle).toHaveAttribute("aria-controls", panel.id);
    expect(panel.id).not.toBe("");
    expect(panel).toHaveFocus();
    const items = within(panel)
      .getAllByTestId("lifecycle-item")
      .map((li) => plain(li.textContent));
    expect(items).toEqual([
      "La recherche dans le rapport n'a pas pu être reconstruite dans la langue choisie (erreur de la base) : elle reste dans l'ancienne langue (nouvel essai au prochain changement de langue).",
      "Fichiers du dossier de travail non supprimés : 4 (nouvel essai au prochain nettoyage).",
      "Dossiers ou fichiers de travail illisibles, non nettoyés : 3 (nouvel essai au prochain nettoyage).",
      "Dossiers ou fichiers de travail non nettoyés, accès refusé : 2 (nouvel essai au prochain nettoyage).",
    ]);
    expect(
      within(panel)
        .getAllByRole("img")
        .map((i) => i.getAttribute("aria-label")),
    ).toEqual(["Erreur", "Avertissement", "Avertissement", "Avertissement"]);
    // Échap ferme le journal et rend le focus à son bouton.
    fireEvent.keyDown(panel, { key: "Escape" });
    expect(screen.queryByTestId("lifecycle-panel")).toBeNull();
    expect(toggle).toHaveFocus();
  });

  test("an empty log says so and closes with its button", () => {
    renderWithApp(<StatusBar />, { state: { connection: "up" } });
    fireEvent.click(screen.getByRole("button", { name: "Journal (0)" }));
    expect(screen.getByText("Aucun message")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Fermer le journal" }));
    expect(screen.queryByTestId("lifecycle-panel")).toBeNull();
  });
});
