// Image perdue dans le panneau Données (LOST.UI.01) : détail, horodatages, type et pistes.
import type { FrameItem, LostWhyName } from "@contract";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { syntheticAlignment, syntheticDataEngine, syntheticFrameData, syntheticSeqStats } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { SYNTHETIC_NAV_FRAMES, syntheticFrameItem, type SyntheticNav } from "../../test/fixtures/syntheticNav";
import { renderWithApp } from "../../test/render";
import { DataPanel } from "./DataPanel";

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** Tête de capture : image 0 coupée par le début du fichier, au PTS inconnu. */
const head = (why: LostWhyName = "capture_start"): FrameItem =>
  syntheticFrameItem(0, {
    picture: "UNKNOWN",
    damaged: true,
    decodable: false,
    pts: null,
    dts: null,
    dts_estimated: 126_000,
    pts_estimated: true,
    pts_unknown: true,
    lost: { why, count: { type: "one" } },
  });

/** Image 0 perdue entière : aucun octet, horodatages déduits. */
const lostWhole = (): FrameItem =>
  syntheticFrameItem(0, {
    picture: "UNKNOWN",
    damaged: true,
    decodable: false,
    size: 0,
    dts: null,
    dts_estimated: 126_000,
    pts_estimated: true,
    lost: { why: "nothing", count: { type: "one" }, packets_min: 13 },
  });

function engine(first: FrameItem): SyntheticNav {
  const nav = syntheticDataEngine();
  nav.transport
    .on("frames_window", (r) => {
      const items = Array.from({ length: Math.min(r.count, SYNTHETIC_NAV_FRAMES - r.pres_idx) }, (_, i) => {
        const pres = r.pres_idx + i;
        return pres === 0 ? first : syntheticFrameItem(pres);
      });
      return { type: "ready", session: r.session, value: { video: r.video, mode: r.mode, published: SYNTHETIC_NAV_FRAMES, items } };
    })
    .on("frame_data", (r) => {
      // Image sans octet : le vrai moteur refuse (`SyntaxError::StartLost`, enregistrement `ts_lost`).
      if (r.decode_idx === 0 && first.lost !== undefined && first.size === 0) return { type: "not_decodable", reason: "start_lost" };
      const f = syntheticFrameData(r.decode_idx, r.video);
      const value = r.decode_idx !== 0 ? f : { ...f, entry: { ...f.entry, picture: first.picture, time: 0, pts_unknown: true }, pic: { ...f.pic, picture: first.picture, nal_unit_name: null, nal_unit_type: null, slices: 0, tiles: null } };
      return { type: "ready", session: r.session, value };
    })
    .on("seq_stats", (r) => ({ type: "ready", session: r.session, value: { ...syntheticSeqStats(r.video), start_lost: 4 } }))
    .on("alignment", (r) => {
      const a = syntheticAlignment(r.video, r.pres_idx, { type: "complete" });
      const why = first.lost?.why;
      const value = r.pres_idx !== 0 || why === undefined ? a : { ...a, time: 0, duration: 0, pts_unknown: true, start_lost: why, tracks: [] };
      return { type: "ready", session: r.session, value };
    });
  return nav;
}

