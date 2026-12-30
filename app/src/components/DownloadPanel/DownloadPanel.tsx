// Panneau d'un téléchargement (M8c, M8d ; NET.DL.01 à NET.DL.03 ; sans maquette, Ruling 4 : cadre de
// « Ouvrir une URL », barre de progression de la barre d'état). En cours : octets reçus, total
// s'il est connu (estimé pour une copie locale), débit, et fichiers faits sur total pour une copie
// locale ; « Annuler » (focalisé à l'ouverture, Échap) arrête le téléchargement. Fini avec des
// ressources absentes (copie locale) : leur liste, avec la raison de chacune, puis « et N autres »
// au-delà de celles listées par le moteur ; une URI refusée (`media-analyzer-refused:`) est dite
// refusée ou non résoluble, jamais montrée brute. Copie DASH encore lue sur le
// serveur (`online`) : dite, jamais annoncée comme complète. Copie relancée : fichiers remplacés, et
// fichiers gardés sans que le serveur ait donné leur taille. Copie (M8g) : son vrai dossier dès qu'il existe
// (le nom annoncé a pu être pris entre-temps), et à la fin les fichiers trouvés là sans en faire partie. Le panneau rend le focus à l'élément d'origine
// en se fermant. L'URL est montrée entière (identifiants compris, décision du porteur).
import type { DownloadInfo, MissingCause } from "@contract";
import { useEffect, useId, useRef, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { formatBytes, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { CopyPath } from "../HlsCopyDialog/CopyPath";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "../ErrorDialog/ErrorDialog.css";
import "../OpenUrlDialog/OpenUrlDialog.css";
import "../HlsCopyDialog/HlsCopyDialog.css";
import "./DownloadPanel.css";

/** Préfixe d'une URI refusée qui ne se résout pas (`ma_open::ott::copy::REFUSED_URI`). */
export const REFUSED_PREFIX = "media-analyzer-refused:";

/** URI d'origine d'une URL refusée (décodée si possible), ou `null` pour une autre URL. */
export function refusedUri(url: string): string | null {
  if (!url.startsWith(REFUSED_PREFIX)) return null;
  const raw = url.slice(REFUSED_PREFIX.length);
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

function causeText(cause: MissingCause, t: (id: string, args?: Record<string, string | number>) => string, bytes: (n: number) => string): string {
  switch (cause.type) {
    case "refused":
      return t("download-cause-refused");
    case "unreachable":
      return cause.net.status !== null && cause.net.status !== undefined
        ? t("download-cause-status", { status: cause.net.status })
        : t(cause.net.kind === "protocol" ? "download-cause-protocol" : "download-cause-unreachable");
    case "too_large":
      return t("download-cause-too-large", { limit: bytes(cause.limit) });
    case "not_media":
      return t("download-cause-not-media");
    case "name_collision":
      return t("download-cause-name-collision");
    case "unwritable":
      return t("download-cause-unwritable");
    case "link":
      return t("download-cause-link", { path: cause.path, outside: cause.outside ? "yes" : "no" });
    case "occupied":
      return t("download-cause-occupied", { path: cause.path });
    case "unreadable":
      return t("download-cause-unreadable");
    case "uncopiable":
      return t("download-cause-uncopiable");
    case "mount":
      return t("download-cause-mount", { path: cause.path });
    default: {
      const unknown: never = cause;
      void unknown;
      return "";
    }
  }
}

/** Format d'une copie locale. */
export type CopyKind = "hls" | "dash";

const TITLES: Record<CopyKind, string> = { hls: "download-title-hls", dash: "download-title-dash" };

export function DownloadPanel({
  url,
  info,
  copy,
  live,
  onCancel,
  onClose,
}: {
  url: string;
  /** État rendu par le moteur ; `null` tant que `download_start` n'a pas répondu. */
  info: DownloadInfo | null;
  /** Copie locale de ce format (fichiers comptés, total estimé) ; `null` : ressource seule. */
  copy: CopyKind | null;
  /** Une playlist choisie est en direct : la copie est un instantané. */
  live: boolean;
  onCancel: () => void;
  /** Fermer le panneau d'une copie finie (liste des absents lue). */
  onClose: () => void;
}): JSX.Element {
  useModal();
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const action = useRef<HTMLButtonElement>(null);
  const done = info?.state === "done";

  // « Annuler » focalisé à l'ouverture, « Fermer » une fois fini ; focus rendu à la fermeture.
  useEffect(() => {
    const before = document.activeElement;
    action.current?.focus();
    return () => restoreFocus(before);
  }, []);
  useEffect(() => {
    if (done) action.current?.focus();
  }, [done]);

  const bytes = (n: number): string => formatBytes(n, l);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      if (done) onClose();
      else onCancel();
      return;
    }
    trapTab(e, dialog.current);
  };

  const received = info?.received ?? 0;
  const total = info?.total ?? null;
  // Arrondi vers le bas : 100 % à la fin seulement.
  const percent = total !== null && total > 0 ? Math.min(done ? 100 : 99, Math.floor((received / total) * 100)) : null;
  let progress: string;
  if (info === null) progress = t("download-starting");
  else if (total === null) progress = t("download-progress-unknown", { received: bytes(received) });
  else if (copy !== null && !done) progress = t("download-progress-estimate", { received: bytes(received), total: bytes(total) });
  else progress = t("download-progress", { received: bytes(received), total: bytes(total) });

  // Raisons absentes (moteur antérieur à la ronde 1 de la Tâche 9c) : l'URL seule.
  const missing: { url: string; cause: MissingCause | null; kept?: boolean | null }[] =
    info?.missing_detail ?? (info?.missing ?? []).map((u) => ({ url: u, cause: null }));
  const more = info?.missing_more ?? 0;
  const missingCount = missing.length + more;
  const anyKept = missing.some((m) => m.kept === true);
  const online = info?.online ?? 0;
  const replaced = info?.replaced ?? 0;
  const unverified = info?.unverified ?? 0;
  const repaired = info?.repaired ?? 0;
  const folder = info?.folder ?? null;
  const foreign = info?.foreign ?? [];
  const foreignMore = info?.foreign_more ?? 0;
  const partial = missingCount > 0 || online > 0 || unverified > 0;

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        className="open-url-dialog download-panel"
        data-testid="download-panel"
        data-state={info?.state ?? "starting"}
        onKeyDown={onKeyDown}
      >
        <div className="open-url-head">
          <span id={`${id}-title`} className="open-url-title">
            {t(copy === null ? "download-title" : TITLES[copy])}
          </span>
        </div>
        <span className="download-url mono" translate="no" data-testid="download-url">
          {url}
        </span>
        <div className="download-progress-row">
          <span
            className="download-bar"
            role="progressbar"
            aria-label={t("download-bar")}
            aria-valuemin={0}
            aria-valuemax={100}
            {...(percent === null ? {} : { "aria-valuenow": percent })}
          >
            <span className={percent === null ? "download-fill is-unknown" : "download-fill"} style={{ width: `${percent ?? 100}%` }} />
          </span>
        </div>
        <div className="download-stats" role="status" data-testid="download-stats">
          <span data-testid="download-bytes">{progress}</span>
          {copy !== null && info !== null && (
            <span data-testid="download-files">
              {info.files_total === null
                ? t("download-files-unknown", { done: formatInt(info.files_done, l) })
                : t("download-files", { done: formatInt(info.files_done, l), total: formatInt(info.files_total, l) })}
            </span>
          )}
          {info !== null && !done && <span data-testid="download-rate">{t("download-rate", { rate: bytes(info.rate_bps) })}</span>}
        </div>
        {folder !== null && (
          <div className="copy-folder" data-testid="download-folder">
            <span>{t("download-folder")}</span>
            <CopyPath path={folder} />
          </div>
        )}
        {live && (
          <div className="open-url-msg hls-copy-warn" data-testid="download-live">
            <Led state="warn" size={12} label={t(LED_LABEL_IDS.warn)} />
            {t("download-live", { kind: copy ?? "hls" })}
          </div>
        )}
        {done && (
          <div className="open-url-msg" data-testid="download-finished">
            <Led state={partial ? "warn" : "ok"} size={12} label={t(LED_LABEL_IDS[partial ? "warn" : "ok"])} />
            {t("download-finished", { n: info.files_done, count: formatInt(info.files_done, l), bytes: bytes(info.received) })}
          </div>
        )}
        {done && online > 0 && (
          <div className="open-url-msg hls-copy-warn" data-testid="download-online">
            <Led state="warn" size={12} label={t(LED_LABEL_IDS.warn)} />
            {t("download-online", { n: online, count: formatInt(online, l) })}
          </div>
        )}
        {done && unverified > 0 && (
          <div className="open-url-msg hls-copy-warn" data-testid="download-unverified">
            <Led state="warn" size={12} label={t(LED_LABEL_IDS.warn)} />
            {t("download-unverified", { n: unverified, count: formatInt(unverified, l) })}
          </div>
        )}
        {done && replaced > 0 && (
          <div className="open-url-msg" data-testid="download-replaced">
            {t("download-replaced", { n: replaced, count: formatInt(replaced, l) })}
          </div>
        )}
        {done && repaired > 0 && (
          <div className="open-url-msg" data-testid="download-repaired">
            {t("download-repaired", { n: repaired, count: formatInt(repaired, l) })}
          </div>
        )}
        {done && missingCount > 0 && (
          <section className="download-missing" aria-label={t("download-missing-list")}>
            <span>{t(anyKept ? "download-missing-or-damaged" : "download-missing", { count: missingCount })}</span>
            <ul className="download-missing-list" data-testid="download-missing">
              {missing.map((m, i) => {
                const refused = refusedUri(m.url);
                return (
                  <li key={`${i}-${m.url}`} className="download-missing-row" data-testid="download-missing-row">
                    <span className="mono" translate="no">
                      {refused === null ? m.url : t("download-missing-refused", { uri: refused })}
                    </span>
                    {refused === null && m.cause !== null && (
                      <span className="download-missing-cause">
                        {m.kept === true ? t("download-missing-kept", { cause: causeText(m.cause, t, bytes) }) : causeText(m.cause, t, bytes)}
                      </span>
                    )}
                  </li>
                );
              })}
            </ul>
            {more > 0 && (
              <span className="download-missing-more" data-testid="download-missing-more">
                {t("download-missing-more", { n: more, count: formatInt(more, l) })}
              </span>
            )}
          </section>
        )}
        {done && foreign.length > 0 && (
          <section className="download-missing" data-testid="download-foreign">
            <span id={`${id}-foreign`}>{t("download-foreign")}</span>
            <ul className="download-missing-list" aria-labelledby={`${id}-foreign`}>
              {foreign.map((f) => (
                <li key={f} className="download-missing-row">
                  <span className="mono" translate="no">
                    {f}
                  </span>
                </li>
              ))}
            </ul>
            {foreignMore > 0 && (
              <span className="download-missing-more">{t("download-missing-more", { n: foreignMore, count: formatInt(foreignMore, l) })}</span>
            )}
          </section>
        )}
        <div className="open-url-foot">
          {done ? (
            <Tooltip content={t("download-close-tip")}>
              <button ref={action} type="button" className="button button-primary" data-testid="download-close" onClick={onClose}>
                {t("download-close")}
              </button>
            </Tooltip>
          ) : (
            <Tooltip content={t("download-cancel-tip")}>
              <button ref={action} type="button" className="button button-secondary" data-testid="download-cancel" onClick={onCancel}>
                {t("download-cancel")}
              </button>
            </Tooltip>
          )}
        </div>
      </div>
    </div>,
    document.body,
  );
}
