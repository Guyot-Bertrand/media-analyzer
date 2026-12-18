// Dialogue d'information (raccourcis, à propos) : convention modale commune (`modal.ts`), titre,
// contenu, bouton « Fermer » ; Échap ferme, le focus va au bouton à l'ouverture et revient à
// l'élément d'origine à la fermeture.
import { useEffect, useId, useRef, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { restoreFocus, trapTab, useModal } from "./modal";
import "../ErrorDialog/ErrorDialog.css";
import "./InfoDialog.css";

export function InfoDialog({
  title,
  testId,
  onClose,
  children,
}: {
  title: string;
  testId: string;
  onClose: () => void;
  children: ReactNode;
}): JSX.Element {
  useModal();
  const t = useT();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const close = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    const before = document.activeElement;
    close.current?.focus();
    return () => restoreFocus(before);
  }, []);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    trapTab(e, dialog.current);
  };

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        className="info-dialog"
        data-testid={testId}
        onKeyDown={onKeyDown}
      >
        <span id={`${id}-title`} className="info-title">
          {title}
        </span>
        {children}
        <div className="info-actions">
          <Tooltip content={t("info-dlg-close-tip")}>
            <button ref={close} type="button" className="button button-primary" onClick={onClose}>
              {t("action-close")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
