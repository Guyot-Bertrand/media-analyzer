// Sections Réseau, Espace de travail et OTT des réglages (Tâche 19 de M8a, UI.SET.01), et MP4
// (Tâche 7 de M8c, MP4.DECL.05). Le faux moteur suit le contrat réel : `settings` sans sections
// `network`, `workspace`, `ott`, `mp4` (défauts du moteur), `set_settings` rend la valeur gardée, `workspace_usage` et `empty_workspace` sans
// paramètre, `empty_workspace` refusé par une `ApiError::Workspace` tant qu'un contenu est ouvert.
// Chemins d'exemple sous `/home/demo` seulement.
import type { ApiError, CleanupSummary, Settings, SetSettingsRequest, WorkspaceUsageView } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState, type JSX } from "react";
import { afterEach, describe, expect, test, vi } from "vitest";
import type { Host } from "../../api/types";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";
import { buildSettings, draftOf } from "./model";
import { SettingsDialog, type SettingsSection } from "./SettingsDialog";

const GIB = 1024 * 1024 * 1024;
const MIB = 1024 * 1024;

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

function usage(over: Partial<WorkspaceUsageView> = {}): WorkspaceUsageView {
  return { used_bytes: Math.round(3.8 * GIB), max_bytes: 20 * GIB, free_disk_bytes: 120 * GIB, can_empty: true, ...over };
}

const BUSY: ApiError = { type: "workspace", message: { id: "store-workspace-busy", params: [] } };

/**
 * Moteur factice : réglages (écrits par `set_settings`), place occupée (`ws.usage`, relue à chaque
 * appel), vidage (`ws.empty` : bilan rendu, la place tombe à `ws.after`).
 */
function engine(initial: Settings = syntheticSettings()) {
  const state = {
    value: initial,
    usage: usage(),
    after: usage({ used_bytes: 0 }),
    empty: { removed_files: 12, freed_bytes: Math.round(3.8 * GIB) } as CleanupSummary | ApiError,
  };
  const t = new FakeTransport()
    .on("settings", () => state.value)
    .on("set_settings", (r) => {
      state.value = r.settings;
      return r.settings;
    })
    .on("workspace_usage", () => state.usage)
    .on("empty_workspace", () => {
      const out = state.empty;
      if (!("type" in out)) state.usage = state.after;
      return out;
    });
  return { t, state };
}

const writes = (t: FakeTransport): SetSettingsRequest[] =>
  t.calls.filter((c) => c.method === "set_settings").map((c) => c.request as SetSettingsRequest);
const callsOf = (t: FakeTransport, m: string): number => t.calls.filter((c) => c.method === m).length;

function Harness({ section }: { section: SettingsSection }): JSX.Element {
  const [open, setOpen] = useState(true);
  return (
    <>
      <button type="button">before</button>
      {open ? <SettingsDialog initialSection={section} onClose={() => setOpen(false)} /> : <span data-testid="closed" />}
    </>
  );
}