const renderPanel = (nav: SyntheticNav, presIdx: number) =>
  renderWithApp(<DataPanel />, {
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

const row = (keyId: string): HTMLElement => {
  const r = screen.getAllByTestId("kv").find((el) => el.dataset["key"] === keyId);
  if (r === undefined) throw new Error(`ligne ${keyId} absente`);
  return r;
};
const value = (keyId: string): string => plain(within(row(keyId)).getByTestId("kv-text").textContent);
const transport = (): void => {
  fireEvent.click(screen.getByRole("tab", { name: /Transport/ }));
};

describe("data panel on a lost picture", () => {
  test("data_panel_no_internal_pts", async () => {
    covers("LOST.UI.01", "DATA.TS.01");
    renderPanel(engine(head()), 0);
    transport();
    // Clé interne 0 du moteur : jamais montrée.
    await waitFor(() => expect(value("data-pts")).toBe("inconnu"));
    expect(value("data-pts-delta")).toBe("—");
    expect(value("data-dts")).toMatch(/^126 000 · 1,400 s \(estimé\)$/);
  });

  test("the offset counts from the first known pts", async () => {
    covers("LOST.UI.01", "DATA.TS.01");
    renderPanel(engine(head()), 6);
    transport();
    // Image 0 inconnue : PTS0 est celui de l'image 1 (131 400) ; image 6 : 140 400.
    await waitFor(() => expect(value("data-pts-delta")).toMatch(/^9 000 · 0,100 s$/));
  });

  test("a healthy file reads one picture for the first pts", async () => {
    covers("DATA.TS.01");
    const nav = engine(syntheticFrameItem(0));
    renderPanel(nav, 6);
    transport();
    await waitFor(() => expect(value("data-pts-delta")).toMatch(/^10 800 · /));
    const counts = nav.transport.calls.filter((c) => c.method === "frames_window").map((c) => (c.request as { count: number }).count);
    expect(new Set(counts)).toEqual(new Set([1]));
  });

  test("label and detail are shown in both tabs", async () => {
    covers("LOST.UI.01");
    renderPanel(engine(head()), 0);
    const group = await screen.findByTestId("data-group-lost");
    expect(group).toHaveTextContent("Tronquée au début du fichier");
    expect(plain(group.textContent)).toContain("10 000 octets reçus");
    transport();
    await waitFor(() => expect(value("data-pts")).toBe("inconnu"));
    expect(screen.getByTestId("data-group-lost")).toHaveTextContent("PTS inconnu");
  });

  test("a healthy picture has no such group", async () => {
    covers("LOST.UI.01");
    renderPanel(engine(head()), 6);
    await waitFor(() => expect(value("data-type")).toContain("TRAIL_R"));
    expect(screen.queryByTestId("data-group-lost")).toBeNull();
  });

  test("an unknown type is said, never its code", async () => {
    covers("LOST.UI.01");
    renderPanel(engine(head()), 0);
    await waitFor(() => expect(value("data-type")).toBe("type inconnu"));
    expect(row("data-type").querySelector(".dp-badge")).toHaveTextContent(/^\?$/);
    expect(within(row("data-type")).getByTestId("kv-key").getAttribute("data-tip")).toContain("Type d'image inconnu");
    expect(document.body.textContent).not.toContain("UNKNOWN");
    // Valeur par défaut du moteur, pas lue dans le flux.
    expect(value("data-structure")).toBe("—");
    expect(value("data-slices")).toBe("—");
  });

  test("deduced stamps of a lost picture are not said absent from the stream", async () => {
    covers("LOST.UI.01", "DATA.TS.01");
    const first = lostWhole();
    const r = renderPanel(engine(first), 0);
    transport();
    await waitFor(() => expect(value("data-pts")).toBe("129 600 · 1,440 s (estimé)"));
    expect(value("data-pts-delta")).toBe("0 · 0,000 s (estimé)");
    r.unmount();
    // Écart compté depuis un PTS0 déduit.
    renderPanel(engine(first), 6);
    transport();
    await waitFor(() => expect(value("data-pts-delta")).toBe("10 800 · 0,120 s (estimé)"));
  });

  test("a picture without a byte is no error, and keeps what is known", async () => {
    covers("LOST.UI.01");
    renderPanel(engine(lostWhole()), 0);
    await waitFor(() => expect(value("data-type")).toBe("type inconnu"));
    await waitFor(() => expect(value("data-frames")).toBe("25, dont 4 au début non lu"));
    expect(value("data-duration")).not.toBe("—");
    expect(value("data-bitrate")).not.toBe("—");
    expect(value("data-decode")).toBe("0");
    expect(value("data-pres")).toBe("0");
    expect(value("data-size")).toBe("0 octets");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(document.body.textContent).not.toContain("non décodable");
  });

  test("a start before the PMT is not said lost", async () => {
    covers("LOST.UI.01");
    renderPanel(engine(head("before_pmt")), 0);
    const group = await screen.findByTestId("data-group-lost");
    expect(group).toHaveTextContent("Début non lu");
    expect(group).not.toHaveTextContent("Début perdu");
  });

  test("another failure on a lost picture stays an error", async () => {
    covers("LOST.UI.01");
    const nav = engine(lostWhole());
    nav.transport.on("frame_data", () => ({ type: "io", kind: "truncated" }));
    renderPanel(nav, 0);
    expect((await screen.findAllByRole("alert"))[0]).toHaveTextContent("Le fichier a été tronqué");
  });

  test("the picture count says how many starts were not read", async () => {
    covers("LOST.UI.01");
    renderPanel(engine(head()), 6);
    await waitFor(() => expect(value("data-frames")).toBe("25, dont 4 au début non lu"));
  });

  for (const [why, said] of [
    ["capture_start", "commence au milieu de cette image"],
    ["before_pmt", "avant la table (PMT)"],
    ["nothing", "est perdue"],
    ["pes_start", "est perdu,"],
  ] as const) {
    test(`tracks of a ${why} picture say why none is attached`, async () => {
      covers("LOST.UI.01", "LOST.ANA.01");
      renderPanel(engine(head(why)), 0);
      transport();
      const note = await screen.findByTestId("data-tracks-start-lost");
      expect(note).toHaveTextContent(said);
      expect(note).toHaveTextContent("aucune unité des autres pistes ne lui est rattachée");
      expect(screen.queryByText(/Aucune autre piste/)).toBeNull();
    });
  }
});
