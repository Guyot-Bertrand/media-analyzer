import type { ApiError, FrameData, FrameRequest, MsgRef, NavTargets } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { whenPainted } from "../../store/painted";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import {
  syntheticGridFrameData,
  syntheticMireY,
  syntheticNormalized,
  syntheticPlanes,
} from "../../test/fixtures/syntheticFrames";
import { syntheticFrameItem } from "../../test/fixtures/syntheticNav";
import { syntheticReportRow } from "../../test/fixtures/syntheticReport";
import { renderWithApp } from "../../test/render";
import type { ContextEvents, FrameRenderer } from "../../video/gl";
import type { Planes, ViewOptions } from "../../video/pixels";
import { StatusBar } from "../StatusBar/StatusBar";
import { VideoView } from "./VideoView";

const VIEW = { width: 800, height: 450 };
const NBSP = " ";

/** Moteur de rendu simulé : garde les dessins demandés. */
class FakeRenderer implements FrameRenderer {
  readonly draws: { p: Planes; o: ViewOptions; target: { width: number; height: number } }[] = [];
  disposed = false;
  events: ContextEvents | null = null;
  /** Le prochain dessin lève. */
  failNext = false;
  draw(p: Planes, o: ViewOptions, target: { width: number; height: number }): void {
    if (this.failNext) {
      this.failNext = false;
      throw new Error("draw failed");
    }
    this.draws.push({ p, o, target });
  }
  dispose(): void {
    this.disposed = true;
  }
  get last(): { p: Planes; o: ViewOptions; target: { width: number; height: number } } | undefined {
    return this.draws.at(-1);
  }
}

/** Réponse simulée à une demande d'image : image, échec, ou attente (réglée par le test). */
type Respond = (r: FrameRequest) => Planes | ApiError | "hold";

/**
 * Moteur factice de la vue : `request_frame` rend un ticket et émet son événement `frame` après la
 * réponse (ou avant, `eventFirst`) ; `frame_pixels` rend les octets du ticket.
 */
function videoEngine(respond: Respond, o: { eventFirst?: boolean; frameData?: (decodeIdx: number) => FrameData } = {}) {
  const transport = new FakeTransport();
  const requests: FrameRequest[] = [];
  const bytes = new Map<number, ArrayBuffer>();
  const held = new Map<number, FrameRequest>();
  let next = 100;
  const emit = (ticket: number, out: Planes | ApiError): void => {
    if ("descriptor" in out) {
      bytes.set(ticket, out.bytes);
      transport.emit({
        type: "frame",
        session: 1,
        ticket,
        outcome: { type: "ready", descriptor: { ...out.descriptor, ticket } },
      });
    } else {
      transport.emit({ type: "frame", session: 1, ticket, outcome: { type: "failed", error: out } });
    }
  };
  transport.on("request_frame", (r) => {
    requests.push(r.request);
    const ticket = next++;
    const out = respond(r.request);
    if (out === "hold") {
      held.set(ticket, r.request);
    } else if (o.eventFirst === true) {
      emit(ticket, out);
    } else {
      // Événement après la réponse (microtâche suivante).
      void Promise.resolve().then(() => emit(ticket, out));
    }
    return { session: 1, value: ticket };
  });
  transport.onBytes((_m, req) => bytes.get((req as { ticket: number }).ticket) ?? null);
  transport.on("frame_data", (r) => ({
    type: "ready",
    session: 1,
    value: (o.frameData ?? ((d: number) => ({ ...syntheticGridFrameData(d), tiles: null, grids: [] })))(r.decode_idx),
  }));
  return {
    transport,
    requests,
    /** Règle la demande gardée la plus ancienne. */
    release(out: Planes | ApiError): void {
      const first = held.keys().next();
      if (first.done === true) throw new Error("aucune demande en attente");
      held.delete(first.value);
      emit(first.value, out);
    },
  };
}

/** Mire de la région demandée (image 1280 × 720 par défaut), rendue à la taille de sortie. */
function frameFor(r: FrameRequest, full = { width: 1280, height: 720 }): Planes {
  // Normalisée comme le moteur : région alignée sur le pair, sortie bornée à la région.
  const n = syntheticNormalized(r.region, r.out_width, r.out_height, full);
  return syntheticPlanes("planar10", n.out_width, n.out_height, {
    region: n.region,
    full,
    pres_idx: r.pres_idx,
    decode_idx: r.pres_idx,
  });
}

