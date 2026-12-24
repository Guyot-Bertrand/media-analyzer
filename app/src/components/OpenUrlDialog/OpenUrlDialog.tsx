// « Ouvrir une URL » (OpenUrlDialog.dc.html, UI.URL.01) : champ validé en direct (http et https
// seulement, raison sous le champ), URL récentes sous le champ (↓ depuis le champ), « Ouvrir »
// inactif tant que l'URL n'est pas valide, rappel de Ctrl+U. Dialogue modal (convention
// `Dialog/modal`) : Entrée ouvre, Échap ferme, focus piégé puis rendu à l'élément d'origine. Les
// URL récentes sont entières (identifiants compris, sauf réglage « Ne pas mémoriser les identifiants
// dans les récents ») : en choisir une remplit le champ avec l'URL mémorisée.
//
// « Télécharger puis ouvrir » (M8c, NET.DL.01, NET.DL.02 ; Ruling 35, décision du porteur) : la
// case et un seul bouton « Ouvrir » ; la case décide (Entrée aussi). Case décochée à chaque
// ouverture du dialogue (cochée seulement au retour d'un vrai échec de téléchargement,
// `downloadChecked`, Ruling 31) ; sous elle, la destination (espace de travail par défaut, ou
// dossier Téléchargements), dont le dernier choix est retenu (`prefs.downloadDest`, par
// `onDestChange`). Décochée : « Ouvrir » ouvre l'URL directement (`onOpen`) ; une URL de playlist
// d'après son extension (`.m3u8`, `.mpd`, requête ignorée) reçoit un avertissement ambre discret
// (ouverte depuis le serveur, cocher la case pour une copie locale) ; sans extension, rien (jamais
// deviné). Cochée : « Ouvrir » rend l'URL à `onDownload` (une playlist HLS passe par la fenêtre
// de copie locale, voir `openFlow`) ; une URL DASH (`.mpd`, ou genre lu par le moteur au retour)
// reçoit un simple message : la copie locale DASH vient en M8d (NET.DL.03), et « Ouvrir » ne fait
// rien tant que la case est cochée. Retour d'un échec : le message (`failure`) est dit dans le
// dialogue.
import type { DownloadDest } from "@contract";
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { useT } from "../../i18n/I18nProvider";
import type { RecentFile } from "../../store/prefs";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Icon } from "../TitleBar/icons";
import { Tooltip } from "../Tooltip/Tooltip";
import { CERT_IGNORED_PATH } from "../StructureTree/tree";
import { isDashUrl, isHlsUrl, urlParts, validateUrl } from "./url";
import "../ErrorDialog/ErrorDialog.css";
import "./OpenUrlDialog.css";

/** Indication sous le champ d'une URL valide, d'après l'extension du chemin. */
function okMessageId(url: string): string {
  if (isHlsUrl(url)) return "open-url-ok-m3u8";
  if (isDashUrl(url)) return "open-url-ok-mpd";
  return "open-url-ok-other";
}

/** Libellé et infobulle de chaque destination (clés écrites en entier : `cargo xtask i18n check`). */
const DEST_KEYS: Record<DownloadDest, { label: string; tip: string }> = {
  workspace: { label: "open-url-dest-workspace", tip: "open-url-dest-workspace-tip" },
  downloads: { label: "open-url-dest-downloads", tip: "open-url-dest-downloads-tip" },
};

/** Genre d'une playlist refusée au téléchargement, d'après le contenu lu (paramètre `kind`). */
export type PlaylistKind = "hls" | "dash";

/** Échec d'un téléchargement, dit dans le dialogue au retour : message, précision du moteur. */
export interface DownloadFailureText {
  message: string;
  detail: string | null;
  /**
   * La ressource est une playlist (`download-is-playlist`) dont le moteur dit le genre : pas un
   * échec (HLS va à la copie locale sans revenir ici ; DASH revient avec le message « copie DASH
   * pas encore disponible »). `null` : échec ordinaire.
   */
  playlist: PlaylistKind | null;
}

