// Dialogue d'erreur (Etats.dc.html) : réservé à l'ouverture d'un fichier, à l'échec de
// « Quitter l'application » et au refus d'une action du menu Analyse (sans fichier, ni « Réessayer » ni autre fichier) ; les erreurs des vues
// s'affichent dans la vue (`ViewError`). Titre selon le genre d'échec, chemin du fichier, message
// et précision du moteur, jamais de code système (UI.ERR.01) ; action principale focalisée,
// Échap ferme. Session en échec : « Exporter un diagnostic… » (DIAG.EXPORT.01).
import { useEffect, useId, useRef, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { EngineFailure, type TransportFailure } from "../../api/errors";
import { useT } from "../../i18n/I18nProvider";
import { failureLed, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "./ErrorDialog.css";

/** Moteur injoignable (connexion perdue) : seul cas où « Réessayer » a un sens. */
function lostEngine(error: EngineFailure | TransportFailure): boolean {
  return !(error instanceof EngineFailure) && error.kind === "disconnected";
}

/** Titre du dialogue selon le genre d'échec. */
function titleId(error: EngineFailure | TransportFailure): string {
  if (lostEngine(error)) return "dlg-engine-title";
  if (!(error instanceof EngineFailure)) return "dlg-failed-title";
  switch (error.error.type) {
    case "io":
      return "dlg-unreadable-title";
    case "unsupported":
      // Le format n'y est pour rien : la copie locale n'a pas ces fichiers.
      return error.error.reason === "not_copied" ? "dlg-not-copied-title" : "dlg-unsupported-title";
    case "manifest":
      return "dlg-manifest-title";
    default:
      return "dlg-failed-title";
  }
}

export function ErrorDialog({
  error,
  path,
  onClose,
  onChooseFile,
  chooseUrl = false,
  onRetry,
  onDiagnostic = null,
}: {
  error: EngineFailure | TransportFailure;
  /** Fichier concerné, s'il est connu. */
  path?: string;
  onClose: () => void;
  /** « Choisir un autre fichier… » (tout échec, sauf moteur injoignable). */
  onChooseFile?: () => void;
  /** L'échec est celui d'une URL : l'action devient « Modifier l'URL… ». */
  chooseUrl?: boolean;
  /** « Réessayer » (moteur injoignable). */
  onRetry?: () => void;
  /** Export de diagnostic de la session en échec ; `null` : aucune session à décrire. */
  onDiagnostic?: (() => void) | null;
}): JSX.Element {
  useModal();
  const t = useT();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const primary = useRef<HTMLButtonElement>(null);
  const { message, detail } = useFailureText()(error);
  const led = failureLed(error);
  const lost = lostEngine(error);
  const retry = lost ? onRetry : undefined;
  const choose = lost ? undefined : onChooseFile;

  // Focus sur l'action principale ; rendu à l'élément d'origine à la fermeture (s'il est encore là).
  useEffect(() => {
    const before = document.activeElement;
    (primary.current ?? dialog.current?.querySelector("button"))?.focus();
    return () => restoreFocus(before);
  }, []);

  /** Échap ferme ; la tabulation reste dans le dialogue. */
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    trapTab(e, dialog.current);
  };

  // Rendu sous <body>, hors de la coque que l'appelant rend inerte (`inert`) tant qu'il est ouvert.
  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        aria-describedby={`${id}-body`}
        className={onDiagnostic === null ? "error-dialog" : "error-dialog error-dialog-wide"}
        onKeyDown={onKeyDown}
      >
        <div className="error-dialog-head">
          <Led state={led} size={20} label={t(LED_LABEL_IDS[led])} />
          <div className="error-dialog-text">
            <span id={`${id}-title`} className="error-dialog-title">
              {t(titleId(error))}
            </span>
            {path !== undefined && <span className="error-dialog-path mono">{path}</span>}
            <span id={`${id}-body`} className="error-dialog-body">
              {message}
              {detail !== null && <span className="error-dialog-detail">{detail}</span>}
            </span>
          </div>
        </div>
        <div className="error-dialog-actions">
          <Tooltip content={t("dlg-close-tip")}>
            <button type="button" className="button button-secondary" onClick={onClose}>
              {t("action-close")}
            </button>
          </Tooltip>
          {onDiagnostic !== null && (
            <Tooltip content={t("menu-diagnostic-tip")}>
              <button type="button" className="button button-secondary" onClick={onDiagnostic}>
                {t("menu-diagnostic")}
              </button>
            </Tooltip>
          )}
          {retry !== undefined && (
            <Tooltip content={t("dlg-retry-tip")}>
              <button ref={primary} type="button" className="button button-primary" onClick={retry}>
                {t("action-retry")}
              </button>
            </Tooltip>
          )}
          {choose !== undefined && (
            <Tooltip content={t(chooseUrl ? "dlg-edit-url-tip" : "dlg-choose-file-tip")}>
              <button ref={primary} type="button" className="button button-primary" onClick={choose}>
                {t(chooseUrl ? "dlg-edit-url" : "dlg-choose-file")}
              </button>
            </Tooltip>
          )}
        </div>
      </div>
    </div>,
    document.body,
  );
}
