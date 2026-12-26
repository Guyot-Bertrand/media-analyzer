// Panneau Données d'une variante OTT (DATA.SEG.01) : groupe « Segment » (n°, URI copiable entière
// (identifiants compris), origine, début, durée), événements actifs de l'image et leurs liens vers les vues
// existantes ; onglet « Manifeste » quand aucune variante n'est analysée.
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { EventView, FrameData, SegmentView } from "@contract";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { syntheticDataEngine, syntheticFrameData } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticEvent, syntheticSegment } from "../../test/fixtures/syntheticOtt";
import { dashSegment, syntheticDashTree } from "../../test/fixtures/syntheticDash";
import { ottVariant, syntheticOttTree } from "../../test/fixtures/syntheticTree";
import { renderWithApp } from "../../test/render";
import { DataPanel } from "./DataPanel";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const row = (keyId: string): HTMLElement => {
  const r = screen.getAllByTestId("kv").find((el) => el.dataset["key"] === keyId);
  if (r === undefined) throw new Error(`ligne ${keyId} absente`);
  return r;
};
const value = (keyId: string): string => plain(within(row(keyId)).getByTestId("kv-text").textContent);

/** Segment de l'image `decode_idx` : 10 images par segment ; le 2e est reconstitué. */
function segmentOf(decodeIdx: number): SegmentView {
  const i = Math.floor(decodeIdx / 10);
  return syntheticSegment(i, i === 1 ? { reconstructed: true, measured: true, duration_s: 5.96, first_frame: 10 } : { first_frame: i * 10 });
}

/** Événements actifs de l'image 12 : un d'octets, un de manifeste (ligne 16). */
const ACTIVE: EventView[] = [syntheticEvent(5), { ...syntheticEvent(6, true), segment: 1 }];

function engine() {
  const nav = syntheticDataEngine();
  nav.transport
    .on("frame_data", (r) => {
      const fd: FrameData = syntheticFrameData(r.decode_idx, r.video);
      const seg = segmentOf(r.decode_idx);
      return {
        type: "ready",
        session: r.session,
        value: { ...fd, segment: { index: seg.index, seq: seg.seq, uri: seg.uri }, ...(r.decode_idx === 12 ? { events: ACTIVE } : {}) },
      };
    })
    .on("segments", (r) => ({ type: "ready", session: r.session, value: { total: 3, rows: [segmentOf(r.from * 10)] } }))
    // Liste par temps : l'événement 5 y est au rang 9 (pas `seq`).
    .on("events", (r) => ({
      type: "ready",
      session: r.session,
      value: { total: 20, rows: r.at_seq === 5 ? [syntheticEvent(5)] : [], ...(r.at_seq === 5 ? { from: 9 } : {}) },
    }));
  return nav;
}

const analyzed = ottVariant(0, { analyzed: true });

