import { JUMP_GOPS_MAX, JUMP_GOPS_MIN, type Settings, type SetSettingsRequest } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState, type JSX } from "react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { AppLocale } from "../../App";
import type { Host } from "../../api/types";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { syntheticReportEngine } from "../../test/fixtures/syntheticReport";
import { fakeHost, renderWithApp } from "../../test/render";
import { useTheme } from "../../theme";
import { ReportTable } from "../ReportTable/ReportTable";
import { SettingsDialog, type SettingsSection } from "./SettingsDialog";

/** Moteur factice : `settings` rend `engine.value`, `set_settings` l'écrit (valeur gardée rendue). */
function settingsEngine(initial: Settings = syntheticSettings(), t: FakeTransport = new FakeTransport()) {
  const engine = { value: initial };
  t.on("settings", () => engine.value).on("set_settings", (r) => {
    engine.value = r.settings;
    return r.settings;
  });
  return { t, engine };
}

const writes = (t: FakeTransport): SetSettingsRequest[] =>
  t.calls.filter((c) => c.method === "set_settings").map((c) => c.request as SetSettingsRequest);

/** Dialogue des réglages ouvert sur `section`, refermable (`closed` dit sa fermeture). */
function Harness({
  section,
  theme = false,
  closedFirst = false,
}: {
  section?: SettingsSection;
  theme?: boolean;
  /** Fermé au départ, ouvert par le bouton « before » (qui reprend le focus à la fermeture). */
  closedFirst?: boolean;
}): JSX.Element {
  const [open, setOpen] = useState(!closedFirst);
  return (
    <>
      {theme && <Themed />}
      <button type="button" onClick={() => setOpen(true)}>
        before
      </button>
      {open ? (
        <SettingsDialog {...(section === undefined ? {} : { initialSection: section })} onClose={() => setOpen(false)} />
      ) : (
        <span data-testid="closed" />
      )}
    </>
  );
}

function Themed(): null {
  useTheme();
  return null;
}

async function dialog(): Promise<HTMLElement> {
  const d = await screen.findByRole("dialog", { name: "Réglages" });
  // Réglages relus à l'ouverture : le contenu de la section apparaît.
  await within(d).findByRole("tabpanel");
  return d;
}