async function dialog(): Promise<HTMLElement> {
  const d = await screen.findByRole("dialog", { name: "Réglages" });
  await within(d).findByRole("tabpanel");
  return d;
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("network settings", () => {
  test("timeouts and retries have the engine defaults, are edited and bounded like the other numbers", async () => {
    covers("UI.SET.01", "NET.HTTP.04");
    const { t } = engine();
    renderWithApp(<Harness section="network" />, { transport: t });
    const d = await dialog();
    expect(within(d).getByRole("tab", { name: "Réseau" })).toHaveAttribute("aria-selected", "true");
    const connect = within(d).getByRole("textbox", { name: "Délai de connexion" });
    const read = within(d).getByRole("textbox", { name: "Délai de lecture" });
    const retries = within(d).getByRole("textbox", { name: "Reprises en cas d’échec" });
    // Défauts du moteur (section absente) : 3 s, 10 s, 2 reprises.
    expect(connect).toHaveValue("3000");
    expect(read).toHaveValue("10000");
    expect(retries).toHaveValue("2");
    // Bornes du contrat dites dans l'infobulle.
    expect(plain(connect.getAttribute("data-tip"))).toContain("de 100 à 60 000 ms");
    expect(plain(retries.getAttribute("data-tip"))).toContain("de 0 à 5");
    // Au-delà du type (u8), refusé à la saisie : rien n'est écrit.
    fireEvent.change(retries, { target: { value: "300" } });
    expect(retries).toHaveAttribute("aria-invalid", "true");
    fireEvent.change(read, { target: { value: "dix" } });
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    expect(await within(d).findByRole("alert")).toHaveTextContent("Corriger les champs signalés");
    expect(writes(t)).toEqual([]);
    fireEvent.change(connect, { target: { value: "5000" } });
    fireEvent.change(read, { target: { value: "20000" } });
    fireEvent.change(retries, { target: { value: "4" } });
    // Note du pied : prochaine ouverture d'une URL.
    expect(within(d).getByText(/S’applique à la prochaine ouverture d’une URL/)).toBeInTheDocument();
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)[0]?.settings.network).toEqual({
      connect_timeout_ms: 5000,
      read_timeout_ms: 20000,
      retries: 4,
      ca_file: null,
      insecure_tls: false,
    });
    // Les autres sections facultatives, inchangées, restent absentes.
    expect(writes(t)[0]?.settings).not.toHaveProperty("workspace");
    expect(writes(t)[0]?.settings).not.toHaveProperty("ott");
  });

  test("the CA file is picked among suggested folders and files, its path never logged", async () => {
    covers("UI.SET.01", "NET.TLS.01");
    const { t } = engine();
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    let fail = false;
    const host: Host = {
      ...fakeHost,
      complete: (prefix) => {
        if (fail) return Promise.reject(new Error(`ENOENT ${prefix}`));
        if (prefix === "/home/demo/l") return Promise.resolve([{ name: "lab", isDir: true }]);
        if (prefix === "/home/demo/lab/")
          return Promise.resolve([
            { name: "certs", isDir: true },
            { name: "packager-lab-ca.pem", isDir: false },
          ]);
        return Promise.resolve([]);
      },
    };
    renderWithApp(<Harness section="network" />, { transport: t, host });
    const d = await dialog();
    const ca = within(d).getByRole("combobox", { name: "Fichier de CA ou certificat" });
    expect(ca).toHaveValue("");
    expect(ca).toHaveAttribute("placeholder", "Autorités du système seulement");
    fireEvent.change(ca, { target: { value: "/home/demo/l" } });
    // Un dossier retenu relance la complétion.
    await within(d).findByRole("option", { name: "/home/demo/lab/" });
    fireEvent.keyDown(ca, { key: "ArrowDown" });
    fireEvent.keyDown(ca, { key: "Enter" });
    expect(ca).toHaveValue("/home/demo/lab/");
    const options = await within(d).findAllByRole("option");
    // Dossiers et fichiers proposés.
    expect(options.map((o) => o.textContent)).toEqual(["/home/demo/lab/certs/", "/home/demo/lab/packager-lab-ca.pem"]);
    fireEvent.click(options[1] as HTMLElement);
    expect(ca).toHaveValue("/home/demo/lab/packager-lab-ca.pem");
    // Un fichier retenu clôt la complétion ; Entrée n'a pas fermé le dialogue.
    expect(ca).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByTestId("closed")).toBeNull();
    // Complétion en échec : dite, journalisée sans le chemin saisi.
    fail = true;
    fireEvent.change(ca, { target: { value: "/home/demo/lab/packager-lab-ca.pem " } });
    expect(await within(d).findByText(/Dossiers proposés indisponibles/)).toBeInTheDocument();
    expect(error).toHaveBeenCalled();
    expect(JSON.stringify(error.mock.calls)).not.toContain("/home/demo");
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    // Saisie rangée sans blancs autour.
    expect(writes(t)[0]?.settings.network?.ca_file).toBe("/home/demo/lab/packager-lab-ca.pem");
  });

  test("ignoring certificate errors is off by default, never checked in bulk, and warns inline", async () => {
    covers("UI.SET.01", "NET.TLS.02");
    const { t } = engine();
    renderWithApp(<Harness section="network" />, { transport: t });
    const d = await dialog();
    const insecure = within(d).getByRole("checkbox", { name: "Ignorer les erreurs de certificat" });
    expect(insecure).not.toBeChecked();
    expect(within(d).queryByTestId("set-net-insecure-warn")).toBeNull();
    // Pas de « Tout cocher » dans Réseau : la case ne se coche jamais en bloc.
    expect(within(d).queryByTestId("settings-check-all")).toBeNull();
    fireEvent.click(insecure);
    const warn = within(d).getByRole("alert");
    expect(warn).toHaveAttribute("data-testid", "set-net-insecure-warn");
    expect(plain(warn.textContent)).toContain("La connexion HTTPS n’est plus vérifiée");
    expect(plain(warn.textContent)).toContain("« Certificat ignoré »");
    expect(insecure).toHaveAccessibleDescription(/La connexion HTTPS n’est plus vérifiée/);
    // Décochée : l'avertissement disparaît, le focus reste sur la case.
    insecure.focus();
    fireEvent.click(insecure);
    expect(within(d).queryByTestId("set-net-insecure-warn")).toBeNull();
    expect(insecure).toHaveFocus();
    // Cochée et appliquée : écrite telle quelle.
    fireEvent.click(insecure);
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)[0]?.settings.network?.insecure_tls).toBe(true);
  });

  test("« don't remember credentials in the recents » is an interface preference, off by default, applied by OK", async () => {
    covers("UI.SET.01", "UI.URL.01");
    const { t } = engine();
    const recent = [{ path: "https://u:p@cdn.example/a/master.m3u8?token=t0k", size: null, modifiedMs: null, openedAt: 1, kind: "url" as const }];
    const { store } = renderWithApp(<Harness section="network" />, { transport: t, prefs: { recent } });
    const d = await dialog();
    const forget = within(d).getByRole("checkbox", { name: "Ne pas mémoriser les identifiants dans les récents" });
    expect(forget).not.toBeChecked();
    expect(forget).toHaveAttribute("data-testid", "set-net-forget-credentials");
    expect(plain(forget.getAttribute("data-tip"))).toContain("chaîne de requête");
    fireEvent.click(forget);
    expect(forget).toBeChecked();
    // Rien d'appliqué avant OK.
    expect(store.getState().prefs.forgetUrlCredentials).toBe(false);
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    // Préférence de l'interface : le contrat du moteur ne change pas.
    expect(writes(t)).toEqual([]);
    expect(store.getState().prefs.forgetUrlCredentials).toBe(true);
    // Récents déjà gardés : `user:pass@` retiré, chaîne de requête gardée.
    expect(store.getState().prefs.recent.map((r) => r.path)).toEqual(["https://cdn.example/a/master.m3u8?token=t0k"]);
  });

  test("settings opened over absent sections and closed with OK write nothing", async () => {
    covers("UI.SET.01");
    const { t } = engine();
    renderWithApp(<Harness section="network" />, { transport: t });
    const d = await dialog();
    fireEvent.click(within(d).getByRole("tab", { name: "OTT" }));
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)).toEqual([]);
  });
});

