// Marque « certificat ignoré » de la barre d'état (NET.TLS.02) : après un `TlsInsecure` de la
// session, une seule marque, les hôtes sans doublon en infobulle ; rien pour une autre session ; une
// nouvelle session repart sans marque. Pastille des URL récentes ouvertes ainsi (Tâche 15).
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticOpeningSession, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { OpenUrlDialog } from "../OpenUrlDialog/OpenUrlDialog";
import { StatusBar } from "./StatusBar";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

test("a TlsInsecure event shows one « certificate ignored » mark, hosts in its tooltip without duplicates", () => {
  covers("NET.TLS.02");
  const transport = new FakeTransport();
  renderWithApp(<StatusBar />, { transport, state: { connection: "up", sessionId: 1, session: syntheticReadySession(1) } });
  expect(screen.queryByTestId("status-cert-ignored")).toBeNull();
  // Le moteur peut redire un hôte (plusieurs raisons, autre client) : une marque, un hôte.
  act(() => {
    transport.emit({ type: "tls_insecure", session: 1, host: "packager-lab.local" });
    transport.emit({ type: "tls_insecure", session: 1, host: "packager-lab.local" });
  });
  const mark = screen.getByTestId("status-cert-ignored");
  expect(mark).toHaveTextContent("Certificat ignoré");
  expect(mark).toHaveAttribute("tabindex", "0");
  expect(plain(mark.getAttribute("data-tip"))).toBe(
    "Hôte ouvert malgré une erreur de certificat (« Ignorer les erreurs de certificat », Réglages › Réseau) : packager-lab.local",
  );
  // Un autre hôte de la même session (CDN des segments) : toujours une marque, les deux hôtes.
  act(() => transport.emit({ type: "tls_insecure", session: 1, host: "cdn.lab" }));
  expect(screen.getAllByTestId("status-cert-ignored")).toHaveLength(1);
  expect(plain(screen.getByTestId("status-cert-ignored").getAttribute("data-tip"))).toContain(": packager-lab.local, cdn.lab");
});

test("an event of another session is ignored and a new session starts without the mark", () => {
  covers("NET.TLS.02");
  const transport = new FakeTransport().on("session", () => syntheticOpeningSession(3));
  renderWithApp(<StatusBar />, { transport, state: { connection: "up", sessionId: 2, session: syntheticReadySession(2) } });
  act(() => transport.emit({ type: "tls_insecure", session: 1, host: "old.lab" }));
  expect(screen.queryByTestId("status-cert-ignored")).toBeNull();
  act(() => transport.emit({ type: "tls_insecure", session: 2, host: "packager-lab.local" }));
  expect(screen.getByTestId("status-cert-ignored")).toBeInTheDocument();
  // Nouvelle session (autre fichier, ou variante : le moteur y redit ses hôtes).
  act(() => transport.emit({ type: "session", session: 3, state: "opening", error: null }));
  expect(screen.queryByTestId("status-cert-ignored")).toBeNull();
});

test("a recent URL opened with an ignored certificate carries the pill in « Open URL »", async () => {
  covers("NET.TLS.02", "UI.URL.01");
  renderWithApp(
    <OpenUrlDialog
      recents={[
        { path: "https://packager-lab.local/live/master.m3u8", size: null, modifiedMs: null, openedAt: 2, kind: "url", insecureTls: true },
        { path: "https://vod.lab/index.m3u8", size: null, modifiedMs: null, openedAt: 1, kind: "url" },
      ]}
      onOpen={() => undefined}
      onClose={() => undefined}
    />,
  );
  const rows = screen.getAllByTestId("open-url-recent");
  expect(rows[0]).toHaveTextContent("certificat ignoré");
  expect(rows[1]).not.toHaveTextContent("certificat ignoré");
  fireEvent.focus(rows[0] as HTMLElement);
  await waitFor(() => expect(plain(rows[0]?.getAttribute("data-tip"))).toContain("Dernière ouverture avec « Ignorer les erreurs de certificat »"));
});