function radio(d: HTMLElement, group: string, name: string): HTMLElement {
  return within(within(d).getByRole("radiogroup", { name: group })).getByRole("radio", { name });
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("settings dialog", () => {
  test("check all toggles every indicator of the section", async () => {
    covers("SET.PANEL.01");
    const { t } = settingsEngine();
    renderWithApp(<Harness section="tr101290" />, { transport: t });
    const d = await dialog();
    expect(within(d).getByRole("tab", { name: "TS / TR 101 290" })).toHaveAttribute("aria-selected", "true");
    const indicators = within(d).getAllByTestId(/^set-ind-/);
    expect(indicators).toHaveLength(13);
    // Réglages de départ : 1.1 à 2.2 actifs, 2.3a à 2.6 non.
    expect(indicators.filter((c) => (c as HTMLInputElement).checked)).toHaveLength(8);
    const all = within(d).getByRole("checkbox", { name: "Tout cocher" });
    expect(all).not.toBeChecked();
    fireEvent.click(all);
    expect(indicators.every((c) => (c as HTMLInputElement).checked)).toBe(true);
    expect(all).toBeChecked();
    fireEvent.click(all);
    expect(indicators.some((c) => (c as HTMLInputElement).checked)).toBe(false);
    // TEI n'est pas un indicateur : « Tout cocher » n'y touche pas.
    expect(within(d).getByRole("checkbox", { name: /transport_error_indicator/ })).not.toBeChecked();
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    await waitFor(() => expect(writes(t)).toHaveLength(1));
    expect(writes(t)[0]?.settings.tr101290.enabled).toEqual([]);
    expect(writes(t)[0]?.settings.tr101290.ignore_tei).toBe(false);
  });

  test("theme change applies to the whole interface at once", async () => {
    covers("SET.DISPLAY.01");
    const { t } = settingsEngine();
    const { store } = renderWithApp(<Harness section="display" theme />, { transport: t, state: { settings: syntheticSettings() } });
    const d = await dialog();
    expect(document.documentElement.dataset["theme"]).toBe("dark");
    fireEvent.click(radio(d, "Thème", "Clair"));
    // Pas avant l'application.
    expect(document.documentElement.dataset["theme"]).toBe("dark");
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    await waitFor(() => expect(document.documentElement.dataset["theme"]).toBe("light"));
    expect(writes(t).at(-1)?.settings.ui.theme).toBe("light");
    expect(store.getState().prefs.themeFollowsSystem).toBe(false);
    // « Système » : préférence de l'interface, le thème du système (sombre ici) s'applique.
    const matchMedia = vi.fn(() => ({ matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }));
    vi.stubGlobal("matchMedia", matchMedia);
    try {
      fireEvent.click(radio(d, "Thème", "Système"));
      fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
      await waitFor(() => expect(store.getState().prefs.themeFollowsSystem).toBe(true));
      expect(document.documentElement.dataset["theme"]).toBe("dark");
    } finally {
      vi.unstubAllGlobals();
    }
  });

  test("language switch re-renders labels and report descriptions", async () => {
    covers("I18N.SWITCH.01");
    const { transport } = syntheticReportEngine({ total: 3 });
    settingsEngine(syntheticSettings(), transport);
    const state = { sessionId: 1, session: syntheticReadySession(1), settings: syntheticSettings() };
    // Hauteur visible de la liste du rapport (jsdom ne calcule aucune mise en page).
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (this: HTMLElement) {
      return this.dataset["testid"] === "report-scroller" ? 440 : 0;
    });
    renderWithApp(
      <AppLocale>
        <ReportTable />
        <Harness section="display" />
      </AppLocale>,
      { transport, state },
    );
    const d = await dialog();
    // Rapport non regroupé : une ligne par message.
    fireEvent.click(screen.getByTestId("report-group"));
    await waitFor(() => expect(screen.getAllByTestId("report-description")).toHaveLength(3));
    expect(screen.getAllByTestId("report-description")[0]).toHaveTextContent("Erreur de continuité (1.4)");
    expect(radio(d, "Langue", "Système")).not.toBeChecked();
    fireEvent.click(radio(d, "Langue", "English"));
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    // Libellés et descriptions du rapport déjà lu en anglais, sans nouvelle lecture du rapport.
    const pages = transport.calls.filter((c) => c.method === "report_page").length;
    const en = await screen.findByRole("dialog", { name: "Settings" });
    expect(within(en).getByRole("button", { name: "Apply" })).toBeInTheDocument();
    expect(screen.getAllByTestId("report-description")[0]).toHaveTextContent("Continuity count error (1.4)");
    expect(transport.calls.filter((c) => c.method === "report_page")).toHaveLength(pages);
  });

  test("language can go back to the system language", async () => {
    const { t } = settingsEngine({ ...syntheticSettings(), ui: { ...syntheticSettings().ui, language: "en" } });
    renderWithApp(<Harness section="display" />, { transport: t });
    const d = await dialog();
    const choices = within(within(d).getByRole("radiogroup", { name: "Langue" })).getAllByRole("radio");
    expect(choices.map((c) => c.closest("label")?.textContent)).toEqual(["Système", "Français", "English"]);
    expect(radio(d, "Langue", "English")).toBeChecked();
    fireEvent.click(radio(d, "Langue", "Système"));
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t).at(-1)?.settings.ui.language).toBe("system");
  });

  test("settings are read again at opening and on the asked section", async () => {
    const { t } = settingsEngine({ ...syntheticSettings(), video: { hw_decode: "auto", jump_gops: 3 } });
    // Copie du store périmée : le dialogue montre les réglages relus.
    renderWithApp(<Harness section="video" />, { transport: t, state: { settings: syntheticSettings() } });
    const d = await dialog();
    expect(t.calls.map((c) => c.method)).toEqual(["settings"]);
    expect(within(d).getByRole("tab", { name: "Vidéo" })).toHaveAttribute("aria-selected", "true");
    expect(within(d).getByRole("checkbox", { name: /Décodage matériel/ })).toBeChecked();
    expect(within(d).getByRole("textbox", { name: /Nombre de GOP/ })).toHaveValue("3");
  });

  test("sections are one tab stop and arrows move between them", async () => {
    const { t } = settingsEngine();
    renderWithApp(<Harness />, { transport: t });
    const d = await dialog();
    const tabs = within(d).getAllByRole("tab");
    expect(tabs.map((tab) => tab.textContent)).toEqual(["Affichage", "Journaux", "TS / TR 101 290", "Vidéo", "Conformité vidéo", "Timing et buffers", "Réseau", "Espace de travail", "OTT", "MP4"]);
    expect(tabs.map((tab) => tab.tabIndex)).toEqual([0, -1, -1, -1, -1, -1, -1, -1, -1, -1]);
    tabs[0]?.focus();
    fireEvent.keyDown(tabs[0] as HTMLElement, { key: "ArrowDown" });
    expect(tabs[1]).toHaveFocus();
    expect(tabs[1]).toHaveAttribute("aria-selected", "true");
    expect(within(d).getByRole("tabpanel")).toHaveAccessibleName("Journaux");
    fireEvent.keyDown(tabs[1] as HTMLElement, { key: "End" });
    expect(tabs[9]).toHaveFocus();
    fireEvent.keyDown(tabs[9] as HTMLElement, { key: "ArrowDown" });
    expect(tabs[0]).toHaveFocus();
  });

  test("escape closes without writing and gives the focus back", async () => {
    const { t } = settingsEngine();
    renderWithApp(<Harness section="display" closedFirst />, { transport: t });
    const before = screen.getByRole("button", { name: "before" });
    before.focus();
    fireEvent.click(before);
    const d = await dialog();
    expect(d).toHaveAttribute("aria-modal", "true");
    expect(within(d).getByRole("tab", { name: "Affichage" })).toHaveFocus();
    fireEvent.click(radio(d, "Thème", "Clair"));
    fireEvent.keyDown(d, { key: "Escape" });
    await screen.findByTestId("closed");
    expect(writes(t)).toEqual([]);
    expect(screen.getByRole("button", { name: "before" })).toHaveFocus();
  });

  test("a value brought back by the engine is shown and keeps the dialog open", async () => {
    const t = new FakeTransport();
    const engine = { value: syntheticSettings() };
    t.on("settings", () => engine.value).on("set_settings", (r) => {
      engine.value = { ...r.settings, video: { ...r.settings.video, jump_gops: JUMP_GOPS_MAX } };
      return engine.value;
    });
    renderWithApp(<Harness section="video" />, { transport: t });
    const d = await dialog();
    const gops = within(d).getByRole("textbox", { name: /Nombre de GOP/ });
    // Bornes du contrat dans l'infobulle et sur le champ.
    expect(gops.closest("[data-tip]")?.getAttribute("data-tip")).toContain(`${JUMP_GOPS_MIN} à ${JUMP_GOPS_MAX}`);
    fireEvent.change(gops, { target: { value: "9" } });
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await waitFor(() => expect(writes(t)).toHaveLength(1));
    expect(writes(t)[0]?.settings.video.jump_gops).toBe(9);
    // Le moteur l'a ramenée à la borne : le dialogue reste ouvert et le dit.
    act(() =>
      t.emit({
        type: "lifecycle",
        message: {
          seq: 7,
          severity: "warning",
          message: {
            id: "settings-clamped",
            params: [
              ["key", { type: "text", value: "video.jump_gops" }],
              ["value", { type: "int", value: 9 }],
            ],
          },
        },
      }),
    );
    expect(await within(d).findByTestId("settings-clamped")).toHaveTextContent(
      "Réglage video.jump_gops hors limites (9) : ramené à la limite.",
    );
    expect(gops).toHaveValue(String(JUMP_GOPS_MAX));
    expect(screen.queryByTestId("closed")).toBeNull();
  });

  test("a refused write is said and nothing stays pending", async () => {
    const { t } = settingsEngine();
    t.on("set_settings", () => ({ type: "io", kind: "access_denied" }) as const);
    renderWithApp(<Harness section="display" />, { transport: t });
    const d = await dialog();
    fireEvent.click(within(d).getByRole("checkbox", { name: /majuscules/ }));
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    const status = await within(d).findByRole("alert");
    expect(status).toHaveTextContent("Réglages non appliqués");
    expect(status).toHaveTextContent("Accès refusé");
    expect(within(d).getByRole("button", { name: "OK" })).not.toHaveAttribute("aria-disabled");
    expect(screen.queryByTestId("closed")).toBeNull();
  });

  test("a failed read is said with a retry", async () => {
    const { t, engine } = settingsEngine();
    let fail = true;
    t.on("settings", () => (fail ? ({ type: "internal", message: { id: "api-internal", params: [] } } as const) : engine.value));
    renderWithApp(<Harness section="display" />, { transport: t });
    const d = await screen.findByRole("dialog", { name: "Réglages" });
    expect((await within(d).findAllByText("Erreur interne du moteur.")).length).toBeGreaterThan(0);
    expect(within(d).getByRole("button", { name: "OK" })).toHaveAttribute("aria-disabled", "true");
    fail = false;
    fireEvent.click(within(d).getByRole("button", { name: "Réessayer" }));
    await within(d).findByRole("tabpanel");
    expect(writes(t)).toEqual([]);
  });

  test("log settings show only what exists", async () => {
    covers("SET.LOG.01");
    const { t } = settingsEngine();
    renderWithApp(<Harness section="logs" />, { transport: t });
    const d = await dialog();
    // Aucun réglage de journal persistant (le moteur n'en a pas) : ni contrôle inactif ni « bientôt ».
    expect(within(d).queryByText(/fichier journal|Dossier des journaux|réouverture|messages d’information/iu)).toBeNull();
    expect(within(d).queryByTestId("set-soon")).toBeNull();
    expect(d.querySelectorAll('[aria-disabled="true"]')).toHaveLength(0);
    // Ce qui existe : seuil de sourdine, format d'export ; le dossier de travail est passé dans
    // Espace de travail.
    expect(within(d).queryByRole("combobox", { name: "Dossier de travail" })).toBeNull();
    expect(within(d).getByRole("group", { name: "Volume" })).toBeInTheDocument();
    expect(within(d).getByRole("group", { name: "Export" })).toBeInTheDocument();
    expect(within(d).queryByRole("group", { name: "Fichier journal" })).toBeNull();
  });

  test("only the edited fields are written over the settings read again", async () => {
    const { t, engine } = settingsEngine();
    renderWithApp(<Harness section="logs" />, { transport: t });
    const d = await dialog();
    fireEvent.click(radio(d, "Format d’export par défaut", "Texte lisible"));
    // Le moteur mémorise une extension pendant que le dialogue est ouvert.
    engine.value = { ...engine.value, formats: { extensions: { xyz: "ts" } } };
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    const w = writes(t)[0];
    expect(w?.settings.formats.extensions).toEqual({ xyz: "ts" });
    expect(w?.settings.logs).toEqual({ work_dir: null, export_format: "text" });
    expect(w?.expected).toEqual({ ...syntheticSettings(), formats: { extensions: { xyz: "ts" } } });
  });

  test("mute threshold and work dir (workspace section) are written in the logs settings", async () => {
    const { t } = settingsEngine();
    const host: Host = {
      ...fakeHost,
      complete: (prefix) =>
        Promise.resolve(
          prefix === "/tmp/w"
            ? [
                { name: "work", isDir: true },
                { name: "wav.ts", isDir: false },
              ]
            : [],
        ),
    };
    renderWithApp(<Harness section="logs" />, { transport: t, host });
    const d = await dialog();
    const mute = within(d).getByRole("checkbox", { name: /sourdine/ });
    expect(mute).toBeChecked();
    const n = within(d).getByRole("textbox", { name: /sourdine.*N =/ });
    expect(n).toHaveValue("1000");
    fireEvent.change(n, { target: { value: "50" } });
    fireEvent.click(within(d).getByRole("tab", { name: "Espace de travail" }));
    const dir = within(d).getByRole("combobox", { name: "Dossier de travail" });
    fireEvent.change(dir, { target: { value: "/tmp/w" } });
    // Dossiers seulement.
    const options = await within(d).findAllByRole("option");
    expect(options.map((o) => o.textContent)).toEqual(["/tmp/work/"]);
    fireEvent.keyDown(dir, { key: "ArrowDown" });
    fireEvent.keyDown(dir, { key: "Enter" });
    expect(dir).toHaveValue("/tmp/work/");
    expect(screen.queryByTestId("closed")).toBeNull();
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)[0]?.settings.report.mute_after).toBe(50);
    expect(writes(t)[0]?.settings.logs).toEqual({ work_dir: "/tmp/work/", export_format: "csv" });
  });

  test("unchecking mute writes no threshold and a bad number blocks apply", async () => {
    const { t } = settingsEngine();
    renderWithApp(<Harness section="logs" />, { transport: t });
    const d = await dialog();
    const n = within(d).getByRole("textbox", { name: /sourdine.*N =/ });
    fireEvent.change(n, { target: { value: "12a" } });
    expect(n).toHaveAttribute("aria-invalid", "true");
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    expect(within(d).getByRole("alert")).toHaveTextContent("Corriger les champs signalés");
    expect(writes(t)).toEqual([]);
    fireEvent.click(within(d).getByRole("checkbox", { name: /sourdine/ }));
    expect(n).toBeDisabled();
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)[0]?.settings.report.mute_after).toBe(0);
  });

  test("extensions are edited and refused when empty or colliding", async () => {
    const { t } = settingsEngine({ ...syntheticSettings(), formats: { extensions: { es: "h264" } } });
    renderWithApp(<Harness section="video" />, { transport: t });
    const d = await dialog();
    const exts = (): HTMLElement[] => within(d).getAllByRole("textbox", { name: /^Extension/ });
    expect(exts().map((e) => (e as HTMLInputElement).value)).toEqual(["es"]);
    fireEvent.click(within(d).getByRole("button", { name: "Ajouter une extension" }));
    expect(exts()[1]).toHaveFocus();
    fireEvent.change(exts()[1] as HTMLElement, { target: { value: ".ES" } });
    expect(within(d).getAllByText(/Extension «\ses\s» saisie deux fois/).length).toBeGreaterThan(0);
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    expect(writes(t)).toEqual([]);
    fireEvent.change(exts()[1] as HTMLElement, { target: { value: "" } });
    expect(within(d).getByText("Extension vide")).toBeInTheDocument();
    fireEvent.change(exts()[1] as HTMLElement, { target: { value: ".M2V" } });
    fireEvent.change(within(d).getAllByRole("combobox", { name: /^Format/ })[1] as HTMLElement, { target: { value: "mpeg2" } });
    fireEvent.click(within(d).getAllByRole("button", { name: "Retirer" })[0] as HTMLElement);
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(writes(t)[0]?.settings.formats.extensions).toEqual({ m2v: "mpeg2" });
  });

  test("tab and shift tab stay inside the dialog", async () => {
    const { t } = settingsEngine();
    renderWithApp(<Harness section="video" />, { transport: t });
    const d = await dialog();
    const close = within(d).getByRole("button", { name: "Fermer" });
    const ok = within(d).getByRole("button", { name: "OK" });
    ok.focus();
    fireEvent.keyDown(ok, { key: "Tab" });
    expect(close).toHaveFocus();
    fireEvent.keyDown(close, { key: "Tab", shiftKey: true });
    expect(ok).toHaveFocus();
    // Ailleurs, la tabulation suit son cours (non interceptée).
    const gops = within(d).getByRole("textbox", { name: /Nombre de GOP/ });
    gops.focus();
    expect(fireEvent.keyDown(gops, { key: "Tab" })).toBe(true);
  });

  test("interface preferences are not applied when the engine write fails", async () => {
    const { t } = settingsEngine();
    t.on("set_settings", () => ({ type: "io", kind: "access_denied" }) as const);
    const { store } = renderWithApp(<Harness section="display" />, { transport: t });
    const d = await dialog();
    fireEvent.click(radio(d, "Densité des tableaux", "Confortable"));
    fireEvent.click(within(d).getByRole("checkbox", { name: /majuscules/ }));
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    expect(await within(d).findByRole("alert")).toHaveTextContent("Réglages non appliqués");
    // Rien d'appliqué : la densité reste, la saisie aussi.
    expect(store.getState().prefs.density).toBe("compact");
    expect(radio(d, "Densité des tableaux", "Confortable")).toBeChecked();
  });

  test("input typed while saving is kept over the applied settings", async () => {
    const { t, engine } = settingsEngine();
    let release: () => void = () => undefined;
    t.on(
      "set_settings",
      (r) =>
        new Promise<Settings>((done) => {
          release = () => {
            engine.value = r.settings;
            done(r.settings);
          };
        }),
    );
    renderWithApp(<Harness section="video" />, { transport: t });
    const d = await dialog();
    fireEvent.click(within(d).getByRole("checkbox", { name: /Décodage matériel/ }));
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    await waitFor(() => expect(writes(t)).toHaveLength(1));
    expect(within(d).getByRole("status")).toHaveTextContent("Enregistrement");
    // Saisie pendant l'enregistrement.
    const gops = within(d).getByRole("textbox", { name: /Nombre de GOP/ });
    fireEvent.change(gops, { target: { value: "7" } });
    await act(async () => {
      release();
      await Promise.resolve();
    });
    await within(d).findByText("Réglages appliqués");
    expect(gops).toHaveValue("7");
    // Décodage matériel coché (la fixture l'a à « off ») : appliqué.
    expect(within(d).getByRole("checkbox", { name: /Décodage matériel/ })).toBeChecked();
    // La saisie gardée s'écrit à l'application suivante, sur les réglages appliqués.
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await waitFor(() => expect(writes(t)).toHaveLength(2));
    await act(async () => {
      release();
      await Promise.resolve();
    });
    await screen.findByTestId("closed");
    expect(writes(t)[1]?.settings.video).toEqual({ ...syntheticSettings().video, hw_decode: "auto", jump_gops: 7 });
  });

  test("an extension remembered differently while editing is replaced and said", async () => {
    const { t, engine } = settingsEngine({ ...syntheticSettings(), formats: { extensions: { es: "h264" } } });
    renderWithApp(<Harness section="video" />, { transport: t });
    const d = await dialog();
    fireEvent.change(within(d).getByRole("combobox", { name: /^Format/ }), { target: { value: "hevc" } });
    // Le moteur mémorise « es » en MPEG-2 pendant l'édition.
    engine.value = { ...engine.value, formats: { extensions: { es: "mpeg2" } } };
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    expect(await within(d).findByTestId("settings-overridden")).toHaveTextContent(
      "Votre choix a remplacé une valeur changée par le moteur pendant l’édition : extension .es",
    );
    expect(writes(t)[0]?.settings.formats.extensions).toEqual({ es: "hevc" });
  });

  test("an extension remembered before the write survives rows edited while saving", async () => {
    const { t, engine } = settingsEngine({ ...syntheticSettings(), formats: { extensions: { es: "h264" } } });
    let release: () => void = () => undefined;
    t.on(
      "set_settings",
      (r) =>
        new Promise<Settings>((done) => {
          release = () => {
            engine.value = r.settings;
            done(r.settings);
          };
        }),
    );
    renderWithApp(<Harness section="video" />, { transport: t });
    const d = await dialog();
    fireEvent.click(within(d).getByRole("checkbox", { name: /Décodage matériel/ }));
    // Le moteur mémorise « xyz » après la lecture du dialogue : la relecture de l'écriture l'a.
    engine.value = { ...engine.value, formats: { extensions: { es: "h264", xyz: "ts" } } };
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    await waitFor(() => expect(writes(t)).toHaveLength(1));
    // Pendant l'écriture, la ligne « es » est retouchée.
    fireEvent.change(within(d).getByRole("combobox", { name: /^Format/ }), { target: { value: "hevc" } });
    await act(async () => {
      release();
      await Promise.resolve();
    });
    const exts = (): string[] => within(d).getAllByRole("textbox", { name: /^Extension/ }).map((e) => (e as HTMLInputElement).value);
    await waitFor(() => expect(exts()).toEqual(["es", "xyz"]));
    expect(within(d).getAllByRole("combobox", { name: /^Format/ }).map((e) => (e as HTMLSelectElement).value)).toEqual(["hevc", "ts"]);
    // Écrite ensuite : « xyz » n'est pas retirée.
    fireEvent.click(within(d).getByRole("button", { name: "Appliquer" }));
    await waitFor(() => expect(writes(t)).toHaveLength(2));
    expect(writes(t)[1]?.settings.formats.extensions).toEqual({ es: "hevc", xyz: "ts" });
  });

  test("ok does not close over input typed while saving", async () => {
    const { t, engine } = settingsEngine();
    let release: () => void = () => undefined;
    t.on(
      "set_settings",
      (r) =>
        new Promise<Settings>((done) => {
          release = () => {
            engine.value = r.settings;
            done(r.settings);
          };
        }),
    );
    renderWithApp(<Harness section="video" />, { transport: t });
    const d = await dialog();
    fireEvent.click(within(d).getByRole("checkbox", { name: /Décodage matériel/ }));
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await waitFor(() => expect(writes(t)).toHaveLength(1));
    fireEvent.change(within(d).getByRole("textbox", { name: /Nombre de GOP/ }), { target: { value: "7" } });
    await act(async () => {
      release();
      await Promise.resolve();
    });
    // Le dialogue reste ouvert et dit que la saisie n'est pas appliquée.
    expect(await within(d).findByTestId("settings-unapplied")).toHaveTextContent(
      "Modifications faites pendant l’enregistrement non appliquées",
    );
    expect(screen.queryByTestId("closed")).toBeNull();
    expect(within(d).getByRole("textbox", { name: /Nombre de GOP/ })).toHaveValue("7");
  });

  test("syntax hex default and density are interface preferences", async () => {
    const { t } = settingsEngine();
    const { store } = renderWithApp(<Harness section="display" />, { transport: t });
    const d = await dialog();
    fireEvent.click(within(d).getByRole("checkbox", { name: /valeurs de syntaxe en hexadécimal/ }));
    fireEvent.click(radio(d, "Densité des tableaux", "Confortable"));
    fireEvent.click(within(d).getByRole("button", { name: "OK" }));
    await screen.findByTestId("closed");
    expect(store.getState().prefs.syntaxHex).toBe(true);
    expect(store.getState().prefs.density).toBe("comfortable");
    // Rien du moteur n'a changé : aucune écriture.
    expect(writes(t)).toEqual([]);
  });

  // Retour du porteur : l'infobulle d'un onglet ne recouvre pas le contenu de la section (à droite
  // de la liste) ; elle s'ouvre sous l'onglet.
  test("a section tab tooltip opens below the tab, not over the section body", async () => {
    covers("SET.PANEL.01");
    const { t } = settingsEngine();
    renderWithApp(<Harness section="display" />, { transport: t });
    const d = await dialog();
    const tab = within(d).getAllByRole("tab")[1] as HTMLElement;
    const rect = new DOMRect(8, 60, 204, 32);
    tab.getBoundingClientRect = () => rect;
    fireEvent.mouseEnter(tab);
    const tip = await screen.findByRole("tooltip");
    // `below` : bord gauche de l'onglet, sous lui ; `end` le poserait à droite de l'onglet.
    expect(tip.style.left).toBe(`${rect.left}px`);
    expect(tip.style.top).toBe(`${rect.bottom + 6}px`);
  });
});
