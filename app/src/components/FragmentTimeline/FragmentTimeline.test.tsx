// Frise des fragments (G3, FragmentTimeline.dc.html) : un bloc par fragment placé par son `tfdt` et
// sa durée (temps de décodage), trous et recouvrements en rouge, points d'accès, `emsg`, `sidx`,
// segments reconstitués hachurés, agrégats au-delà de la borne du moteur ; un clic choisit le segment.
import type { FragmentBlock, FragmentTimeline as Timeline } from "@contract";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { FragmentTimeline } from "./FragmentTimeline";

const READY = { sessionId: 1, session: syntheticReadySession(1) };

/**
 * Segments 0 à 7 de 6 s, trois fragments de 2 s chacun ; segment 4 décalé de +40 ms (trou avant son
 * 1er fragment), segments 0 et 1 reconstitués, un `emsg` au début du segment 5, `sidx` en tête de chaque segment.
 */
function timeline(o: { aggregates?: Timeline["aggregates"] } = {}): Timeline {
  const blocks: FragmentBlock[] = [];
  for (let s = 0; s < 8; s++) {
    for (let k = 0; k < 3; k++) {
      const shift = s >= 4 ? 0.04 : 0;
      blocks.push({
        segment: s,
        fragment: s * 3 + k,
        track: 1,
        tfdt_s: s * 6 + k * 2 + shift,
        duration_s: 2,
        rap: k === 0,
        emsg: s === 5 && k === 0 ? 1 : 0,
        sidx: k === 0,
        gap_s: s === 0 && k === 0 ? null : s === 4 && k === 0 ? 0.04 : 0,
        reconstructed: s < 2,
      });
    }
  }
  return { blocks, aggregates: o.aggregates ?? [] };
}

const frags = (): HTMLElement[] => screen.queryAllByTestId("ft-frag");

