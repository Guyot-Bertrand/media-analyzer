// Arbre d'un MPD (UI.DASH.TREE.01, maquette StructureTree `source="dash"`) : libellés, Period
// repliées, cadenas, direct, actions sur les Representations.
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { Structure } from "@contract";
import { covers } from "../../test/covers";
import { contrast, themeTokens } from "../../test/contrast";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { dashNode, syntheticDashTree } from "../../test/fixtures/syntheticDash";
import { mp4Track, ottVariant, syntheticOttTree } from "../../test/fixtures/syntheticTree";
import { installPanelGeometry } from "../../test/panelGeometry";
import { renderWithApp } from "../../test/render";
import { AppShell } from "../AppShell/AppShell";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { SettingsFlowProvider } from "../SettingsDialog/settingsFlow";
import { StructureTree } from "./StructureTree";
import { useStructure } from "./useStructure";

vi.mock("../../video/gl", () => import("../../test/fakeGl"));

function Harness(): JSX.Element {
  return <StructureTree query={useStructure()} />;
}

const READY = { connection: "up" as const, sessionId: 1, session: syntheticReadySession(1) };
const serve = (tree: Structure | (() => Structure)): FakeTransport =>
  new FakeTransport()
    .on("structure", (r) => ({ type: "ready", session: r.session, value: typeof tree === "function" ? tree() : tree }))
    .on("select_video", (r) => ({ session: r.session, value: null }));

/** Moteur dont chaque demande ouvre une session (2, 3…) qui analyse ce qui est demandé ; états émis par le test. */
function dashSessions() {
  type Target = { variant?: number | null; rendition?: number };
  const which = new Map<number, Target>();
  const ready = new Set<number>();
  let next = 2;
  let refused = false;
  const ask = (target: Target): number => {
    if (refused) return { type: "invalid_request", field: "variant" } as never;
    which.set(next, target);
    return next++;
  };
  const transport = new FakeTransport()
    .on("structure", (r) => {
      const w = ready.has(r.session) ? which.get(r.session) : undefined;
      return { type: "ready", session: r.session, value: syntheticDashTree({ analyzed: w?.variant ?? null, audioAnalyzed: w?.rendition === 0 }) };
    })
    .on("session", (() => syntheticReadySession(next - 1)))
    .on("analyze_variant", (r) => ask({ variant: r.variant }))
    .on("analyze_rendition", (r) => ask({ rendition: r.rendition }))
    .on("select_video", (r) => ({ session: r.session, value: null }));
  return {
    transport,
    refuse: () => {
      refused = true;
    },
    emit: (session: number, state: "opening" | "ready") =>
      act(async () => {
        if (state === "ready") ready.add(session);
        transport.emit({ type: "session", session, state, error: null });
        await Promise.resolve();
      }),
  };
}

const rows = (): HTMLElement[] => screen.getAllByTestId("tree-row");
const ids = (): (string | undefined)[] => rows().map((r) => r.dataset["node"]);
const row = (node: string): HTMLElement => {
  const r = rows().find((el) => el.dataset["node"] === node);
  if (r === undefined) throw new Error(`ligne ${node} absente`);
  return r;
};
const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
const label = (node: string): string => plain(within(row(node)).getByTestId("tree-label").textContent);
const info = (node: string): string => plain(within(row(node)).getByTestId("tree-info").textContent);
const loaded = (): Promise<void> => waitFor(() => expect(row("manifest")).toBeInTheDocument());

let restoreGeometry: () => void = () => undefined;
beforeEach(() => {
  restoreGeometry = installPanelGeometry();
});
afterEach(() => restoreGeometry());
afterEach(() => document.documentElement.removeAttribute("data-theme"));