describe("workspace settings", () => {
  test("space used is shown in Gio or Mio against the maximum size, read again when the applied maximum changes", async () => {
    covers("UI.SET.01", "WORK.MAX.01");
    const { t, state } = engine();
    const { store } = renderWithApp(<Harness section="workspace" />, { transport: t, state: { settings: syntheticSettings() } });
    const d = await dialog();
    // Dossier de travail venu de Journaux.
    expect(within(d).getByRole("combobox", { name: "Dossier de travail" })).toBeInTheDocument();
    const used = await within(d).findByTestId("set-ws-used");
    expect(plain(used.textContent)).toBe("3,8 Gio sur 20 Gio");
    // Espace insécable avant l'unité.
    expect(used.textContent).toContain("3,8\u00a0Gio");
    const meter = within(d).getByRole("meter", { name: "Place occupée" });
    expect(meter).toHaveAttribute("aria-valuenow", "19");
    expect(plain(within(d).getByTestId("set-ws-usage").textContent)).toContain("120 Gio libres sur le disque");
    // Taille maximale : défaut 20 480 Mio, soit 20 Gio.
    const max = within(d).getByRole("textbox", { name: "Taille maximale" });
    expect(max).toHaveValue("20480");
    expect(plain(within(d).getByTestId("set-ws-max-hint").textContent)).toBe("soit 20 Gio");
    expect(plain(max.getAttribute("data-tip"))).toContain("de 1 024 à 1 048 576 Mio");
    fireEvent.change(max, { target: { value: "2048" } });
    expect(plain(within(d).getByTestId("set-ws-max-hint").textContent)).toBe("soit 2 Gio");
    // Place sous le Gio : en Mio.
    state.usage = usage({ used_bytes: 612 * MIB, max_bytes: 2 * GIB });
    const reads = callsOf(t, "workspace_usage");
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    await waitFor(() => expect(writes(t)).toHaveLength(1));
    expect(writes(t)[0]?.settings.workspace).toEqual({ max_size_mib: 2048 });
    expect(store.getState().settings?.workspace?.max_size_mib).toBe(2048);
    // Borne appliquée aussitôt par le moteur : la place occupée est relue.
    await waitFor(() => expect(plain(within(d).getByTestId("set-ws-used").textContent)).toBe("612 Mio sur 2 Gio"));
    expect(callsOf(t, "workspace_usage")).toBeGreaterThan(reads);
  });

  test("empty is refused while a content is open: aria-disabled, reason said, nothing asked", async () => {
    covers("UI.SET.01", "WORK.EMPTY.01");
    const { t, state } = engine();
    state.usage = usage({ can_empty: false });
    renderWithApp(<Harness section="workspace" />, { transport: t });
    const d = await dialog();
    const button = within(d).getByRole("button", { name: "Vider l’espace de travail…" });
    await waitFor(() => expect(button).toHaveAttribute("aria-disabled", "true"));
    // Bouton jamais `disabled` : il garde le focus et dit sa raison.
    expect(button).not.toBeDisabled();
    expect(button).toHaveAccessibleDescription("Indisponible : un contenu est ouvert. Fermez-le d’abord.".replace(" :", "\u00a0:"));
    expect(within(d).getByTestId("set-ws-empty-busy")).toBeVisible();
    button.focus();
    fireEvent.click(button);
    expect(within(d).queryByTestId("set-ws-confirm")).toBeNull();
    expect(callsOf(t, "empty_workspace")).toBe(0);
    expect(button).toHaveFocus();
  });

  test("empty asks for confirmation, Escape cancels it only, then empties and reads the space used again", async () => {
    covers("UI.SET.01", "WORK.EMPTY.01");
    const { t } = engine();
    renderWithApp(<Harness section="workspace" />, { transport: t });
    const d = await dialog();
    await within(d).findByTestId("set-ws-used");
    const button = within(d).getByRole("button", { name: "Vider l’espace de travail…" });
    expect(button).not.toHaveAttribute("aria-disabled");
    expect(button).toHaveAttribute("aria-expanded", "false");
    button.focus();
    fireEvent.click(button);
    // Confirmation en ligne : taille dite, focus sur « Annuler ».
    const confirm = within(d).getByRole("group", { name: "Confirmer le vidage de l’espace de travail" });
    expect(plain(confirm.textContent)).toContain("Supprimer 3,8 Gio de bases et de segments ?");
    expect(button).toHaveAttribute("aria-expanded", "true");
    expect(within(confirm).getByRole("button", { name: "Annuler" })).toHaveFocus();
    // Échap : la confirmation se ferme, pas les réglages ; focus rendu au bouton.
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Escape" });
    expect(within(d).queryByTestId("set-ws-confirm")).toBeNull();
    expect(screen.queryByTestId("closed")).toBeNull();
    expect(button).toHaveFocus();
    expect(callsOf(t, "empty_workspace")).toBe(0);
    // Confirmé : vidé, bilan dit, place relue, focus sur le bouton.
    const reads = callsOf(t, "workspace_usage");
    fireEvent.click(button);
    fireEvent.click(within(d).getByTestId("set-ws-confirm-yes"));
    expect(button).toHaveFocus();
    const done = await within(d).findByTestId("set-ws-emptied");
    expect(plain(done.textContent)).toBe("Espace de travail vidé : 12 fichiers supprimés, 3,8 Gio libérés");
    await waitFor(() => expect(plain(within(d).getByTestId("set-ws-used").textContent)).toBe("0 Mio sur 20 Gio"));
    expect(callsOf(t, "workspace_usage")).toBe(reads + 1);
    expect(t.calls.find((c) => c.method === "empty_workspace")?.request).toEqual({});
    expect(button).toHaveFocus();
    // Rien d'autre n'a été écrit.
    expect(writes(t)).toEqual([]);
  });

  test("a refusal of the engine is said and the space used is read again", async () => {
    covers("WORK.EMPTY.01");
    const { t, state } = engine();
    state.empty = BUSY;
    renderWithApp(<Harness section="workspace" />, { transport: t });
    const d = await dialog();
    await within(d).findByTestId("set-ws-used");
    const reads = callsOf(t, "workspace_usage");
    // Contenu ouvert entre la lecture et le vidage : le moteur refuse.
    state.usage = usage({ can_empty: false });
    fireEvent.click(within(d).getByRole("button", { name: "Vider l’espace de travail…" }));
    fireEvent.click(within(d).getByTestId("set-ws-confirm-yes"));
    const failed = await within(d).findByTestId("set-ws-empty-failed");
    expect(failed).toHaveAttribute("role", "alert");
    expect(plain(failed.textContent)).toMatch(/^Espace de travail non vidé : /);
    await waitFor(() => expect(within(d).getByRole("button", { name: "Vider l’espace de travail…" })).toHaveAttribute("aria-disabled", "true"));
    expect(callsOf(t, "workspace_usage")).toBe(reads + 1);
  });

  test("a stale space-used answer from a closed section is ignored", async () => {
    covers("WORK.MAX.01");
    const { t } = engine();
    // Première lecture lente, la suivante immédiate.
    let release: (v: WorkspaceUsageView) => void = () => undefined;
    let first = true;
    t.on("workspace_usage", () => {
      if (!first) return usage({ used_bytes: 5 * GIB });
      first = false;
      return new Promise<WorkspaceUsageView>((r) => {
        release = r;
      });
    });
    renderWithApp(<Harness section="workspace" />, { transport: t });
    const d = await dialog();
    fireEvent.click(within(d).getByRole("tab", { name: "OTT" }));
    fireEvent.click(within(d).getByRole("tab", { name: "Espace de travail" }));
    await waitFor(() => expect(plain(within(d).getByTestId("set-ws-used").textContent)).toBe("5 Gio sur 20 Gio"));
    await act(async () => {
      release(usage({ used_bytes: 1 * GIB }));
      await Promise.resolve();
    });
    expect(plain(within(d).getByTestId("set-ws-used").textContent)).toBe("5 Gio sur 20 Gio");
  });
});