describe("fragment timeline", () => {
  test("a +40 ms gap is red on segment 4; reconstructed segments are hatched; access points, emsg and sidx are drawn", async () => {
    const transport = new FakeTransport().on("fragment_timeline", (r) => ({ type: "ready", session: r.session, value: timeline() }));
    renderWithApp(<FragmentTimeline session={1} onPick={() => undefined} />, { transport, state: READY });
    await waitFor(() => expect(frags()).toHaveLength(24));
    expect(transport.calls.filter((c) => c.method === "fragment_timeline").map((c) => c.request)).toEqual([{ session: 1 }]);
    const gaps = screen.getAllByTestId("ft-gap");
    expect(gaps.map((g) => g.dataset["segment"])).toEqual(["4"]);
    expect(gaps[0]).toHaveClass("ft-gap--gap");
    expect(gaps[0]?.getAttribute("title")).toMatch(/40\u00a0ms/);
    // Résumé de l'en-tête : LED rouge et nombre de trous.
    expect(screen.getByTestId("ft-summary")).toHaveTextContent("1 trou");
    // Reconstitués hachurés (segments 0 et 1), les autres pleins.
    const recon = frags().filter((f) => f.classList.contains("ft-frag--recon"));
    expect(new Set(recon.map((f) => f.dataset["segment"]))).toEqual(new Set(["0", "1"]));
    expect(screen.getAllByTestId("ft-rap")).toHaveLength(8);
    expect(screen.getAllByTestId("ft-sidx")).toHaveLength(8);
    expect(screen.getAllByTestId("ft-emsg")).toHaveLength(1);
    // Placement : x croissant avec le tfdt ; 2e fragment du segment 4 juste après le 1er.
    const x = (f: HTMLElement | undefined): number => Number.parseFloat(f?.style.left ?? "NaN");
    const xs = frags().map(x);
    expect([...xs].sort((a, b) => a - b)).toEqual(xs);
    expect(x(frags()[0])).toBe(0);
    // Étiquettes des segments.
    expect(screen.getAllByTestId("ft-seg").map((s) => s.textContent)).toEqual(["0", "1", "2", "3", "4", "5", "6", "7"]);
  });

  test("a click on a fragment picks its segment, or the fragment of a local fMP4", async () => {
    const t = timeline();
    const local: Timeline = { blocks: t.blocks.slice(0, 3).map((b) => ({ ...b, segment: null, reconstructed: false })), aggregates: [] };
    let value = t;
    const transport = new FakeTransport().on("fragment_timeline", (r) => ({ type: "ready", session: r.session, value }));
    const pick = vi.fn();
    const { unmount } = renderWithApp(<FragmentTimeline session={1} onPick={pick} />, { transport, state: READY });
    await waitFor(() => expect(frags()).toHaveLength(24));
    fireEvent.click(frags().find((f) => f.dataset["fragment"] === "16") as HTMLElement);
    expect(pick).toHaveBeenLastCalledWith(5);
    unmount();
    value = local;
    renderWithApp(<FragmentTimeline session={1} onPick={pick} />, { transport, state: READY });
    await waitFor(() => expect(frags()).toHaveLength(3));
    fireEvent.click(frags()[2] as HTMLElement);
    expect(pick).toHaveBeenLastCalledWith(2);
  });

  test("two Periods: each fragment at the place the engine gives, its own tfdt in the tooltip, all of them to be picked", async () => {
    // tfdt de la 2e Period reparti de 0 : place donnée par `start_s`.
    const blocks: FragmentBlock[] = Array.from({ length: 11 }, (_, k) => ({
      segment: k,
      fragment: k,
      track: 1,
      tfdt_s: (k < 6 ? k : k - 6) * 2,
      start_s: k * 2,
      duration_s: 2,
      rap: true,
      emsg: 0,
      sidx: false,
      gap_s: k === 0 || k === 6 ? null : 0,
      reconstructed: false,
    }));
    const transport = new FakeTransport().on("fragment_timeline", (r) => ({ type: "ready", session: r.session, value: { blocks, aggregates: [] } }));
    const pick = vi.fn();
    renderWithApp(<FragmentTimeline session={1} onPick={pick} />, { transport, state: READY });
    await waitFor(() => expect(frags()).toHaveLength(11));
    const box = frags().map((f) => [Number.parseFloat(f.style.left), Number.parseFloat(f.style.width)] as const);
    box.forEach(([x, w], k) => {
      expect(x).toBeCloseTo((k * 100) / 11, 5);
      expect(w).toBeCloseTo(100 / 11, 5);
    });
    expect(frags()[7]?.getAttribute("title")).toContain("00:00:02.000");
    expect(frags()[7]?.getAttribute("title")).not.toContain("00:00:14.000");
    frags().forEach((f) => fireEvent.click(f));
    expect(pick.mock.calls.map((c) => c[0] as number)).toEqual(blocks.map((b) => b.segment));
    expect(screen.getByTestId("frag-timeline")).toHaveTextContent("placés dans la présentation · 11 fragments");
  });

  test("fragments beyond the engine's bound come as aggregates, with their gaps", async () => {
    const t = timeline({ aggregates: [{ from_s: 48, to_s: 4_048, fragments: 2_000, gaps: 3, overlaps: 0, emsg: 0 }] });
    const transport = new FakeTransport().on("fragment_timeline", (r) => ({ type: "ready", session: r.session, value: t }));
    renderWithApp(<FragmentTimeline session={1} onPick={() => undefined} />, { transport, state: READY });
    const agg = await screen.findByTestId("ft-agg");
    expect(agg).toHaveClass("ft-agg--fault");
    expect(agg.getAttribute("title")).toMatch(/2\u202f000 fragments/);
    expect(screen.getByTestId("frag-timeline")).toHaveTextContent("agrégés");
    expect(screen.getByTestId("ft-summary")).toHaveTextContent("4 trous");
  });

  test("the band folds from its button; folded, it asks nothing", () => {
    const transport = new FakeTransport();
    const fold = vi.fn();
    renderWithApp(<FragmentTimeline session={1} folded onFold={fold} onPick={() => undefined} />, { transport, state: READY });
    const band = screen.getByTestId("frag-timeline");
    const button = within(band).getByRole("button", { name: "Déplier la frise" });
    expect(button).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(button);
    expect(fold).toHaveBeenCalledOnce();
    expect(transport.calls).toHaveLength(0);
  });

  test("fragments without tfdt are said, not placed; with none dated, the band says so", async () => {
    const t = timeline();
    const some: Timeline = { blocks: t.blocks.map((b, i) => (i < 2 ? { ...b, tfdt_s: null } : b)), aggregates: [] };
    let value = some;
    const transport = new FakeTransport().on("fragment_timeline", (r) => ({ type: "ready", session: r.session, value }));
    const { unmount } = renderWithApp(<FragmentTimeline session={1} onPick={() => undefined} />, { transport, state: READY });
    await waitFor(() => expect(frags()).toHaveLength(22));
    expect(screen.getByTestId("ft-undated")).toHaveTextContent("2 sans tfdt, non placés");
    unmount();
    value = { blocks: t.blocks.map((b) => ({ ...b, tfdt_s: null })), aggregates: [] };
    renderWithApp(<FragmentTimeline session={1} onPick={() => undefined} />, { transport, state: READY });
    expect(await screen.findByText("Aucun fragment daté")).toBeInTheDocument();
    expect(frags()).toHaveLength(0);
    expect(screen.getByTestId("ft-undated")).toHaveTextContent("24 sans tfdt");
  });
});