describe("DASH tree", () => {
  test("dash_tree_labels: the mockup's labels, FR and EN, dark and light", async () => {
    covers("UI.DASH.TREE.01");
    const expected = {
      fr: {
        manifest: ["DASH · exemple.ts", 'type="dynamic" · 2 Period'],
        "period:0": ["Period[0] · p0", "start PT0S · durée PT5M48S"],
        "aset:0:0": ["AdaptationSet[0] · vidéo", "avc1 · SegmentTemplate + SegmentTimeline"],
        "variant:0": ["v1080 · 6 Mb/s", "1920 × 1080 · 58 segments calculés dans la fenêtre"],
        "variant:2": ["v540 · 1,5 Mb/s", "960 × 540 · 58 segments calculés dans la fenêtre"],
        "aset:0:1": ["AdaptationSet[1] · audio", "mp4a.40.2 · fra · SegmentTemplate"],
        "aset:0:2": ["AdaptationSet[2] · texte", "stpp · fra · SegmentList"],
        "rep:0:2:0": ["st-fra · 8 kb/s", "stpp"],
        "events:0:0": ["EventStream · SCTE-35", "urn:scte:scte35:2014:xml+bin · 2 Event"],
        "period:1": ["Period[1] · p1", "start PT5M48S · replié"],
      },
      en: {
        manifest: ["DASH · exemple.ts", 'type="dynamic" · 2 Periods'],
        "period:0": ["Period[0] · p0", "start PT0S · duration PT5M48S"],
        "aset:0:0": ["AdaptationSet[0] · video", "avc1 · SegmentTemplate + SegmentTimeline"],
        "variant:0": ["v1080 · 6 Mb/s", "1920 × 1080 · 58 computed segments in the window"],
        "variant:2": ["v540 · 1.5 Mb/s", "960 × 540 · 58 computed segments in the window"],
        "aset:0:1": ["AdaptationSet[1] · audio", "mp4a.40.2 · fra · SegmentTemplate"],
        "aset:0:2": ["AdaptationSet[2] · text", "stpp · fra · SegmentList"],
        "rep:0:2:0": ["st-fra · 8 kb/s", "stpp"],
        "events:0:0": ["EventStream · SCTE-35", "urn:scte:scte35:2014:xml+bin · 2 Events"],
        "period:1": ["Period[1] · p1", "start PT5M48S · folded"],
      },
    };
    const footer = {
      fr: "2 Period · 4 AdaptationSet · 7 Representation",
      en: "2 Periods · 4 AdaptationSets · 7 Representations",
    };
    const name = READY.session.file?.name ?? "";
    for (const locale of ["fr", "en"] as const) {
      for (const theme of ["dark", "light"] as const) {
        document.documentElement.setAttribute("data-theme", theme);
        const { unmount } = renderWithApp(<Harness />, { transport: serve(syntheticDashTree()), state: READY, locale });
        await loaded();
        for (const [node, [l, i]] of Object.entries(expected[locale])) {
          expect([node, label(node), info(node)]).toEqual([node, l?.replace("exemple.ts", name), i]);
        }
        expect(plain(screen.getByTestId("tree-footer").textContent)).toBe(footer[locale]);
        expect(screen.getByTestId("tree-col-id")).toHaveTextContent("ID");
        expect(within(row("variant:0")).getByTestId("tree-dash-id")).toHaveTextContent("v1080");
        expect(within(row("period:0")).getByTestId("tree-dash-id")).toHaveTextContent("p0");
        unmount();
      }
    }
    // Marque « direct » (jeton d'avertissement) lisible dans les deux thèmes.
    for (const t of Object.values(themeTokens())) {
      expect(contrast(t["warn"] ?? "", t["bg-1"] ?? "")).toBeGreaterThanOrEqual(4.5);
    }
  });

  test("a row's tooltip carries its whole label and info, which a narrow panel cuts", async () => {
    covers("UI.DASH.TREE.01");
    renderWithApp(<Harness />, { transport: serve(syntheticDashTree()), state: READY });
    await loaded();
    expect(plain(row("variant:0").getAttribute("data-tip"))).toBe(
      "v1080 · 6 Mb/s · 1920 × 1080 · 58 segments calculés dans la fenêtre — Aucun message",
    );
  });

  test("a static MPD says its segments without a window, and the declared duration of a folded Period", async () => {
    covers("UI.DASH.TREE.01");
    renderWithApp(<Harness />, { transport: serve(syntheticDashTree({ live: false, rep: { origin: "listed" } })), state: READY });
    await loaded();
    expect(info("manifest")).toBe('type="static" · 2 Period');
    expect(info("variant:0")).toBe("1920 × 1080 · 58 segments listés");
    expect(info("period:1")).toBe("start PT5M48S · durée PT1M0.5S · replié");
    expect(screen.queryByTestId("tree-live")).toBeNull();
  });

  test("counts of the messages are on the DASH nodes", async () => {
    covers("UI.DASH.TREE.01");
    const tree = syntheticDashTree();
    const set = tree.root.children[0]?.children[0];
    if (set === undefined) throw new Error("ensemble absent");
    Object.assign(set, { errors: 2, warnings: 1, state: "error" });
    renderWithApp(<Harness />, { transport: serve(tree), state: READY });
    await loaded();
    expect(row("aset:0:0")).toHaveAttribute("data-led", "err");
    expect(within(row("aset:0:0")).getByTestId("tree-count")).toHaveTextContent("2 ● 1 ▲");
  });

  test("dash_tree_no_segment_nodes: 5 Representations of 1 800 segments add no node", async () => {
    covers("UI.DASH.TREE.01");
    renderWithApp(<Harness />, { transport: serve(syntheticDashTree({ live: false, rep: { segments: 1800 } })), state: READY });
    await loaded();
    fireEvent.click(row("period:1"));
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "ArrowRight" });
    expect(ids()).toEqual([
      "manifest",
      "period:0",
      "aset:0:0",
      "variant:0",
      "variant:1",
      "variant:2",
      "aset:0:1",
      "rendition:0",
      "aset:0:2",
      "rep:0:2:0",
      "events:0:0",
      "period:1",
      "aset:1:0",
      "variant:3",
      "variant:4",
    ]);
    expect(info("variant:4")).toBe("1280 × 720 · 1 800 segments calculés");
  });

  test("dash_tree_lock_and_m9: protected Representations carry a named lock; audio says M9", async () => {
    covers("UI.DASH.TREE.01", "DASH.ENC.01");
    renderWithApp(<Harness />, { transport: serve(syntheticDashTree({ protected: true })), state: READY });
    await loaded();
    for (const node of ["manifest", "aset:0:0", "variant:0", "variant:2", "aset:0:1", "rendition:0"]) {
      const lock = within(row(node)).getByTestId("tree-lock");
      expect(lock).toHaveAccessibleName("Protégé");
      expect(plain(lock.getAttribute("data-tip"))).toBe("Contenu protégé : signalé, jamais déchiffré");
    }
    expect(within(row("aset:0:2")).queryByTestId("tree-lock")).toBeNull();
    expect(row("variant:0")).toHaveAttribute("data-led", "ok");
    expect(info("rendition:0")).toBe("58 segments calculés dans la fenêtre · analyse audio avec M9");
    expect(label("rendition:0")).toBe("a-fra · 128 kb/s");
  });

  test("periods_folded_after_first: folded by default, the user's choice kept, the analyzed one open", async () => {
    covers("UI.DASH.TREE.01");
    const { unmount } = renderWithApp(<Harness />, { transport: serve(syntheticDashTree()), state: READY });
    await loaded();
    expect(row("period:0")).toHaveAttribute("aria-expanded", "true");
    expect(row("period:1")).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(row("period:1"));
    const tree = screen.getByTestId("tree");
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    expect(row("period:1")).toHaveAttribute("aria-expanded", "true");
    expect(info("period:1")).toBe("start PT5M48S");
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(row("period:1")).toHaveAttribute("aria-expanded", "false");
    unmount();
    // Sa Representation analysée ne disparaît pas sous une Period repliée.
    renderWithApp(<Harness />, { transport: serve(syntheticDashTree({ analyzed: 4 })), state: READY });
    await loaded();
    expect(row("period:1")).toHaveAttribute("aria-expanded", "true");
    expect(row("variant:4")).toHaveAttribute("aria-current", "true");
    expect(within(row("variant:4")).getByTestId("tree-analyzed")).toHaveTextContent("analysée");
  });

  test("analyze_action_on_video_reps: every video Representation, and the audio one; nothing on text", async () => {
    covers("DASH.VAR.04", "DASH.VAR.03");
    const transport = serve(syntheticDashTree({ analyzed: 0 }))
      .on("analyze_variant", () => new Promise<number>(() => undefined))
      .on("analyze_rendition", () => new Promise<number>(() => undefined));
    const { unmount, store } = renderWithApp(<Harness />, { transport, state: READY });
    await loaded();
    fireEvent.click(row("period:1"));
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "ArrowRight" });
    for (const v of ["variant:1", "variant:2", "variant:3", "variant:4"]) {
      fireEvent.click(row(v));
      expect(screen.getByTestId("tree-analyze-variant")).toHaveTextContent("Analyser cette Representation");
    }
    for (const v of ["variant:0", "rep:0:2:0", "aset:0:0", "events:0:0"]) {
      fireEvent.click(row(v));
      expect(screen.queryByTestId("tree-analyze-variant")).toBeNull();
    }
    fireEvent.click(row("variant:4"));
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    expect(transport.calls.filter((c) => c.method === "analyze_variant").map((c) => c.request)).toEqual([{ session: 1, variant: 4 }]);
    // L'annulation reviendra à la Representation analysée avant, trouvée sous son AdaptationSet.
    expect(store.getState().variantRequest?.previous).toEqual({ kind: "variant", index: 0 });
    unmount();
    const audio = renderWithApp(<Harness />, { transport, state: READY });
    await loaded();
    fireEvent.click(row("rendition:0"));
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    expect(transport.calls.filter((c) => c.method === "analyze_rendition").map((c) => c.request)).toEqual([{ session: 1, rendition: 0 }]);
    expect(row("rendition:0")).toHaveAttribute("aria-busy", "true");
    expect(audio.store.getState().variantRequest).toMatchObject({ variant: null, rendition: 0, kind: "analysis" });
  });

  test("a refused audio analysis is told on its row", async () => {
    covers("DASH.VAR.03");
    const transport = serve(syntheticDashTree()).on("analyze_rendition", () => ({ type: "invalid_request", field: "rendition" }) as never);
    renderWithApp(<Harness />, { transport, state: READY });
    await loaded();
    fireEvent.click(row("rendition:0"));
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "Enter" });
    await waitFor(() => expect(within(row("rendition:0")).getByTestId("tree-variant-state")).toHaveAttribute("data-state", "failed"));
  });

  test("an HLS rendition keeps no action", async () => {
    covers("UI.OTT.TREE.01");
    renderWithApp(<Harness />, { transport: serve(syntheticOttTree([ottVariant(1)])), state: READY });
    await loaded();
    fireEvent.click(row("rendition:0"));
    expect(screen.queryByTestId("tree-analyze-variant")).toBeNull();
  });

  test("« Reconstituer » is never offered on an MPD: its control already does it", async () => {
    covers("DASH.VAR.04");
    for (const live of [true, false]) {
      const { unmount } = renderWithApp(<Harness />, {
        transport: serve(syntheticDashTree({ live })),
        state: { ...READY, settings: { ...syntheticSettings(), ott: { reconstruct: true, align_tolerance_ms: 0 } } },
      });
      await loaded();
      fireEvent.click(row("variant:0"));
      expect(screen.getByTestId("tree-analyze-variant")).toBeInTheDocument();
      expect(screen.queryByTestId("tree-reconstruct")).toBeNull();
      unmount();
    }
  });

  test("folds and active row survive an analysis, its cancellation and a refusal; another MPD starts afresh", async () => {
    covers("UI.DASH.TREE.01", "DASH.VAR.04");
    const e = dashSessions();
    renderWithApp(<Harness />, { transport: e.transport, state: READY });
    await loaded();
    const open = (node: string): string | null => row(node).getAttribute("aria-expanded");
    const active = (): string | undefined => rows().find((r) => r.classList.contains("st-active"))?.dataset["node"];
    // Period[1] dépliée, un ensemble de Period[0] replié.
    fireEvent.click(row("period:1"));
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "ArrowRight" });
    fireEvent.click(row("aset:0:2"));
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "ArrowLeft" });
    const kept = (): void => {
      expect([open("period:1"), open("aset:0:2")]).toEqual(["true", "false"]);
    };
    kept();
    // Analyse dans Period[0], jusqu'à la session prête, puis une seconde à la suite.
    for (const [node, session] of [["variant:1", 2], ["variant:2", 3]] as const) {
      fireEvent.click(row(node));
      fireEvent.click(screen.getByTestId("tree-analyze-variant"));
      await e.emit(session, "opening");
      await e.emit(session, "ready");
      await waitFor(() => expect(row(node)).toHaveAttribute("aria-current", "true"));
      kept();
      expect(active()).toBe(node);
    }
    // Annulation d'une Representation de Period[1] : elle reste sous les yeux.
    fireEvent.click(row("variant:4"));
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.emit(4, "opening");
    fireEvent.click(await screen.findByTestId("tree-analyze-cancel"));
    await e.emit(5, "opening");
    await e.emit(5, "ready");
    await waitFor(() => expect(row("variant:2")).toHaveAttribute("aria-current", "true"));
    kept();
    expect(active()).toBe("variant:4");
    // Refus : la session ne change pas, l'arbre non plus.
    e.refuse();
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await waitFor(() => expect(within(row("variant:4")).getByTestId("tree-variant-state")).toHaveAttribute("data-state", "failed"));
    kept();
    expect(active()).toBe("variant:4");
    // Un autre manifeste (session ouverte sans demande) : replis par défaut.
    await e.emit(50, "opening");
    await e.emit(50, "ready");
    await waitFor(() => expect(open("period:1")).toBe("false"));
    expect(open("aset:0:2")).toBe("true");
    expect(active()).toBe("manifest");
  });

  test("an index still to read says so, then the row updates by itself", async () => {
    covers("DASH.SEG.04");
    let pending = true;
    const transport = serve(() =>
      syntheticDashTree({ live: false, rep: pending ? { segments: null, origin: "listed", index_pending: true } : { segments: 6, origin: "listed" } }),
    );
    const { store } = renderWithApp(<Harness />, { transport, state: READY });
    await loaded();
    expect(info("variant:0")).toBe("1920 × 1080 · segments à lire");
    pending = false;
    act(() => store.setState({ generation: 2 }));
    await waitFor(() => expect(info("variant:0")).toBe("1920 × 1080 · 6 segments listés"));
  });

  test("an unknown segment count is not replaced by a number", async () => {
    covers("DASH.SEG.04");
    renderWithApp(<Harness />, { transport: serve(syntheticDashTree({ rep: { segments: null } })), state: READY });
    await loaded();
    expect(info("variant:0")).toBe("1920 × 1080");
  });

  test("two init segments with the same track id keep distinct rows", async () => {
    covers("UI.DASH.TREE.01");
    const init = (n: number) => ({
      id: `init:${n}`,
      kind: { type: "init_segment" as const, index: n, uri: `init-${n}.m4s` },
      state: "ok" as const,
      errors: 0,
      warnings: 0,
      children: [mp4Track(1)],
    });
    const errors = vi.spyOn(console, "error").mockImplementation(() => undefined);
    renderWithApp(<Harness />, { transport: serve(syntheticDashTree({ analyzed: 0, children: [init(0), init(1)] })), state: READY });
    await loaded();
    const own = ids();
    expect(new Set(own).size).toBe(own.length);
    expect(own.filter((i) => i?.includes("track:1"))).toHaveLength(2);
    expect(errors.mock.calls.filter((c) => String(c[0]).includes("same key"))).toEqual([]);
    errors.mockRestore();
  });

  test("row ids do not depend on folds, and one track only is selected", async () => {
    covers("UI.DASH.TREE.01", "STRUCT.TREE.06");
    const init = (n: number) => dashNode(`init:${n}`, { type: "init_segment", index: n, uri: `init-${n}.m4s` }, [mp4Track(1)]);
    renderWithApp(<Harness />, {
      transport: serve(syntheticDashTree({ analyzed: 0, children: [init(0), init(1)] })),
      state: { ...READY, selection: { pid: 1, video: 1 } },
    });
    await loaded();
    const picked = (): (string | undefined)[] => rows().filter((r) => r.getAttribute("aria-selected") === "true").map((r) => r.dataset["node"]);
    expect(picked()).toEqual(["track:1"]);
    // Ligne choisie : elle, et elle seule, est mise en évidence.
    const second = ids().filter((i) => i?.includes("track:1"))[1] as string;
    fireEvent.click(row(second));
    expect(picked()).toEqual([second]);
    fireEvent.click(row("track:1"));
    expect(picked()).toEqual(["track:1"]);
    // Premier segment d'initialisation replié : la seconde piste garde sa ligne, et le flux se voit.
    fireEvent.click(row("init:0"));
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "ArrowLeft" });
    expect(ids().filter((i) => i?.includes("track:1"))).toEqual([second]);
    expect(picked()).toEqual([second]);
    // Déplié : de nouveau la ligne choisie.
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "ArrowRight" });
    expect(picked()).toEqual(["track:1"]);
  });

  test("live_mark_in_root_and_status: a readable mark in both", async () => {
    covers("DASH.LIVE.01");
    const shell = (
      <OpenFlowProvider>
        <SettingsFlowProvider>
          <AppShell />
        </SettingsFlowProvider>
      </OpenFlowProvider>
    );
    const first = renderWithApp(shell, { prefs: { hidden: { structure: false, data: true, report: true } }, transport: serve(syntheticDashTree()), state: READY });
    await loaded();
    const mark = within(row("manifest")).getByTestId("tree-live");
    expect(mark).toHaveTextContent("DIRECT");
    expect(plain(mark.getAttribute("data-tip"))).toContain("Contenu en direct");
    const status = await screen.findByTestId("status-live-mark");
    expect(status).toHaveTextContent("DIRECT");
    expect(status).toHaveAttribute("tabindex", "0");
    expect(plain(screen.getByTestId("status-format").textContent)).toBe("DASH · dynamic · 2 Period");
    first.unmount();
    renderWithApp(shell, { prefs: { hidden: { structure: false, data: true, report: true } }, transport: serve(syntheticDashTree({ live: false })), state: READY });
    await loaded();
    expect(screen.queryByTestId("tree-live")).toBeNull();
    expect(screen.queryByTestId("status-live-mark")).toBeNull();
    expect(plain(screen.getByTestId("status-format").textContent)).toBe("DASH · static · 2 Period");
  });

  const shell = (
    <OpenFlowProvider>
      <SettingsFlowProvider>
        <AppShell />
      </SettingsFlowProvider>
    </OpenFlowProvider>
  );
  const PREFS = { hidden: { structure: false, data: true, report: true } };
  const selectedTab = (): (string | undefined)[] =>
    [...document.querySelectorAll('[role="tab"][aria-selected="true"]')].map((el) => el.id).filter((id) => id.startsWith("tab-"));

  test("the shell finds the analyzed Representation under its AdaptationSet: an audio one opens Segments by itself", async () => {
    covers("DASH.VAR.04", "DASH.VAR.03");
    const e = dashSessions();
    renderWithApp(shell, { prefs: PREFS, transport: e.transport, state: READY });
    await loaded();
    // Aucune analysée : l'onglet Variantes est celui qui s'ouvre. Choisi à la main, il cède aussi la place.
    await waitFor(() => expect(selectedTab()).toEqual(["tab-variants"]));
    expect(document.getElementById("tab-segments")).toBeNull();
    fireEvent.click(document.getElementById("tab-variants") as HTMLElement);
    fireEvent.click(row("rendition:0"));
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.emit(2, "opening");
    await e.emit(2, "ready");
    await waitFor(() => expect(row("rendition:0")).toHaveAttribute("aria-current", "true"));
    await waitFor(() => expect(selectedTab()).toEqual(["tab-segments"]));
    // Un choix fait ensuite est gardé.
    fireEvent.click(document.getElementById("tab-manifest") as HTMLElement);
    expect(selectedTab()).toEqual(["tab-manifest"]);
    expect(document.getElementById("tab-manifest")?.getAttribute("data-tip")).toBe("Texte du MPD avec les messages en marge et les segments calculés");
  });

  test("cancelling back to the analyzed audio Representation keeps the tab chosen before", async () => {
    covers("DASH.VAR.03");
    const e = dashSessions();
    renderWithApp(shell, { prefs: PREFS, transport: e.transport, state: READY });
    await loaded();
    fireEvent.click(row("rendition:0"));
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.emit(2, "opening");
    await e.emit(2, "ready");
    await waitFor(() => expect(selectedTab()).toEqual(["tab-segments"]));
    fireEvent.click(document.getElementById("tab-manifest") as HTMLElement);
    fireEvent.click(row("variant:0"));
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.emit(3, "opening");
    fireEvent.click(await screen.findByTestId("tree-analyze-cancel"));
    await e.emit(4, "opening");
    await e.emit(4, "ready");
    await waitFor(() => expect(row("rendition:0")).toHaveAttribute("aria-current", "true"));
    expect(selectedTab()).toEqual(["tab-manifest"]);
  });

  test("the Manifest view follows the Representation chosen: video, audio, one that is neither, then the MPD", async () => {
    covers("UI.DASH.MANIFEST.01");
    const { store } = renderWithApp(<Harness />, { transport: serve(syntheticDashTree({ analyzed: null })), state: READY });
    await loaded();
    const chosen = (node: string): unknown => {
      fireEvent.click(row(node));
      return store.getState().manifestTarget?.chosen;
    };
    expect(chosen("variant:1")).toEqual({ type: "variant", variant: 1 });
    expect(chosen("rendition:0")).toEqual({ type: "rendition", rendition: 0 });
    expect(chosen("rep:0:2:0")).toBe("other");
    expect(chosen("manifest")).toBeNull();
    expect(store.getState().manifestTarget?.playlist).toEqual({ type: "master" });
  });

  test("an audio Representation has no Transport nor Bitrate tab, which have nothing to show; an HLS rendition keeps them", async () => {
    covers("DASH.VAR.03");
    const tabs = (): string[] => [...document.querySelectorAll('.center-head [role="tab"]')].map((el) => el.id);
    const first = renderWithApp(shell, { prefs: PREFS, transport: serve(syntheticDashTree({ audioAnalyzed: true })), state: READY });
    await loaded();
    await waitFor(() => expect(tabs()).toEqual(["tab-segments", "tab-manifest", "tab-variants"]));
    first.unmount();
    const hls = syntheticOttTree([ottVariant(1)]);
    const audio = hls.root.children.find((c) => c.kind.type === "rendition");
    if (audio?.kind.type !== "rendition") throw new Error("rendu absent");
    audio.kind.analyzed = true;
    renderWithApp(shell, { prefs: PREFS, transport: serve(hls), state: READY });
    await loaded();
    await waitFor(() => expect(selectedTab()).toEqual(["tab-transport"]));
    expect(tabs()).toEqual(["tab-transport", "tab-bitrate", "tab-segments", "tab-manifest", "tab-variants"]);
  });

  test("a video Representation without readable media has no stream tab: Segments opens; with media it keeps them", async () => {
    covers("DASH.VAR.04", "DASH.SEG.04", "UI.SEG.TAB.01");
    const tabs = (): string[] => [...document.querySelectorAll('.center-head [role="tab"]')].map((el) => el.id);
    const file = READY.session.file;
    if (file === null) throw new Error("fichier absent");
    // Table seule : le moteur nomme le lecteur du manifeste, pas un flux.
    const none = (name: string): typeof READY => ({ ...READY, session: { ...READY.session, file: { ...file, root: { type: "other", name }, videos: [], video: null } } });
    const bare = { selection: { video: null, pid: null } };
    const first = renderWithApp(shell, { prefs: PREFS, transport: serve(syntheticDashTree({ analyzed: 0 })), state: { ...none("dash"), ...bare } });
    await loaded();
    await waitFor(() => expect(selectedTab()).toEqual(["tab-segments"]));
    expect(tabs()).toEqual(["tab-segments", "tab-manifest", "tab-variants"]);
    first.unmount();
    const second = renderWithApp(shell, { prefs: PREFS, transport: serve(syntheticDashTree({ analyzed: 0 })), state: READY });
    await loaded();
    await waitFor(() => expect(tabs()).toEqual(expect.arrayContaining(["tab-transport", "tab-bitrate", "tab-segments"])));
    second.unmount();
    // HLS sans média lisible : de même, sinon Transport et Débits diraient une cause fausse (« flux
    // élémentaire brut »).
    const hls = syntheticOttTree([ottVariant(1, { analyzed: true })]);
    renderWithApp(shell, { prefs: PREFS, transport: serve(hls), state: { ...none("hls"), ...bare } });
    await loaded();
    await waitFor(() => expect(tabs()).toEqual(["tab-segments", "tab-manifest", "tab-variants"]));
  });

  test("an HLS variant without readable media keeps the tab it was analyzed from; that of an MPD opens Segments", async () => {
    covers("UI.SEG.TAB.01", "DASH.VAR.04");
    const file = READY.session.file;
    if (file === null) throw new Error("fichier absent");
    for (const format of ["hls", "dash"] as const) {
      const of = (analyzed: boolean) => (format === "hls" ? syntheticOttTree([ottVariant(1, { analyzed })]) : syntheticDashTree({ analyzed: analyzed ? 0 : null }));
      const session = (id: number): typeof READY => ({
        ...READY,
        sessionId: id,
        session: { ...READY.session, session: id, file: { ...file, root: { type: "other", name: format }, videos: [], video: null } },
      });
      const transport = new FakeTransport().on("structure", (r) => ({ type: "ready", session: r.session, value: of(r.session === 2) }));
      const { store, unmount } = renderWithApp(shell, { prefs: PREFS, transport, state: { ...session(1), selection: { video: null, pid: null } } });
      await waitFor(() => expect(selectedTab()).toEqual(["tab-variants"]));
      fireEvent.click(document.getElementById("tab-variants") as HTMLElement);
      act(() =>
        store.setState({
          variantRequest: { from: 1, origin: 1, variant: 0, session: 2, previous: null, kind: "analysis", action: "analyze" },
          ...session(2),
          selection: { video: null, pid: null },
        }),
      );
      await waitFor(() => expect(document.getElementById("tab-segments")).not.toBeNull());
      await waitFor(() => expect(selectedTab()).toEqual([format === "hls" ? "tab-variants" : "tab-segments"]));
      unmount();
    }
  });
});
