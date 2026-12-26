import { act, fireEvent, render, screen } from "@testing-library/react";
import type { ReactElement } from "react";
import { describe, expect, test } from "vitest";
import { I18nProvider } from "../../i18n/I18nProvider";
import { EngineFailure } from "../../api/errors";
import type { RenderLocale } from "../../i18n/locale";
import { covers } from "../../test/covers";
import {
  syntheticDisconnected,
  syntheticInternal,
  syntheticRemoteRead,
  syntheticUndecodable,
  syntheticUnreadable,
  syntheticUnsupported,
} from "../../test/fixtures/syntheticErrors";
import { LoadingState, ViewError } from "../EmptyState/EmptyState";
import { ErrorDialog } from "./ErrorDialog";

function inLocale(ui: ReactElement, locale: RenderLocale = "fr") {
  return render(<I18nProvider locale={locale}>{ui}</I18nProvider>);
}

/** Jargon système interdit à l'écran (UI.ERR.01). */
// Trace de pile : « at fonction (fichier) » ou ligne indentée « at … ».
const SYSTEM_JARGON = /Error:|\s{2,}at |\bat \S+ \(|errno|os error|EACCES|\bEIO\b|\{\$/;

const noop = (): void => undefined;

describe("error states", () => {
  test("a refused manifest tells its cause, not an unknown format", () => {
    covers("DASH.OPEN.01", "UI.ERR.01");
    const error = new EngineFailure({ type: "manifest", message: { id: "dash-xml-malformed", params: [] } });
    inLocale(<ErrorDialog error={error} path="http://user:pw@demo-host/live.mpd" onClose={noop} onChooseFile={noop} chooseUrl />);
    const dialog = screen.getByRole("alertdialog");
    expect(dialog).toHaveTextContent("Manifeste illisible.");
    expect(dialog).toHaveTextContent("XML mal formé");
    expect(dialog).toHaveTextContent("http://user:pw@demo-host/live.mpd");
    expect(dialog).toHaveAccessibleName("Manifeste refusé");
    expect(dialog).not.toHaveTextContent("Format non pris en charge");
  });

  test("error states show no stack trace or system code", () => {
    covers("UI.ERR.01");
    for (const locale of ["fr", "en"] as const) {
      // Dialogues d'Etats.dc.html : fichier illisible, format non pris en charge, fichier distant
      // (lecture interrompue) et moteur injoignable.
      const dialogs = [
        { error: syntheticUnreadable(), path: "/synthetic/capture_0412.ts", led: "err" },
        { error: syntheticUnsupported(), path: "/synthetic/interview_master.mxf", led: "warn" },
        { error: syntheticRemoteRead(), path: "/synthetic/nas/ingest.ts", led: "err" },
        { error: syntheticDisconnected(), path: "/synthetic/nas/ingest.ts", led: "warn" },
        { error: syntheticInternal(), path: "/synthetic/one_program.ts", led: "err" },
      ];
      for (const d of dialogs) {
        const { unmount } = inLocale(
          <ErrorDialog error={d.error} path={d.path} onClose={noop} onChooseFile={noop} onRetry={noop} />,
          locale,
        );
        const dialog = screen.getByRole("alertdialog");
        expect(dialog).toHaveAccessibleName();
        expect(dialog).toHaveTextContent(d.path);
        expect(dialog.textContent).not.toMatch(SYSTEM_JARGON);
        expect(dialog.querySelector(`[role="img"][data-state="${d.led}"]`), d.error.message).not.toBeNull();
        // Une action possible au moins, en plus de fermer.
        expect(screen.getAllByRole("button").length).toBeGreaterThanOrEqual(2);
        unmount();
      }
      // États dans la vue : chargement d'une image, image non décodable (jamais en dialogue).
      const loading = inLocale(<LoadingState />, locale);
      expect(screen.getByRole("status").textContent).not.toMatch(SYSTEM_JARGON);
      expect(screen.getByRole("status").querySelector('[data-state="run"]')).not.toBeNull();
      loading.unmount();
      const bad = inLocale(<ViewError error={syntheticUndecodable()} onRetry={noop} />, locale);
      const alert = screen.getByRole("alert");
      expect(alert.textContent).not.toMatch(SYSTEM_JARGON);
      expect(alert.textContent).toMatch(locale === "fr" ? /non décodable/ : /cannot be decoded|not decodable/i);
      expect(screen.queryByRole("alertdialog")).toBeNull();
      bad.unmount();
      const lost = inLocale(<ViewError error={syntheticDisconnected()} />, locale);
      expect(screen.getByRole("alert").textContent).not.toMatch(SYSTEM_JARGON);
      lost.unmount();
    }
  });

  test("error dialog offers its actions and closes on escape", () => {
    const calls: string[] = [];
    inLocale(
      <ErrorDialog
        error={syntheticUnreadable()}
        path="/synthetic/a.ts"
        onClose={() => calls.push("close")}
        onChooseFile={() => calls.push("choose")}
      />,
    );
    const dialog = screen.getByRole("alertdialog");
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAccessibleName("Impossible de lire ce fichier");
    // L'action principale reçoit le focus.
    expect(screen.getByRole("button", { name: "Choisir un autre fichier…" })).toHaveFocus();
    // Fichier illisible : pas de « Réessayer ».
    expect(screen.queryByRole("button", { name: "Réessayer" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Choisir un autre fichier…" }));
    fireEvent.click(screen.getByRole("button", { name: "Fermer" }));
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(calls).toEqual(["choose", "close", "close"]);
  });

  test("lost engine dialog offers a retry", () => {
    const calls: string[] = [];
    inLocale(
      <ErrorDialog error={syntheticDisconnected()} onClose={() => calls.push("close")} onRetry={() => calls.push("retry")} />,
    );
    expect(screen.getByRole("alertdialog")).toHaveAccessibleName("Le moteur ne répond plus");
    expect(screen.getByRole("alertdialog")).toHaveTextContent("Connexion au moteur perdue.");
    act(() => screen.getByRole("button", { name: "Réessayer" }).click());
    expect(calls).toEqual(["retry"]);
  });

  test("view error shows the engine detail and a retry", () => {
    let retried = 0;
    inLocale(<ViewError error={syntheticInternal()} onRetry={() => (retried += 1)} />);
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("Erreur interne du moteur.");
    expect(alert).toHaveTextContent("Le décodeur n'a pas pu rendre l'image.");
    fireEvent.click(screen.getByRole("button", { name: "Réessayer" }));
    expect(retried).toBe(1);
  });
});