describe("ott settings", () => {
  test("reconstruction is checked by default and the segment alignment tolerance is its own setting (0 = auto)", async () => {
    covers("UI.SET.01", "HLS.RECON.04", "HLS.CHECK.07");
    const { t } = engine();
    renderWithApp(<Harness section="ott" />, { transport: t });
    const d = await dialog();
    const recon = within(d).getByRole("checkbox", { name: "Reconstituer les segments non listés d’un direct" });
    expect(recon).toBeChecked();
    const tol = within(d).getByRole("textbox", { name: "Tolérance de l’alignement des segments" });
    expect(tol).toHaveValue("0");
    // Libellé et note distincts de l'alignement des pistes d'une image.
    expect(within(d).getByRole("group", { name: "Alignement des segments entre variantes" })).toBeInTheDocument();
    expect(tol).toHaveAccessibleDescription(/0\s:\sautomatique.*sans rapport avec l’alignement des pistes d’un programme sur une image/);
    expect(plain(tol.getAttribute("data-tip"))).toContain("de 0 à 1 000 ms");
    // « Tout cocher » ne porte que la reconstitution.
    const all = within(d).getByTestId("settings-check-all");
    expect(all).toBeChecked();
    fireEvent.click(all);
    expect(recon).not.toBeChecked();
    fireEvent.change(tol, { target: { value: "40" } });
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)[0]?.settings.ott).toEqual({ reconstruct: false, align_tolerance_ms: 40 });
    expect(writes(t)[0]?.settings).not.toHaveProperty("network");
  });

  test("a section present in the settings keeps its values; brought back to defaults it is still written", () => {
    covers("UI.SET.01", "HLS.RECON.04");
    const base: Settings = { ...syntheticSettings(), ott: { reconstruct: false, align_tolerance_ms: 25 } };
    const prefs = { density: "compact", themeFollowsSystem: false, syntaxHex: false, forgetUrlCredentials: false } as const;
    const d = draftOf(base, prefs);
    expect(d.numbers.align_tolerance_ms).toBe("25");
    const edited = { ...d, settings: { ...d.settings, ott: { reconstruct: true, align_tolerance_ms: 25 } }, numbers: { ...d.numbers, align_tolerance_ms: "0" } };
    expect(buildSettings(edited, base)?.ott).toEqual({ reconstruct: true, align_tolerance_ms: 0 });
    // Section absente, laissée aux défauts : toujours absente ; `null` gardé `null`.
    const none = draftOf({ ...syntheticSettings(), network: null }, prefs);
    const built = buildSettings(none, { ...syntheticSettings(), network: null });
    expect(built?.network).toBeNull();
    expect(built).not.toHaveProperty("ott");
  });
});

