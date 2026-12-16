import { act } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { TransportFailure } from "../api/errors";
import type { Host, HostInfo } from "../api/types";
import { fakeHost, renderWithApp } from "../test/render";
import { useHostInfoLoader } from "./context";

function Loader(): null {
  useHostInfoLoader();
  return null;
}

/** Hôte dont chaque lecture de `info` attend que le test la règle. */
function controlledHost(): { host: Host; answer: (i: number, r: HostInfo | Error) => Promise<void>; asked: () => number } {
  const settle: ((r: HostInfo | Error) => void)[] = [];
  const host: Host = {
    ...fakeHost,
    info: () =>
      new Promise<HostInfo>((resolve, reject) => {
        settle.push((r) => (r instanceof Error ? reject(r) : resolve(r)));
      }),
  };
  return {
    host,
    asked: () => settle.length,
    answer: (i, r) =>
      act(async () => {
        settle[i]?.(r);
        await Promise.resolve();
        await Promise.resolve();
      }),
  };
}

const info = (version: string): HostInfo => ({ version, mode: "serve", token: false });

describe("host info loader", () => {
  test("host_info_read_in_flight_across_a_loss_is_read_again", async () => {
    const h = controlledHost();
    const { store } = renderWithApp(<Loader />, { host: h.host, state: { connection: "up" } });
    expect(h.asked()).toBe(1);
    await h.answer(0, info("1.0.0"));
    expect(store.getState().hostInfo?.version).toBe("1.0.0");

    // Coupure puis retour : relecture ; nouvelle coupure et retour pendant qu'elle est en vol.
    act(() => store.setState({ connection: "down" }));
    act(() => store.setState({ connection: "up" }));
    expect(h.asked()).toBe(2);
    act(() => store.setState({ connection: "down" }));
    act(() => store.setState({ connection: "up" }));
    expect(h.asked()).toBe(2);
    // La réponse partie avant la 2e coupure ne vaut pas pour l'hôte revenu : relue aussitôt.
    await h.answer(1, info("1.0.0"));
    expect(h.asked()).toBe(3);
    await h.answer(2, info("2.0.0"));
    expect(store.getState().hostInfo?.version).toBe("2.0.0");

    // Même chose quand la relecture en vol échoue.
    act(() => store.setState({ connection: "down" }));
    act(() => store.setState({ connection: "up" }));
    expect(h.asked()).toBe(4);
    act(() => store.setState({ connection: "down" }));
    act(() => store.setState({ connection: "up" }));
    await h.answer(3, new TransportFailure("disconnected", "pont relancé"));
    expect(h.asked()).toBe(5);
    await h.answer(4, info("3.0.0"));
    expect(store.getState().hostInfo?.version).toBe("3.0.0");

    // Échec sans coupure pendant la lecture : aucune boucle, relu au prochain retour.
    act(() => store.setState({ connection: "down" }));
    act(() => store.setState({ connection: "up" }));
    expect(h.asked()).toBe(6);
    await h.answer(5, new TransportFailure("disconnected", "coupé"));
    expect(h.asked()).toBe(6);
    act(() => store.setState({ connection: "down" }));
    act(() => store.setState({ connection: "up" }));
    expect(h.asked()).toBe(7);
  });

  // Revue de la Tâche 10 de M6b : une lecture en vol au démontage ne relance rien une fois réglée,
  // même si une perte l'a traversée et que la connexion est revenue.
  test("host_info_read_is_not_relaunched_after_unmount", async () => {
    const h = controlledHost();
    const { store, unmount } = renderWithApp(<Loader />, { host: h.host, state: { connection: "up" } });
    expect(h.asked()).toBe(1);
    act(() => store.setState({ connection: "down" }));
    act(() => store.setState({ connection: "up" }));
    expect(h.asked()).toBe(1);
    unmount();
    await h.answer(0, info("1.0.0"));
    expect(h.asked()).toBe(1);
  });

  test("first host info read failed across a loss is read again", async () => {
    const h = controlledHost();
    const { store } = renderWithApp(<Loader />, { host: h.host, state: { connection: "up" } });
    expect(h.asked()).toBe(1);
    act(() => store.setState({ connection: "down" }));
    act(() => store.setState({ connection: "up" }));
    await h.answer(0, new TransportFailure("disconnected", "pont absent"));
    expect(h.asked()).toBe(2);
    await h.answer(1, info("1.0.0"));
    expect(store.getState().hostInfo?.version).toBe("1.0.0");
  });
});