function renderPanel(nav = engine(), presIdx = 12) {
  return renderWithApp(<DataPanel manifest={syntheticOttTree([analyzed]).root} analyzed={analyzed} />, {
    transport: nav.transport,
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

describe("data panel of a variant", () => {
  let writeText: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  });
  afterEach(() => vi.restoreAllMocks());

  test("a segment of an MPD: its number and Period, never the key, and « calculé »", async () => {
    covers("DATA.SEG.01", "DASH.PERIOD.01", "UI.DASH.SEG.01");
    const nav = engine();
    const seg = dashSegment(7, 1, 1);
    nav.transport
      .on("frame_data", (r) => ({
        type: "ready",
        session: r.session,
        value: { ...syntheticFrameData(r.decode_idx, r.video), segment: { index: 7, seq: seg.seq, uri: seg.uri, period: 1, number: 2, time: 25_600 } },
      }))
      .on("segments", (r) => ({ type: "ready", session: r.session, value: { total: 11, rows: [seg] } }));
    renderPanel(nav);
    await waitFor(() => expect(value("data-seg-origin")).toBe("calculé"));
    expect(value("data-seg-seq")).toBe("Period[1] · 2");
    expect(screen.getByTestId("data-seg-chip")).toHaveTextContent("C");
    // Aucun texte propre à HLS.
    for (const key of ["data-seg-seq", "data-seg-origin", "data-seg-duration"]) {
      expect(row(key).innerHTML).not.toMatch(/EXTINF|EXT-X|RFC 8216/);
    }
  });

  test("the Segment group gives number, URI (copied whole, credentials included), origin, start and duration", async () => {
    covers("DATA.SEG.01", "HLS.RECON.07");
    renderPanel();
    await waitFor(() => expect(value("data-seg-n")).toBe("1 / 3"));
    expect(value("data-seg-seq")).toBe("401");
    // URI raccourcie au nom du fichier ; copiée entière, identifiants compris (diagnostic).
    expect(value("data-seg-uri")).toBe("seg_401.ts");
    fireEvent.click(within(row("data-seg-uri")).getByTestId("kv-value"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("https://user:secret@cdn.example/live/1080p/seg_401.ts"));
    // Segment reconstitué : origine « R », durée mesurée.
    expect(value("data-seg-origin")).toBe("reconstitué");
    expect(screen.getByTestId("data-seg-chip")).toHaveTextContent("R");
    expect(value("data-seg-start")).toBe("00:00:06.000");
    expect(value("data-seg-duration")).toBe("≈ 5,960 s · mesurée");
    // Plus de statistiques de prédiction pour une image de variante.
    expect(screen.queryByTestId("data-group-stats")).toBeNull();
  });

  test("the active events are listed, unfold to hexadecimal and lead to the existing views", async () => {
    covers("DATA.SEG.01");
    const { store } = renderPanel();
    const cards = await screen.findAllByTestId("data-event");
    expect(cards.map((c) => c.dataset["seq"])).toEqual(["5", "6"]);
    expect(within(screen.getByTestId("data-group-events")).getByText("2")).toBeInTheDocument();
    // Repliée : pas de données ; dépliée : l'hexadécimal.
    const head = within(cards[0] as HTMLElement).getByRole("button", { expanded: false });
    expect(within(cards[0] as HTMLElement).queryByTestId("data-event-hex")).toBeNull();
    fireEvent.click(head);
    expect(within(cards[0] as HTMLElement).getByTestId("data-event-hex")).toHaveTextContent("49 44 33 04");
    expect(head).toHaveAttribute("aria-expanded", "true");
    // Événement d'octets : Segments › Événements, à son rang dans la liste par temps (demandé au
    // moteur), le focus gardé sur le lien.
    const show = within(cards[0] as HTMLElement).getByTestId("data-event-show");
    show.focus();
    fireEvent.click(show);
    await waitFor(() => expect(store.getState().segmentsTarget).toMatchObject({ sub: "events", row: 8 }));
    expect(store.getState().viewRequest?.tab).toBe("segments");
    expect(show).toHaveFocus();
    // Événement de manifeste : la vue Manifeste à sa ligne, sur la playlist de la variante analysée.
    fireEvent.click(within(cards[1] as HTMLElement).getByTestId("data-event-line"));
    expect(store.getState().manifestTarget).toMatchObject({ playlist: { type: "variant", variant: 0 }, line: 16 });
    expect(store.getState().viewRequest?.tab).toBe("manifest");
    // Lien du segment : la table de Segments, à son rang.
    fireEvent.click(screen.getByTestId("data-seg-show"));
    expect(store.getState().segmentsTarget).toMatchObject({ sub: "segments", row: 1 });
  });

  test("a picture without active events says so; a picture of another segment changes the group", async () => {
    covers("DATA.SEG.01");
    renderPanel(engine(), 3);
    await waitFor(() => expect(value("data-seg-n")).toBe("0 / 3"));
    expect(screen.getByTestId("data-group-events")).toHaveTextContent("Aucun événement actif à cette image");
    expect(value("data-seg-origin")).toBe("listé");
    expect(value("data-seg-duration")).toBe("6,000 s · déclarée");
  });

  test("a local file has no Segment group", async () => {
    covers("DATA.SEG.01");
    renderWithApp(<DataPanel />, {
      transport: syntheticDataEngine().transport,
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 12 },
        published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
        index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
      },
    });
    await screen.findByTestId("data-group-stats");
    expect(screen.queryByTestId("data-group-segment")).toBeNull();
    expect(screen.queryByTestId("data-group-events")).toBeNull();
  });
});