describe("mp4 settings", () => {
  test("the declared bit rate tolerance defaults to 10 %, is bounded by the contract and read at the next open", async () => {
    covers("UI.SET.01", "MP4.DECL.05");
    const { t } = engine();
    renderWithApp(<Harness section="mp4" />, { transport: t });
    const d = await dialog();
    expect(within(d).getByRole("tab", { name: "MP4" })).toHaveAttribute("aria-selected", "true");
    const tol = within(d).getByRole("textbox", { name: "Tolérance des débits déclarés" });
    // Défaut du moteur (section absente).
    expect(tol).toHaveValue("10");
    expect(within(d).getByRole("group", { name: "Débits déclarés" })).toBeInTheDocument();
    expect(plain(tol.getAttribute("data-tip"))).toContain("de 1 à 100 %");
    expect(tol).toHaveAccessibleDescription(/prochaine ouverture d’un fichier/);
    // Aucune case : pas de « Tout cocher ».
    expect(within(d).queryByTestId("settings-check-all")).toBeNull();
    // Au-delà du type (u8), refusé à la saisie.
    fireEvent.change(tol, { target: { value: "300" } });
    expect(tol).toHaveAttribute("aria-invalid", "true");
    fireEvent.change(tol, { target: { value: "5" } });
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)[0]?.settings.mp4).toEqual({ bitrate_tolerance_pct: 5 });
    expect(writes(t)[0]?.settings).not.toHaveProperty("ott");
  });

  test("the tolerance refuses what is outside u8 (256, abc) and accepts 0 and 101, which the engine clamps", async () => {
    covers("UI.SET.01", "MP4.DECL.05");
    const { t } = engine();
    renderWithApp(<Harness section="mp4" />, { transport: t });
    const d = await dialog();
    const tol = within(d).getByRole("textbox", { name: "Tolérance des débits déclarés" });
    for (const bad of ["256", "abc"]) {
      fireEvent.change(tol, { target: { value: bad } });
      expect(tol, bad).toHaveAttribute("aria-invalid", "true");
    }
    for (const ok of ["0", "101"]) {
      fireEvent.change(tol, { target: { value: ok } });
      expect(tol, ok).not.toHaveAttribute("aria-invalid", "true");
    }
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)[0]?.settings.mp4).toEqual({ bitrate_tolerance_pct: 101 });
  });

  test("left at its default, the mp4 section stays absent", () => {
    covers("UI.SET.01", "MP4.DECL.05");
    const prefs = { density: "compact", themeFollowsSystem: false, syntaxHex: false, forgetUrlCredentials: false } as const;
    const base = syntheticSettings();
    const built = buildSettings(draftOf(base, prefs), base);
    expect(built).not.toHaveProperty("mp4");
    const set: Settings = { ...base, mp4: { bitrate_tolerance_pct: 25 } };
    expect(draftOf(set, prefs).numbers.bitrate_tolerance_pct).toBe("25");
  });
});
