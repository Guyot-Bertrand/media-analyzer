import type { FormatChoice, Session } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { App } from "../../App";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { extensionOf } from "./FormatChoiceDialog";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

function needsFormat(session: number, suggested: FormatChoice | null): Session {
  return { session, state: "needs_format", file: null, error: null, suggested };
}

/** Saisie d'un chemin dans le dialogue d'ouverture, puis Entrée. */
function typePath(path: string): void {
  fireEvent.click(screen.getByTestId("welcome-open"));
  const field = screen.getByTestId("open-path");
  fireEvent.change(field, { target: { value: path } });
  fireEvent.keyDown(field, { key: "Enter" });
}

describe("format choice", () => {
  test("needs format dialog offers the four formats and can remember the extension", async () => {
    let next = 3;
    const transport = new FakeTransport().on("open", () => next++).on("close", () => null);
    const { store } = renderWithApp(<App />, { transport, state: { settings: syntheticSettings() } });
    const opens = () => transport.calls.filter((c) => c.method === "open").map((c) => c.request);

    // Extension inconnue : le moteur rend `needs_format` avec le format reconnu (MPEG-2 TS).
    typePath("/data/clip.xyz");
    await waitFor(() => expect(opens()).toEqual([{ path: "/data/clip.xyz" }]));
    act(() => store.setState({ sessionId: 3, session: needsFormat(3, "ts") }));
    const dialog = await screen.findByRole("dialog", { name: "Choisir le format du fichier" });
    expect(screen.getByTestId("welcome")).toHaveAttribute("inert");
    expect(dialog).toHaveTextContent("/data/clip.xyz");
    expect(dialog).toHaveTextContent("L’extension « .xyz » n’est pas reconnue");
    expect(within(dialog).getByTestId("format-detected")).toHaveTextContent(
      "Format reconnu dans le contenu : MPEG-2 TS",
    );
    const formats = within(within(dialog).getByRole("radiogroup", { name: "Format du fichier" })).getAllByRole("radio");
    expect(formats.map((r) => r.closest("label")?.textContent)).toEqual([
      "MPEG-2 TS",
      "H.264/AVC",
      "H.265/HEVC",
      "MPEG-2 Video",
    ]);
    const ts = within(dialog).getByRole("radio", { name: "MPEG-2 TS" });
    expect(ts).toBeChecked();
    expect(ts).toHaveFocus();
    const remember = within(dialog).getByRole("checkbox", {
      name: /^Toujours ouvrir les fichiers «\s\.xyz\s» dans ce format$/,
    });
    expect(remember).toBeChecked();
    // « MPEG-2 TS », association mémorisée : le moteur ouvre et l'écrit dans `formats.extensions`.
    fireEvent.click(within(dialog).getByRole("button", { name: "Ouvrir" }));
    await waitFor(() =>
      expect(opens().at(-1)).toEqual({ path: "/data/clip.xyz", format: "ts", remember: true }),
    );
    expect(screen.queryByTestId("format-dialog")).toBeNull();

    // Aucun format reconnu : rien n'est choisi d'avance ; H.264, sans mémoriser.
    act(() => store.setState({ sessionId: 4, session: needsFormat(4, null) }));
    const second = await screen.findByTestId("format-dialog");
    expect(within(second).getByTestId("format-detected")).toHaveTextContent("Aucun format reconnu dans le contenu.");
    for (const r of within(second).getAllByRole("radio")) expect(r).not.toBeChecked();
    const open = within(second).getByRole("button", { name: "Ouvrir" });
    expect(open).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(open);
    expect(opens()).toHaveLength(2);
    fireEvent.click(within(second).getByRole("radio", { name: "H.264/AVC" }));
    fireEvent.click(within(second).getByRole("checkbox"));
    fireEvent.click(open);
    await waitFor(() =>
      expect(opens().at(-1)).toEqual({ path: "/data/clip.xyz", format: "h264", remember: false }),
    );

    // Échap : rien n'est ouvert, la session « format à choisir » est fermée, l'accueil reprend.
    act(() => store.setState({ sessionId: 5, session: needsFormat(5, "hevc") }));
    const third = await screen.findByTestId("format-dialog");
    expect(within(third).getByRole("radio", { name: "H.265/HEVC" })).toBeChecked();
    fireEvent.keyDown(third, { key: "Escape" });
    expect(screen.queryByTestId("format-dialog")).toBeNull();
    await waitFor(() => expect(transport.calls).toContainEqual({ method: "close", request: { session: 5 } }));
    expect(opens()).toHaveLength(3);
    expect(screen.getByTestId("welcome")).not.toHaveAttribute("inert");
    expect(screen.getByTestId("welcome-open")).toHaveFocus();
  });

  test("a file name ending with a dot has no extension: nothing is remembered and the file opens", async () => {
    let next = 3;
    const transport = new FakeTransport().on("open", () => next++).on("close", () => null);
    const { store } = renderWithApp(<App />, { transport, state: { settings: syntheticSettings() } });
    const opens = () => transport.calls.filter((c) => c.method === "open").map((c) => c.request);
    typePath("/data/a.");
    await waitFor(() => expect(opens()).toEqual([{ path: "/data/a." }]));
    act(() => store.setState({ sessionId: 3, session: needsFormat(3, "ts") }));
    const dialog = await screen.findByTestId("format-dialog");
    // Extension vide : aucune case « Toujours ouvrir… ».
    expect(within(dialog).queryByRole("checkbox")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Ouvrir" }));
    await waitFor(() => expect(opens().at(-1)).toEqual({ path: "/data/a.", format: "ts", remember: false }));
    expect(screen.queryByTestId("format-dialog")).toBeNull();
  });

  test("format learnt after the dialog shows is proposed", async () => {
    const transport = new FakeTransport().on("open", () => 2);
    const { store } = renderWithApp(<App />, { transport, state: { settings: syntheticSettings() } });
    typePath("/data/clip.vid");
    await waitFor(() => expect(transport.calls.some((c) => c.method === "open")).toBe(true));
    // Événement `needs_format` d'abord, format reconnu à la relecture de la session.
    act(() => store.setState({ sessionId: 2, session: needsFormat(2, null) }));
    const dialog = await screen.findByTestId("format-dialog");
    act(() => store.setState({ session: needsFormat(2, "mpeg2") }));
    expect(within(dialog).getByRole("radio", { name: "MPEG-2 Video" })).toBeChecked();
  });

  test("extension label is taken from the file name only", () => {
    expect(extensionOf("/data/clip.XYZ")).toBe(".XYZ");
    expect(extensionOf("/data.d/clip")).toBe("");
    expect(extensionOf("/data/.hidden")).toBe("");
    expect(extensionOf("/data/clip.")).toBe("");
  });
});