describe("data panel of a manifest without an analyzed variant", () => {
  test("a live MPD is live by its type, not by a tag of HLS", () => {
    covers("DATA.SEG.01", "UI.DASH.MANIFEST.01");
    const show = (live: boolean): string[] => {
      const { unmount } = renderWithApp(<DataPanel manifest={syntheticDashTree({ live, analyzed: null }).root} analyzed={null} />, {
        state: { sessionId: 1, session: syntheticReadySession(1) },
      });
      const tips = [...row("data-man-type").querySelectorAll("[data-tip]")].map((x) => x.getAttribute("data-tip") ?? "");
      const said = [value("data-man-type"), ...tips];
      unmount();
      return said;
    };
    const live = show(true);
    expect(live[0]).toBe('Direct (type="dynamic")');
    expect(show(false)[0]).toBe('Statique (type="static")');
    expect(live.join(" ")).not.toContain("ENDLIST");
  });

  test("an MPD is described in its own terms, FR and EN: no tag of HLS, no variant, no closed list", () => {
    covers("DATA.SEG.01", "UI.DASH.MANIFEST.01");
    const root = syntheticDashTree({ live: false, analyzed: null }).root;
    if (root.kind.type === "manifest") root.kind.encrypted = true;
    for (const locale of ["fr", "en"] as const) {
      const { unmount, container } = renderWithApp(<DataPanel manifest={root} analyzed={null} />, {
        locale,
        state: { sessionId: 1, session: syntheticReadySession(1) },
      });
      const said = [container.textContent ?? "", ...[...container.querySelectorAll("[data-tip]")].map((x) => x.getAttribute("data-tip") ?? "")].join("\n");
      expect(said).not.toMatch(/EXT-X|liste close|closed list|maître|master|variante|variant|rendu\b|rendition/i);
      expect(value("data-man-encryption")).toBe(locale === "fr" ? "protégé (ContentProtection)" : "protected (ContentProtection)");
      unmount();
    }
  });

  test("a rendition whose playlist is unreachable says why, like a variant", () => {
    covers("DATA.SEG.01");
    const tree = syntheticOttTree([ottVariant(0)]).root;
    const rendition = tree.children.find((c) => c.kind.type === "rendition")?.kind;
    if (rendition?.type !== "rendition") throw new Error("rendu absent");
    rendition.error = "404";
    const { store } = renderWithApp(<DataPanel manifest={tree} analyzed={null} />, { state: { sessionId: 1, session: syntheticReadySession(1) } });
    act(() => store.getState().showManifest({ type: "rendition", rendition: rendition.rendition }, null));
    expect(value("data-var-access")).toMatch(/^injoignable\s: 404$/);
  });

  test("only the Manifest tab: master manifest, then the playlist selected in the tree", () => {
    covers("DATA.SEG.01", "UI.MANIFEST.01");
    const tree = syntheticOttTree([ottVariant(0), ottVariant(1, { error: "404", resolution: [1280, 720], bandwidth: 3_000_000 })], { live: true }).root;
    const session = { ...syntheticReadySession(1), file: { ...syntheticReadySession(1).file, path: "https://user:secret@cdn.example/live/master.m3u8", name: "master.m3u8" } };
    const { store } = renderWithApp(<DataPanel manifest={tree} analyzed={null} />, {
      state: { sessionId: 1, session: session as never },
    });
    expect(screen.getAllByRole("tab").map((t) => t.textContent)).toEqual(["Manifeste"]);
    expect(screen.getByRole("tab")).toHaveAttribute("aria-selected", "true");
    expect(value("data-man-url")).toBe("https://user:secret@cdn.example/live/master.m3u8");
    expect(value("data-man-type")).toBe("Direct (pas d’EXT-X-ENDLIST)");
    expect(value("data-man-variants")).toBe("2 variantes · 1 injoignable");
    expect(value("data-man-renditions")).toBe("1");
    expect(screen.queryByTestId("data-group-variant")).toBeNull();
    // Variante choisie dans l'arbre (cible de la vue Manifeste) : son groupe.
    store.getState().showManifest({ type: "variant", variant: 1 }, null);
    return waitFor(() => {
      expect(value("data-var-name")).toBe("720p · 3 Mb/s · avc1.640028");
      expect(value("data-var-access")).toBe("injoignable : 404");
    });
  });
});
