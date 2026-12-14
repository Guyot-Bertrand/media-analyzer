// Choix du format d'un fichier dont l'extension n'est pas reconnue (état `needs_format` de la
// session, STRUCT.OPEN.05) : MPEG-2 TS, H.264/AVC, H.265/HEVC ou MPEG-2 Video, le format reconnu
// dans le contenu par le moteur (`suggested`) étant proposé d'abord ; case « toujours pour cette
// extension » (cochée par défaut) : l'association va dans `formats.extensions` des réglages, par le
// moteur une fois le fichier ouvert (`open` avec `remember`). Dialogue modal : focus piégé, Échap
// annule, focus rendu à l'élément d'origine.
import type { FormatChoice } from "@contract";
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { trapTab } from "../OpenDialog/trap";
import { Tooltip } from "../Tooltip/Tooltip";
import "./FormatChoiceDialog.css";

/** Formats proposés, dans l'ordre du dialogue (ceux du contrat, `FormatChoice`). */
export const FORMAT_CHOICES: readonly FormatChoice[] = ["ts", "h264", "hevc", "mpeg2"];

/**
 * Extension du nom de fichier de `path`, point compris (« .xyz ») ; vide sans extension. Sert au
 * seul libellé : c'est le moteur qui décide si l'extension est connue et ce qu'il mémorise.
 */
export function extensionOf(path: string): string {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 && dot < name.length - 1 ? name.slice(dot) : "";
}

export function FormatChoiceDialog({
  path,
  suggested,
  onOpen,
  onCancel,
}: {
  path: string;
  /** Format reconnu dans le contenu par le moteur, s'il y en a un. */
  suggested: FormatChoice | null;
  onOpen: (format: FormatChoice, remember: boolean) => void;
  onCancel: () => void;
}): JSX.Element {
  const t = useT();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  // Choix de l'utilisateur ; à défaut, le format reconnu (même appris après l'affichage, à la
  // relecture de la session).
  const [picked, setFormat] = useState<FormatChoice | null>(null);
  const format = picked ?? suggested;
  const ext = extensionOf(path);
  const [remember, setRemember] = useState(true);

  useEffect(() => {
    const before = document.activeElement;
    const first =
      dialog.current?.querySelector<HTMLInputElement>("input[type=radio]:checked") ??
      dialog.current?.querySelector<HTMLInputElement>("input[type=radio]");
    first?.focus();
    return () => {
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }, []);

  const confirm = (): void => {
    // Sans extension, rien à mémoriser.
    if (format !== null) onOpen(format, ext !== "" && remember);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onCancel();
      return;
    }
    if (e.key === "Enter" && e.target instanceof HTMLInputElement && e.target.type === "radio") {
      e.preventDefault();
      confirm();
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
        aria-describedby={`${id}-body`}
        className="format-dialog"
        data-testid="format-dialog"
        onKeyDown={onKeyDown}
      >
        <div className="format-dialog-head">
          <Led state="info" size={20} label={t(LED_LABEL_IDS.info)} />
          <div className="format-dialog-text">
            <span id={`${id}-title`} className="format-dialog-title">
              {t("fmt-dlg-title")}
            </span>
            <span className="format-dialog-path mono">{path}</span>
            <span id={`${id}-body`} className="format-dialog-body">
              {ext === "" ? t("fmt-dlg-body-noext") : t("fmt-dlg-body", { ext })}
              <span className="format-dialog-detected" data-testid="format-detected">
                {suggested === null
                  ? t("fmt-dlg-undetected")
                  : t("fmt-dlg-detected", { format: t(`fmt-${suggested}`) })}
              </span>
            </span>
          </div>
        </div>
        <div role="radiogroup" aria-label={t("fmt-dlg-formats")} className="format-dialog-choices">
          {FORMAT_CHOICES.map((f) => (
            <label key={f} className="format-dialog-choice">
              <Tooltip content={t(`fmt-${f}-tip`)}>
                <input
                  type="radio"
                  name={`${id}-format`}
                  value={f}
                  checked={format === f}
                  onChange={() => setFormat(f)}
                />
              </Tooltip>
              <span className="mono">{t(`fmt-${f}`)}</span>
            </label>
          ))}
        </div>
        {ext !== "" && (
          <label className="format-dialog-remember">
            <Tooltip content={t("fmt-dlg-remember-tip")}>
              <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.currentTarget.checked)} />
            </Tooltip>
            {t("fmt-dlg-remember", { ext })}
          </label>
        )}
        <div className="format-dialog-actions">
          <Tooltip content={t("fmt-dlg-cancel-tip")}>
            <button type="button" className="button button-secondary" onClick={onCancel}>
              {t("action-cancel")}
            </button>
          </Tooltip>
          <Tooltip content={t("fmt-dlg-open-tip")}>
            <button
              type="button"
              className="button button-primary"
              aria-disabled={format === null || undefined}
              onClick={confirm}
            >
              {t("fmt-dlg-open")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