function renderVideo(engine: ReturnType<typeof videoEngine>, renderer: FakeRenderer, hidden?: { report: boolean }) {
  const create = (_c: HTMLCanvasElement, events: ContextEvents): FrameRenderer => {
    renderer.events = events;
    return renderer;
  };
  return renderWithApp(<VideoView createRenderer={create} />, {
    transport: engine.transport,
    ...(hidden === undefined ? {} : { prefs: { hidden: { structure: false, data: false, report: hidden.report } } }),
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
    },
  });
}

describe("video view", () => {
  beforeEach(() => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
      DOMRect.fromRect({ x: 0, y: 0, ...VIEW }),
    );
  });
  afterEach(() => vi.restoreAllMocks());

  test("first frame is requested at the view size then at the fitted size", async () => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
      DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 600 }),
    );
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    // Taille inconnue : la taille de la vue (800 × 600) ; puis l'image entière ajustée (1280 × 720 →
    // 800 × 450).
    await waitFor(() => expect(engine.requests).toHaveLength(2));
    expect(engine.requests[0]).toEqual({ video: SYNTHETIC_VIDEO, pres_idx: 0, region: null, out_width: 800, out_height: 600 });
    expect(engine.requests[1]).toEqual({ video: SYNTHETIC_VIDEO, pres_idx: 0, region: null, out_width: 800, out_height: 450 });
    await waitFor(() => expect(renderer.last?.target).toEqual({ width: 800, height: 450 }));
    expect(screen.getByTestId("video-canvas")).toBeVisible();
    expect(screen.getByTestId("video-mode")).toHaveTextContent("Logiciel");
  });

  test("one step sends one frame request", async () => {
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    const { store } = renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.last?.target).toEqual({ width: 800, height: 450 }));
    const before = engine.requests.length;
    act(() => store.getState().setCurrent(1));
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(1));
    expect(engine.requests.slice(before).map((r) => r.pres_idx)).toEqual([1]);
  });

  test("a frame awaited by a pending goto is released once painted", async () => {
    covers("PERF.OPEN.01");
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    const { store } = renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.last?.target).toEqual({ width: 800, height: 450 }));
    const done = vi.fn();
    whenPainted(store, { session: 1, video: SYNTHETIC_VIDEO, presIdx: 1 }, done);
    await act(async () => {
      await Promise.resolve();
    });
    // Vue montée : l'attente dure jusqu'à l'image peinte.
    expect(done).not.toHaveBeenCalled();
    act(() => store.getState().setCurrent(1));
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(1));
    await waitFor(() => expect(done).toHaveBeenCalledTimes(1));
  });

  test("a new stage size sends its own frame request", async () => {
    // Ce qui triplait les demandes dans la fenêtre : la scène changeait de taille à chaque pas.
    const resized: (() => void)[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: () => void) {
          resized.push(cb);
        }
        observe(): void {}
        unobserve(): void {}
        disconnect(): void {}
      },
    );
    try {
      const engine = videoEngine((r) => frameFor(r));
      const renderer = new FakeRenderer();
      renderVideo(engine, renderer);
      await waitFor(() => expect(renderer.last?.target).toEqual({ width: 800, height: 450 }));
      const before = engine.requests.length;
      // Observateur rappelé sans changement de taille : aucune demande.
      act(() => resized.forEach((f) => f()));
      expect(engine.requests).toHaveLength(before);
      vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 400 }));
      act(() => resized.forEach((f) => f()));
      await waitFor(() => expect(renderer.last?.target.height).toBe(400));
      expect(engine.requests.slice(before)).toHaveLength(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  test("gpu fallback switches to software keeps the frame and adds a message", async () => {
    covers("PERF.HW.01");
    // Images rendues par le décodeur matériel, jusqu'au repli.
    const engine = videoEngine((r) => {
      const p = frameFor(r);
      return { ...p, descriptor: { ...p.descriptor, mode: "hardware" } };
    });
    const renderer = new FakeRenderer();
    const create = (_c: HTMLCanvasElement, events: ContextEvents): FrameRenderer => {
      renderer.events = events;
      return renderer;
    };
    renderWithApp(
      <>
        <VideoView createRenderer={create} />
        <StatusBar />
      </>,
      {
        transport: engine.transport,
        state: {
          connection: "up",
          sessionId: 1,
          session: syntheticReadySession(1),
          selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
          current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
        },
      },
    );
    const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
    await waitFor(() => expect(renderer.last?.target).toEqual({ width: 800, height: 450 }));
    act(() => engine.transport.emit({ type: "decode_mode", session: 1, video: SYNTHETIC_VIDEO, mode: "hardware" }));
    expect(plain(screen.getByTestId("status-decode").textContent)).toBe("Décodage : matériel");
    expect(screen.getByTestId("video-mode")).toHaveTextContent("GPU");
    const draws = renderer.draws.length;
    const requests = engine.requests.length;

    // Erreur GPU en cours de navigation : avis de repli, puis mode logiciel.
    const reason: MsgRef = { id: "decode-fallback", params: [["detail", { type: "text", value: "VA-API" }]] };
    act(() => {
      engine.transport.emit({
        type: "decode",
        session: 1,
        video: SYNTHETIC_VIDEO,
        notice: { type: "fell_back_to_software", pres_idx: 0, reason },
      });
      engine.transport.emit({ type: "decode_mode", session: 1, video: SYNTHETIC_VIDEO, mode: "software" });
    });
    expect(plain(screen.getByTestId("status-decode").textContent)).toBe("Décodage : logiciel");
    expect(screen.getByTestId("video-mode")).toHaveTextContent("Logiciel");
    // L'image demandée reste affichée : ni nouvelle demande, ni état de chargement, ni effacement.
    expect(engine.requests).toHaveLength(requests);
    expect(renderer.draws.length).toBeGreaterThanOrEqual(draws);
    expect(renderer.last?.p.descriptor.pres_idx).toBe(0);
    expect(screen.getByTestId("video-canvas")).toBeVisible();
    expect(screen.queryByRole("status", { name: /chargement/i })).toBeNull();
    // Le repli est annoncé et ajouté au journal.
    const text = "Image 0 : Décodage matériel en échec : passage au décodage logiciel (VA-API).";
    expect(plain(screen.getByTestId("status-live").textContent)).toBe(
      "Décodage matériel en échec : passage au décodage logiciel (VA-API).",
    );
    fireEvent.click(screen.getByRole("button", { name: "Journal (1)" }));
    expect(screen.getAllByTestId("lifecycle-item").map((li) => plain(li.textContent))).toEqual([text]);
  });

  test("zoom offers fit 50 100 200 400", async () => {
    covers("IMG.ZOOM.01");
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    const presets = within(screen.getByTestId("video-zoom-presets")).getAllByRole("button");
    expect(presets.map((b) => b.textContent)).toEqual(["Ajusté", `50${NBSP}%`, `100${NBSP}%`, `200${NBSP}%`, `400${NBSP}%`]);
    const select = screen.getByRole("combobox", { name: "Niveau de zoom" });
    expect(within(select).getAllByRole("option").map((o) => (o as HTMLOptionElement).value)).toEqual([
      "fit",
      "50",
      "100",
      "200",
      "400",
    ]);
    await waitFor(() => expect(renderer.draws.length).toBeGreaterThan(0));
    expect(select).toHaveDisplayValue(`Ajusté · 63${NBSP}%`);
    // 400 % : la région visible (200 × 113 px source autour du centre), alignée sur le pair comme
    // le moteur l'aligne (rangées [303, 417) ⇒ [302, 418)), à sa taille native, dessinée ×4.
    fireEvent.click(presets[4] as HTMLElement);
    expect(presets[4]).toHaveAttribute("aria-pressed", "true");
    await waitFor(() =>
      expect(engine.requests.at(-1)).toEqual({
        video: SYNTHETIC_VIDEO,
        pres_idx: 0,
        region: { x: 540, y: 302, width: 200, height: 116 },
        out_width: 200,
        out_height: 116,
      }),
    );
    await waitFor(() => expect(renderer.last?.target).toEqual({ width: 800, height: 464 }));
    // Double-clic : retour à l'ajustement.
    fireEvent.doubleClick(screen.getByTestId("video-stage"));
    expect(presets[0]).toHaveAttribute("aria-pressed", "true");
  });

  test("future overlays are visible disabled with their tooltip", () => {
    covers("IMG.OVL.01");
    const engine = videoEngine((r) => frameFor(r));
    renderVideo(engine, new FakeRenderer());
    const group = screen.getByRole("group", { name: "Surimpressions" });
    const buttons = within(group).getAllByRole("button");
    expect(buttons.map((b) => b.textContent)).toEqual(["Type de blocbientôt", "QPbientôt", "Vecteursbientôt"]);
    for (const b of buttons) {
      expect(b).toBeVisible();
      expect(b).toHaveAttribute("aria-disabled", "true");
      expect(b.getAttribute("data-tip")).toMatch(/avec les décodeurs instrumentés$/);
    }
    // Survol : l'infobulle s'affiche.
    fireEvent.mouseEnter(buttons[1] as HTMLElement);
    expect(screen.getByRole("tooltip")).toHaveTextContent("Carte des QP par bloc — avec les décodeurs instrumentés");
  });

  test("loading keeps the previous image and undecodable offers the next i frame", async () => {
    covers("IMG.STATE.01");
    let hold = false;
    const engine = videoEngine((r) => (hold ? "hold" : frameFor(r)));
    const nav: NavTargets = {
      video: SYNTHETIC_VIDEO,
      pres_idx: 1,
      mode: "all",
      first: { type: "frame", pres_idx: 0 },
      prev_intra: { type: "frame", pres_idx: 0 },
      prev: { type: "frame", pres_idx: 0 },
      next: { type: "frame", pres_idx: 2 },
      next_intra: { type: "frame", pres_idx: 8 },
      last: { type: "frame", pres_idx: 24 },
    };
    engine.transport.on("nav_targets", (r) => ({ session: r.session, value: { ...nav, pres_idx: r.pres_idx } }));
    const renderer = new FakeRenderer();
    const { store } = renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(0));
    const drawsBefore = renderer.draws.length;
    // Image 1 demandée, réponse en attente : l'image 0 reste affichée, indicateur discret, visible
    // dès le rendu du changement (avant même l'envoi de la demande).
    hold = true;
    act(() => store.getState().setCurrent(1));
    expect(screen.getByTestId("video-pending")).toBeVisible();
    await waitFor(() => expect(engine.requests.at(-1)?.pres_idx).toBe(1));
    expect(screen.getByTestId("video-canvas")).toBeVisible();
    expect(screen.getByTestId("video-pending")).toHaveTextContent("Décodage de l’image 1…");
    expect(renderer.draws.slice(drawsBefore).every((d) => d.p.descriptor.pres_idx === 0)).toBe(true);
    // Image 1 non décodable : message, et bouton vers l'image I suivante (8).
    act(() => engine.release({ type: "not_decodable", reason: "before_first_rap" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Image non décodable : 1");
    expect(alert).toHaveTextContent("elle précède le premier point d’accès aléatoire");
    expect(screen.getByTestId("video-canvas")).not.toBeVisible();
    const next = within(alert).getByRole("button", { name: "Aller à l’image I suivante" });
    await waitFor(() => expect(next).not.toHaveAttribute("aria-disabled"));
    hold = false;
    fireEvent.click(next);
    expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 8 });
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(8));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("video-canvas")).toBeVisible();
  });

  for (const withMessage of [true, false]) {
    test(`an undecodable frame ${withMessage ? "links to its message in the report" : "without message has no report link"}`, async () => {
      let hold = false;
      const engine = videoEngine((r) => (hold ? "hold" : frameFor(r)));
      engine.transport
        .on("nav_targets", () => ({ type: "internal", message: { id: "err-internal-x", params: [] } }))
        .on("frames_window", (r) => ({
          type: "ready",
          session: r.session,
          value: { video: r.video, mode: "all", published: 25, items: [syntheticFrameItem(r.pres_idx ?? 0, { decode_idx: 7 })] },
        }))
        .on("report_of_frame", (r) => ({
          type: "ready",
          session: r.session,
          value: {
            video: r.video,
            decode_idx: r.decode_idx,
            more: false,
            rows: withMessage
              ? [
                  syntheticReportRow(40, { severity: "info", family: "video" }),
                  syntheticReportRow(42, { severity: "error", family: "decode", description: { id: "dec-corrupt", params: [] } }),
                ]
              : [],
          },
        }));
      const renderer = new FakeRenderer();
      const { store } = renderVideo(engine, renderer, { report: true });
      await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(0));
      // Image décodée : ni rang ni messages lus par la vue.
      act(() => store.getState().setCurrent(2));
      await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(2));
      expect(engine.transport.calls.filter((c) => c.method === "report_of_frame" || c.method === "frames_window")).toEqual([]);
      hold = true;
      act(() => store.getState().setCurrent(1));
      await waitFor(() => expect(engine.requests.at(-1)?.pres_idx).toBe(1));
      act(() => engine.release({ type: "not_decodable", reason: "before_first_rap" }));
      const alert = await screen.findByRole("alert");
      await waitFor(() => expect(engine.transport.calls.some((c) => c.method === "report_of_frame")).toBe(true));
      const ofFrame = engine.transport.calls.find((c) => c.method === "report_of_frame")?.request as { decode_idx: number };
      expect(ofFrame.decode_idx).toBe(7);
      if (!withMessage) {
        await act(async () => Promise.resolve());
        expect(within(alert).queryByRole("button", { name: "Voir dans le rapport" })).toBeNull();
        return;
      }
      const link = await within(alert).findByRole("button", { name: "Voir dans le rapport" });
      fireEvent.click(link);
      // Message le plus grave de l'image, rapport replié rouvert.
      expect(store.getState().reportReveal).toMatchObject({ session: 1, seq: 42, id: "dec-corrupt", pid: 0x0101 });
      expect(store.getState().prefs.hidden?.report).toBe(false);
    });
  }

  test("video_view_shows_the_detail", async () => {
    covers("LOST.UI.01");
    let hold = false;
    const engine = videoEngine((r) => (hold ? "hold" : frameFor(r)));
    engine.transport
      .on("nav_targets", () => ({ type: "internal", message: { id: "err-internal-x", params: [] } }))
      .on("frames_window", (r) => ({
        type: "ready",
        session: r.session,
        value: {
          video: r.video,
          mode: "all",
          published: 25,
          items: [
            syntheticFrameItem(r.pres_idx ?? 0, {
              picture: "UNKNOWN",
              damaged: true,
              decodable: false,
              size: 412,
              pts: null,
              pts_estimated: true,
              pts_unknown: true,
              lost: { why: "pes_start", count: { type: "one" }, packets_min: 3 },
            }),
          ],
        },
      }))
      .on("report_of_frame", (r) => ({
        type: "ready",
        session: r.session,
        value: { video: r.video, decode_idx: r.decode_idx, more: false, rows: [syntheticReportRow(42, { severity: "error" })] },
      }));
    const renderer = new FakeRenderer();
    const { store } = renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(0));
    hold = true;
    act(() => store.getState().setCurrent(1));
    await waitFor(() => expect(engine.requests.at(-1)?.pres_idx).toBe(1));
    act(() => engine.release({ type: "not_decodable", reason: "start_lost" }));
    const title = await screen.findByText("Début perdu");
    const alert = title.closest<HTMLElement>('[role="alert"]');
    if (alert === null) throw new Error("état sans alerte");
    const body = (alert.querySelector(".empty-state-body")?.textContent ?? "").replace(/[\u00a0\u202f]/g, " ");
    expect(body.split("\n").slice(1)).toEqual(["412 octets reçus", "Position : 19 364 o · Paquet n° 103", "Au moins 3 paquets perdus", "PTS inconnu"]);
    expect(body).toContain("Le premier paquet de cette image manque");
    // Mêmes actions que pour une image non décodable.
    expect(within(alert).getByRole("button", { name: "Aller à l’image I suivante" })).toBeInTheDocument();
    expect(await within(alert).findByRole("button", { name: "Voir dans le rapport" })).toBeInTheDocument();
  });

  test("a start before the PMT is titled not read, not lost", async () => {
    covers("LOST.UI.01");
    const engine = videoEngine(() => "hold");
    engine.transport.on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        video: r.video,
        mode: "all",
        published: 25,
        items: [
          syntheticFrameItem(r.pres_idx ?? 0, {
            picture: "UNKNOWN",
            damaged: true,
            decodable: false,
            lost: { why: "before_pmt", count: { type: "one" } },
          }),
        ],
      },
    }));
    renderVideo(engine, new FakeRenderer());
    await waitFor(() => expect(engine.requests.at(-1)?.pres_idx).toBe(0));
    act(() => engine.release({ type: "not_decodable", reason: "start_lost" }));
    expect(await screen.findByText("Début non lu")).toBeInTheDocument();
    expect(screen.queryByText("Début perdu")).toBeNull();
  });

  test("a decoded picture of unknown type shows a question mark", async () => {
    covers("LOST.UI.01");
    const engine = videoEngine((r) => frameFor(r), {
      frameData: (d) => {
        const f = { ...syntheticGridFrameData(d), tiles: null, grids: [] };
        return { ...f, entry: { ...f.entry, picture: "UNKNOWN" } };
      },
    });
    renderVideo(engine, new FakeRenderer());
    const badge = await within(await screen.findByTestId("video-info")).findByText("?");
    expect(badge.getAttribute("data-tip")).toContain("Type d'image inconnu");
    expect(screen.queryByText("UNKNOWN")).toBeNull();
  });

  test("a failed read of the frame messages is said with retry, never shown as no message", async () => {
    let hold = false;
    let fail = true;
    const engine = videoEngine((r) => (hold ? "hold" : frameFor(r)));
    engine.transport
      .on("nav_targets", () => ({ type: "internal", message: { id: "err-internal-x", params: [] } }))
      .on("frames_window", (r) => ({
        type: "ready",
        session: r.session,
        value: { video: r.video, mode: "all", published: 25, items: [syntheticFrameItem(r.pres_idx ?? 0, { decode_idx: 7 })] },
      }))
      .on("report_of_frame", (r) =>
        fail
          ? { type: "internal", message: { id: "err-internal-x", params: [] } }
          : { type: "ready", session: r.session, value: { video: r.video, decode_idx: r.decode_idx, more: false, rows: [syntheticReportRow(42)] } },
      );
    const renderer = new FakeRenderer();
    const { store } = renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(0));
    hold = true;
    act(() => store.getState().setCurrent(1));
    await waitFor(() => expect(engine.requests.at(-1)?.pres_idx).toBe(1));
    act(() => engine.release({ type: "not_decodable", reason: "before_first_rap" }));
    const alert = await screen.findByRole("alert");
    const failed = await within(alert).findByTestId("video-bad-report-failed");
    expect(failed).toHaveTextContent("Messages de l’image illisibles");
    expect(within(alert).queryByRole("button", { name: "Voir dans le rapport" })).toBeNull();
    fail = false;
    fireEvent.click(within(alert).getByRole("button", { name: "Réessayer" }));
    await within(alert).findByRole("button", { name: "Voir dans le rapport" });
    expect(within(alert).queryByTestId("video-bad-report-failed")).toBeNull();
  });

  test("an engine refusal of the next i frame is shown as unknown and never logged", async () => {
    let hold = false;
    const engine = videoEngine((r) => (hold ? "hold" : frameFor(r)));
    engine.transport.on("nav_targets", () => ({ type: "internal", message: { id: "err-internal-x", params: [] } }));
    const errors = vi.spyOn(console, "error");
    const renderer = new FakeRenderer();
    const { store } = renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(0));
    hold = true;
    act(() => store.getState().setCurrent(1));
    await waitFor(() => expect(engine.requests.at(-1)?.pres_idx).toBe(1));
    act(() => engine.release({ type: "not_decodable", reason: "before_first_rap" }));
    const alert = await screen.findByRole("alert");
    await waitFor(() => expect(engine.transport.calls.some((c) => c.method === "nav_targets")).toBe(true));
    const next = within(alert).getByRole("button", { name: "Aller à l’image I suivante" });
    await waitFor(() => expect(next).toHaveAttribute("aria-disabled", "true"));
    expect(errors).not.toHaveBeenCalled();
  });

  test("truncated file keeps the previous image and shows a plain message", async () => {
    let fail = false;
    const engine = videoEngine((r) => (fail ? { type: "io", kind: "truncated" } : frameFor(r)));
    const renderer = new FakeRenderer();
    const { store } = renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(0));
    fail = true;
    act(() => store.getState().setCurrent(5));
    const message = await screen.findByTestId("video-message");
    expect(message).toHaveAttribute("role", "alert");
    expect(message).toHaveTextContent("Le fichier a été tronqué pendant la lecture.");
    expect(message.textContent ?? "").not.toMatch(/truncated|Error|errno|os error/);
    expect(screen.getByTestId("video-canvas")).toBeVisible();
    expect(renderer.last?.p.descriptor.pres_idx).toBe(0);
    // Réessayer : nouvelle demande de l'image 5.
    fail = false;
    fireEvent.click(within(message).getByRole("button", { name: "Réessayer" }));
    await waitFor(() => expect(renderer.last?.p.descriptor.pres_idx).toBe(5));
    expect(screen.queryByTestId("video-message")).toBeNull();
  });

  test("frame event before the request_frame reply still draws", async () => {
    const engine = videoEngine((r) => frameFor(r), { eventFirst: true });
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.last?.target).toEqual({ width: 800, height: 450 }));
    expect(renderer.last?.p.descriptor.pres_idx).toBe(0);
  });

  test("grid shows four slices and eight tiles with adjustable opacity", async () => {
    covers("IMG.GRID.01");
    const full = { width: 512, height: 256 };
    const engine = videoEngine((r) => frameFor(r, full), { frameData: syntheticGridFrameData });
    renderVideo(engine, new FakeRenderer());
    const overlay = await screen.findByTestId("video-grids");
    await waitFor(() => expect(overlay.querySelectorAll(".video-grid-label-tile")).toHaveLength(8));
    const labels = (cls: string): string[] =>
      [...overlay.querySelectorAll(cls)].map((l) => l.textContent ?? "");
    expect(labels(".video-grid-label-slice")).toEqual(["S0", "S1", "S2", "S3"]);
    expect(labels(".video-grid-label-tile")).toEqual(["T0", "T1", "T2", "T3", "T4", "T5", "T6", "T7"]);
    // Frontières aux positions des en-têtes : tranches à chaque ligne de CTB (64 px), tiles tous
    // les 128 px.
    expect(overlay.querySelector(".video-grid-slices")?.getAttribute("d")).toContain("M0 64h64");
    expect(overlay.querySelector(".video-grid-tiles")?.getAttribute("d")).toBe("M128 0V256M256 0V256M384 0V256M0 128H512");
    // Image 512 × 256 ajustée à 800 × 450 : ×1,5625 ; T1 à droite de sa tile (x 256 px source).
    expect((overlay.querySelectorAll(".video-grid-label-tile")[1] as HTMLElement).style.right).toBe(`${800 - 400 + 4}px`);
    // Transparence : 70 % par défaut, de 0 à 100 %.
    expect(overlay.style.opacity).toBe("0.7");
    const slider = screen.getByRole("slider", { name: "Transparence" });
    fireEvent.change(slider, { target: { value: "0" } });
    expect(overlay.style.opacity).toBe("0");
    fireEvent.change(slider, { target: { value: "100" } });
    expect(overlay.style.opacity).toBe("1");
    expect(document.querySelector(".video-alpha-value")?.textContent).toBe(`100${NBSP}%`);
    // Bascules : sans tranches, les tiles restent.
    fireEvent.click(screen.getByRole("button", { name: "Slices" }));
    expect(screen.getByTestId("video-grids").querySelectorAll(".video-grid-label-slice")).toHaveLength(0);
    expect(screen.getByTestId("video-grids").querySelectorAll(".video-grid-label-tile")).toHaveLength(8);
  });

  test("hover shows the position, the yuv values and the block under the pointer", async () => {
    covers("IMG.PIX.01");
    const full = { width: 512, height: 256 };
    const engine = videoEngine((r) => frameFor(r, full), { frameData: syntheticGridFrameData });
    renderVideo(engine, new FakeRenderer());
    await screen.findByTestId("video-grids");
    await waitFor(() => expect(screen.getByTestId("video-grids").querySelectorAll(".video-grid-label-tile")).toHaveLength(8));
    // Image ajustée ×1,5625, centrée verticalement : (0, 25) à (800, 425).
    const stage = screen.getByTestId("video-stage");
    fireEvent.pointerMove(stage, { clientX: 1, clientY: 26 });
    expect(screen.getByTestId("video-cursor")).toHaveTextContent("x 0 y 0");
    expect(screen.getByTestId("video-values")).toHaveTextContent(`Y ${syntheticMireY(0, 0)} U`);
    expect(screen.getByTestId("video-where")).toHaveTextContent("CTB 0,0 · slice 0 · tile 0");
    // Pixel (300, 200) : CTB (4, 3), tranche 3, tile 6.
    fireEvent.pointerMove(stage, { clientX: 300 * 1.5625 + 0.5, clientY: 25 + 200 * 1.5625 + 0.5 });
    expect(screen.getByTestId("video-cursor")).toHaveTextContent("x 300 y 200");
    expect(screen.getByTestId("video-where")).toHaveTextContent("CTB 4,3 · slice 3 · tile 6");
    fireEvent.pointerLeave(stage);
    expect(screen.getByTestId("video-cursor")).toHaveTextContent("x – y –");
  });

  test("components y u v toggle the rendered planes", async () => {
    covers("IMG.YUV.01");
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.draws.length).toBeGreaterThan(0));
    fireEvent.click(screen.getByRole("button", { name: "U" }));
    fireEvent.keyDown(document.body, { key: "V", code: "KeyV", shiftKey: true });
    expect(renderer.last?.o.show).toEqual({ y: true, u: false, v: false });
    expect(screen.getByRole("button", { name: "U" })).toHaveAttribute("aria-pressed", "false");
  });

  test("an unavailable webgl2 is explained in the view", () => {
    const engine = videoEngine((r) => frameFor(r));
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    renderWithApp(
      <VideoView
        createRenderer={() => {
          throw new Error("no webgl2");
        }}
      />,
      { transport: engine.transport, state: { sessionId: 1, session: syntheticReadySession(1), current: { video: SYNTHETIC_VIDEO, presIdx: 0 } } },
    );
    expect(screen.getByRole("alert")).toHaveTextContent("demande WebGL2");
    expect(error).toHaveBeenCalledWith("video renderer unavailable", expect.any(Error));
  });

  test("values under the pointer are hidden while the engine reduces the picture", async () => {
    // Image 1280 × 720 ajustée à 800 × 450 : la sortie réduite (moyennes) diffère de la source.
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    await waitFor(() => expect(screen.getByTestId("video-canvas")).toBeVisible());
    const stage = screen.getByTestId("video-stage");
    fireEvent.pointerMove(stage, { clientX: 1, clientY: 1 });
    expect(screen.getByTestId("video-cursor")).toHaveTextContent("x 1 y 1");
    const values = screen.getByTestId("video-values");
    expect(values).toHaveTextContent("Y – U – V –");
    expect(values.getAttribute("data-tip")).toMatch(/zoomer à 100.% ou plus/);
    // 400 % : région native, valeurs exactes du pixel source.
    fireEvent.change(screen.getByRole("combobox", { name: "Niveau de zoom" }), { target: { value: "400" } });
    await waitFor(() => expect(renderer.last?.p.descriptor.out_width).toBe(200));
    fireEvent.pointerMove(stage, { clientX: 1, clientY: 1 });
    // Région rendue (dès la rangée 302) tracée à y = -7 : le point (1, 1) tombe sur la 3e ligne.
    expect(screen.getByTestId("video-cursor")).toHaveTextContent("x 540 y 304");
    expect(screen.getByTestId("video-values")).toHaveTextContent(`Y ${syntheticMireY(0, 2)} U`);
    expect(screen.getByTestId("video-values").getAttribute("data-tip")).toMatch(/10 bits/);
  });

  test("a cancelled current request offers a retry instead of loading forever", async () => {
    let cancel = true;
    const engine = videoEngine((r) => (cancel ? { type: "cancelled" } : frameFor(r)));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    const alert = await screen.findByRole("alert");
    expect(screen.queryByRole("status")).toBeNull();
    cancel = false;
    fireEvent.click(within(alert).getByRole("button", { name: "Réessayer" }));
    await waitFor(() => expect(renderer.draws.length).toBeGreaterThan(0));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  test("a lost webgl context is explained and the picture redrawn once restored", async () => {
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.draws.length).toBeGreaterThan(0));
    act(() => renderer.events?.lost());
    expect(screen.getByRole("alert")).toHaveTextContent("Affichage graphique interrompu");
    expect(screen.getByTestId("video-canvas")).not.toBeVisible();
    const before = renderer.draws.length;
    act(() => renderer.events?.restored());
    expect(screen.queryByRole("alert")).toBeNull();
    expect(renderer.draws.length).toBeGreaterThan(before);
    expect(screen.getByTestId("video-canvas")).toBeVisible();
  });

  test("a failed draw is reported in the view", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    await waitFor(() => expect(renderer.draws.length).toBeGreaterThan(0));
    renderer.failNext = true;
    fireEvent.click(screen.getByRole("button", { name: "Y" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("L’image n’a pas pu être dessinée.");
    expect(error).toHaveBeenCalledWith("video draw failed", expect.any(Error));
    // Dessin suivant réussi : le message disparaît.
    fireEvent.click(screen.getByRole("button", { name: "Y" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });

  test("at 100 percent an odd visible span is aligned like the engine and values stay exact", async () => {
    // 1280 × 720 à 100 % dans 800 × 450 : rangées visibles [135, 585), bornes impaires que le moteur
    // aligne en [134, 586) ; la sortie demandée doit être la région alignée (452 rangées).
    const engine = videoEngine((r) => frameFor(r));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    await waitFor(() => expect(screen.getByTestId("video-canvas")).toBeVisible());
    fireEvent.change(screen.getByRole("combobox", { name: "Niveau de zoom" }), { target: { value: "100" } });
    await waitFor(() => expect(renderer.last?.p.descriptor.region.height).toBe(452));
    const d = renderer.last?.p.descriptor;
    expect(d?.region).toEqual({ x: 240, y: 134, width: 800, height: 452 });
    expect(d?.out_height).toBe(452);
    fireEvent.pointerMove(screen.getByTestId("video-stage"), { clientX: 10, clientY: 10 });
    const values = screen.getByTestId("video-values");
    expect(values).not.toHaveTextContent("Y –");
    expect(values.getAttribute("data-tip")).toMatch(/10 bits/);
  });

  test("released pixels of the current request offer a retry", async () => {
    let drop = true;
    const engine = videoEngine((r) => frameFor(r));
    // 204 : pixels libérés par le moteur avant leur lecture.
    engine.transport.onBytes(() => (drop ? null : frameFor({ video: 0, pres_idx: 0, region: null, out_width: 800, out_height: 450 }).bytes));
    const renderer = new FakeRenderer();
    renderVideo(engine, renderer);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Opération annulée.");
    expect(screen.queryByRole("status")).toBeNull();
    drop = false;
    fireEvent.click(within(alert).getByRole("button", { name: "Réessayer" }));
    await waitFor(() => expect(renderer.draws.length).toBeGreaterThan(0));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