export function OpenUrlDialog({
  recents,
  initial = "",
  onOpen,
  onClose,
  downloadDest = "workspace",
  downloadChecked = false,
  failure = null,
  onDestChange,
  onDownload,
}: {
  /** Saisie de départ (échec d'une ouverture : l'URL tapée). */
  initial?: string;
  /** Fichiers récents ; seules les URL sont montrées. */
  recents: readonly RecentFile[];
  onOpen: (url: string) => void;
  onClose: () => void;
  /** Dernière destination choisie (`prefs.downloadDest`). */
  downloadDest?: DownloadDest;
  /** Case « Télécharger puis ouvrir » cochée d'emblée (retour d'un téléchargement en échec). */
  downloadChecked?: boolean;
  /** Échec du téléchargement dont le dialogue est le retour. */
  failure?: DownloadFailureText | null;
  /** Destination choisie : retenue pour la fois suivante. */
  onDestChange?: (dest: DownloadDest) => void;
  /** « Ouvrir », la case cochée. */
  onDownload?: (url: string, dest: DownloadDest) => void;
}): JSX.Element {
  useModal();
  const t = useT();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState(initial);
  const [download, setDownload] = useState(downloadChecked);
  const [dest, setDest] = useState<DownloadDest>(downloadDest);
  // Le message d'échec vaut pour l'URL et la case du retour : retiré dès qu'elles changent.
  const [shownFailure, setShownFailure] = useState(failure);
  const checked = validateUrl(value);
  const canDownload = onDownload !== undefined;
  const urls = recents.filter((r) => r.kind === "url");
  // Manifeste DASH lu par le moteur au lieu d'une ressource seule (retour, case décochée).
  const dashRead = shownFailure?.playlist === "dash";
  // Copie locale DASH demandée : pas avant M8d.
  const dashLater = canDownload && checked.ok && ((download && isDashUrl(checked.url)) || dashRead);
  // Ouverture directe d'une playlist reconnue à son extension : avertissement discret.
  const directWarn = canDownload && !download && checked.ok && !dashRead && (isHlsUrl(checked.url) || isDashUrl(checked.url));
  const blocked = !checked.ok || (download && dashLater);

  useEffect(() => {
    const before = document.activeElement;
    field.current?.focus();
    return () => restoreFocus(before);
  }, []);

  const confirm = (): void => {
    if (!checked.ok || blocked) return;
    if (download && onDownload !== undefined) onDownload(checked.url, dest);
    else onOpen(checked.url);
  };

  const chooseDest = (d: DownloadDest): void => {
    setDest(d);
    onDestChange?.(d);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === "Enter" && e.target === field.current) {
      e.preventDefault();
      confirm();
      return;
    }
    if (e.key === "ArrowDown" && e.target === field.current) {
      const first = dialog.current?.querySelector<HTMLElement>(".open-url-recent-row");
      if (first !== null && first !== undefined) {
        e.preventDefault();
        first.focus();
      }
      return;
    }
    // Entre les URL récentes : flèches.
    if ((e.key === "ArrowDown" || e.key === "ArrowUp") && e.target instanceof HTMLElement) {
      const rows = [...(dialog.current?.querySelectorAll<HTMLElement>(".open-url-recent-row") ?? [])];
      const at = rows.indexOf(e.target);
      if (at >= 0) {
        e.preventDefault();
        if (e.key === "ArrowUp" && at === 0) field.current?.focus();
        else rows[Math.min(Math.max(at + (e.key === "ArrowDown" ? 1 : -1), 0), rows.length - 1)]?.focus();
      }
      return;
    }
    trapTab(e, dialog.current);
  };

  const message = checked.ok ? t(okMessageId(checked.url)) : t(`open-url-err-${checked.reason}`);

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        className="open-url-dialog"
        data-testid="open-url-dialog"
        onKeyDown={onKeyDown}
      >
        <div className="open-url-head">
          <span id={`${id}-title`} className="open-url-title">
            {t("open-url-title")}
          </span>
          <span className="open-url-shortcut mono">Ctrl+U</span>
          <Tooltip content={t("open-url-close-tip")}>
            <button type="button" className="open-url-close" aria-label={t("open-url-close")} onClick={onClose}>
              ×
            </button>
          </Tooltip>
        </div>
        <label htmlFor={`${id}-field`} className="open-url-label">
          {t("open-url-field")}
        </label>
        <input
          ref={field}
          id={`${id}-field`}
          type="text"
          className="open-url-field mono"
          data-testid="open-url-field"
          value={value}
          spellCheck={false}
          autoComplete="off"
          aria-invalid={!checked.ok || undefined}
          aria-describedby={`${id}-msg`}
          placeholder="https://"
          onChange={(e) => {
            setValue(e.currentTarget.value);
            setShownFailure(null);
          }}
        />
        <div
          id={`${id}-msg`}
          className={checked.ok ? "open-url-msg" : "open-url-msg is-error"}
          role="status"
          data-testid="open-url-msg"
        >
          <Led state={checked.ok ? "ok" : value.trim() === "" ? "off" : "err"} size={12} label={t(LED_LABEL_IDS[checked.ok ? "ok" : "err"])} />
          {message}
        </div>
        {canDownload && (
          <div className="open-url-download">
            <Tooltip content={t("open-url-download-tip")}>
              <label className="open-url-check">
                <input
                  type="checkbox"
                  data-testid="open-url-download"
                  checked={download}
                  onChange={(e) => {
                    setDownload(e.currentTarget.checked);
                    setShownFailure(null);
                  }}
                />
                {t("open-url-download")}
              </label>
            </Tooltip>
            <div role="radiogroup" aria-label={t("open-url-dest")} className="open-url-dest" data-testid="open-url-dest">
              <span className="open-url-dest-label">{t("open-url-dest")}</span>
              {(["workspace", "downloads"] as const).map((d) => (
                <Tooltip key={d} content={t(DEST_KEYS[d].tip)}>
                  <label className={download ? "open-url-check" : "open-url-check is-disabled"}>
                    <input
                      type="radio"
                      name={`${id}-dest`}
                      value={d}
                      data-testid={`open-url-dest-${d}`}
                      checked={dest === d}
                      disabled={!download}
                      onChange={() => chooseDest(d)}
                    />
                    {t(DEST_KEYS[d].label)}
                  </label>
                </Tooltip>
              ))}
            </div>
          </div>
        )}
        {directWarn && (
          <div className="open-url-playlist" role="status" data-testid="open-url-direct-warn">
            <Led state="warn" size={12} label={t(LED_LABEL_IDS.warn)} />
            <span>{t("open-url-direct-warn")}</span>
          </div>
        )}
        {dashLater && (
          <div className="open-url-note" role="status" data-testid="open-url-dash-later">
            {t("open-url-dash-later")}
          </div>
        )}
        {shownFailure !== null && shownFailure.playlist === null && (
          <div className="open-url-failure" role="alert" data-testid="open-url-failure">
            <Led state="err" size={12} label={t(LED_LABEL_IDS.err)} />
            <div className="open-url-failure-text">
              <span>{shownFailure.message}</span>
              {shownFailure.detail !== null && <span className="open-url-failure-detail">{shownFailure.detail}</span>}
            </div>
          </div>
        )}
        {urls.length > 0 && (
          <section className="open-url-recent" aria-label={t("open-url-recent")}>
            <span className="open-url-recent-title">{t("open-url-recent")}</span>
            <ul className="open-url-recent-list">
              {urls.map((r) => {
                const url = r.path;
                const { name, host } = urlParts(url);
                return (
                  <li key={url}>
                    <Tooltip content={r.insecureTls === true ? `${t("open-url-recent-tip")}\n${t("open-url-recent-cert-tip")}` : t("open-url-recent-tip")}>
                      <button
                        type="button"
                        className="open-url-recent-row"
                        data-testid="open-url-recent"
                        onClick={() => {
                          setValue(url);
                          field.current?.focus();
                        }}
                      >
                        <Icon name="globe" />
                        <span className="open-url-recent-name mono" translate="no">
                          {name}
                        </span>
                        <span className="open-url-recent-host mono" translate="no">
                          {host}
                        </span>
                        {r.insecureTls === true && (
                          <span className="open-url-recent-cert" data-testid="open-url-recent-cert">
                            <svg width="11" height="11" viewBox="0 0 24 24" aria-hidden="true">
                              <path d={CERT_IGNORED_PATH} />
                            </svg>
                            {t("open-url-recent-cert")}
                          </span>
                        )}
                      </button>
                    </Tooltip>
                  </li>
                );
              })}
            </ul>
          </section>
        )}
        <div className="open-url-foot">
          <span className="open-url-hint">{t("open-url-hint")}</span>
          <Tooltip content={t("open-url-cancel-tip")}>
            <button type="button" className="button button-secondary" onClick={onClose}>
              {t("action-cancel")}
            </button>
          </Tooltip>
          <Tooltip content={t(download ? "open-url-download-go-tip" : "open-url-open-tip")}>
            <button
              type="button"
              className="button button-primary"
              data-testid="open-url-open"
              aria-disabled={blocked || undefined}
              onClick={confirm}
            >
              {t("open-url-open")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
