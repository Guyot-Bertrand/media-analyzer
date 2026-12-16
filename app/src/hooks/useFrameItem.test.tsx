import { act, screen, waitFor } from "@testing-library/react";
import type { JSX } from "react";
import { describe, expect, test } from "vitest";
import { FakeTransport } from "../test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../test/fixtures/syntheticEngine";
import { syntheticFrameItem } from "../test/fixtures/syntheticNav";
import { renderWithApp } from "../test/render";
import { useFrameItem } from "./useFrameItem";

function Probe({ presIdx }: { presIdx: number }): JSX.Element {
  const { item, missing } = useFrameItem({ session: 1, video: SYNTHETIC_VIDEO }, presIdx);
  return <span data-testid="probe">{item !== null ? `image ${item.pres_idx}` : (missing ?? "loading")}</span>;
}

/** Laisse passer les promesses en attente (microtâches), sans délai d'horloge. */
async function settle(): Promise<void> {
  for (let i = 0; i < 20; i += 1) {
    await Promise.resolve();
  }
}

describe("useFrameItem", () => {
  test("frame_item_does_not_reread_window", async () => {
    let indexed = false;
    const t = new FakeTransport().on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        video: r.video,
        mode: r.mode,
        published: indexed ? 31 : 25,
        items: indexed ? [syntheticFrameItem(r.pres_idx)] : [syntheticFrameItem(24)],
      },
    }));
    const reads = (): number => t.calls.filter((c) => c.method === "frames_window").length;
    const { store } = renderWithApp(<Probe presIdx={30} />, {
      transport: t,
      state: {
        sessionId: 1,
        session: syntheticReadySession(),
        published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      },
    });
    await waitFor(() => expect(screen.getByTestId("probe")).toHaveTextContent("waiting"));
    expect(reads()).toBe(1);
    // L'index avance : la fenêtre est relue une fois, et l'image attendue y apparaît.
    indexed = true;
    act(() => store.setState({ published: [{ video: SYNTHETIC_VIDEO, published: 31 }] }));
    await waitFor(() => expect(screen.getByTestId("probe")).toHaveTextContent("image 30"));
    await act(settle);
    // Aucune relecture de plus une fois l'image trouvée.
    expect(reads()).toBe(2);
    expect(screen.getByTestId("probe")).toHaveTextContent("image 30");
  });

  // Revue de la Tâche 10 de M6b : à l'entrée en attente, la fenêtre lue connaît déjà ses images
  // publiées ; un compte du magasin en retard sur elle (ou égal) ne la fait pas relire, seul un
  // index qui la dépasse.
  test("frame_item_rereads_only_when_the_index_passes_the_window", async () => {
    const t = new FakeTransport().on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 25, items: [syntheticFrameItem(24)] },
    }));
    const reads = (): number => t.calls.filter((c) => c.method === "frames_window").length;
    const { store } = renderWithApp(<Probe presIdx={30} />, {
      transport: t,
      state: {
        sessionId: 1,
        session: syntheticReadySession(),
        published: [{ video: SYNTHETIC_VIDEO, published: 20 }],
      },
    });
    await waitFor(() => expect(screen.getByTestId("probe")).toHaveTextContent("waiting"));
    await act(settle);
    expect(reads()).toBe(1);
    act(() => store.setState({ published: [{ video: SYNTHETIC_VIDEO, published: 25 }] }));
    await act(settle);
    expect(reads()).toBe(1);
    act(() => store.setState({ published: [] }));
    await act(settle);
    expect(reads()).toBe(1);
    act(() => store.setState({ published: [{ video: SYNTHETIC_VIDEO, published: 26 }] }));
    await waitFor(() => expect(reads()).toBe(2));
    expect(screen.getByTestId("probe")).toHaveTextContent("waiting");
  });
});
