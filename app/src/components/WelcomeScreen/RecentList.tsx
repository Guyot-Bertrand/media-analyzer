// Fichiers récents de l'accueil (Accueil.dc.html, UI.WELCOME.01) : nom, taille, emplacement, date
// d'ouverture et état du fichier aujourd'hui, lu par `Host.stat` et comparé à ce qui a été noté à
// son ouverture (taille, date de modification) : disponible, introuvable ou modifié — sans autre
// déduction. Un `Host.stat` en échec se dit (« état inconnu »). Liste en `listbox` à un seul arrêt
// de tabulation (`aria-activedescendant`) : flèches, Début/Fin, Entrée ou clic pour ouvrir.
import { useEffect, useId, useState, type JSX, type KeyboardEvent } from "react";
import type { FileStat } from "../../api/types";
import { formatBytes, formatDate } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useHost } from "../../store/context";
import type { RecentFile } from "../../store/prefs";
import { dirOf } from "../ExportDialog/ExportDialog";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Icon } from "../TitleBar/icons";
import { Tooltip } from "../Tooltip/Tooltip";
import { urlParts } from "../OpenUrlDialog/url";
import "./WelcomeScreen.css";

/** État d'un fichier récent. */
export type RecentState =
  | { kind: "checking" }
  | { kind: "ok" }
  | { kind: "missing" }
  | { kind: "changed"; stat: FileStat }
  | { kind: "unknown" };

/**
 * État d'un récent d'après `Host.stat` : absent (ou pas un fichier) ⇒ introuvable ; taille ou
 * date de modification différentes de celles notées à l'ouverture ⇒ modifié (une valeur non notée
 * ne se compare pas).
 */
export function recentState(r: RecentFile, stat: FileStat | null): RecentState {
  // URL : rien à lire sur l'hôte, état inconnu jusqu'à l'ouverture.
  if (r.kind === "url") return { kind: "unknown" };
  if (stat === null || !stat.isFile) return { kind: "missing" };
  const sizeChanged = r.size !== null && stat.size !== r.size;
  const dateChanged = r.modifiedMs !== null && stat.modifiedMs !== r.modifiedMs;
  return sizeChanged || dateChanged ? { kind: "changed", stat } : { kind: "ok" };
}

const STATE_LED: Record<RecentState["kind"], LedState> = {
  checking: "run",
  ok: "ok",
  missing: "warn",
  changed: "warn",
  unknown: "off",
};

function nameOf(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

export function RecentList({
  recents,
  onOpen,
}: {
  recents: readonly RecentFile[];
  /** Ouvre un fichier ; l'état lu du fichier est donné (l'appelant peut refuser un fichier introuvable). */
  onOpen: (path: string, state: RecentState) => void;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const lang = locale === "en" ? "en" : "fr";
  const host = useHost();
  const forget = useApp((s) => s.prefs.forgetUrlCredentials);
  const id = useId();
  /** États lus pour la liste `list` ; ceux d'une liste précédente ne valent plus. */
  const [checked, setChecked] = useState<{ list: readonly RecentFile[]; states: ReadonlyMap<string, RecentState> }>(
    () => ({ list: recents, states: new Map() }),
  );
  const states: ReadonlyMap<string, RecentState> = checked.list === recents ? checked.states : new Map();
  const [active, setActive] = useState(0);

  // État de chaque récent, relu quand la liste change ; une réponse d'une liste précédente est
  // ignorée.
  useEffect(() => {
    let current = true;
    for (const r of recents) {
      const settle = (s: RecentState): void => {
        if (!current) return;
        setChecked((c) => ({
          list: recents,
          states: new Map(c.list === recents ? c.states : []).set(r.path, s),
        }));
      };
      // Une URL ne se lit pas par l'hôte : pas de `stat`, état inconnu.
      if (r.kind === "url") {
        settle(recentState(r, null));
        continue;
      }
      host.stat(r.path).then(
        (stat) => settle(recentState(r, stat)),
        (e: unknown) => {
          console.error("recent file stat failed", e);
          settle({ kind: "unknown" });
        },
      );
    }
    return () => {
      current = false;
    };
  }, [recents, host]);

  const count = recents.length;
  const index = Math.min(active, count - 1);
  const onKeyDown = (e: KeyboardEvent<HTMLUListElement>): void => {
    const moves: Record<string, number> = {
      ArrowDown: Math.min(index + 1, count - 1),
      ArrowUp: Math.max(index - 1, 0),
      Home: 0,
      End: count - 1,
    };
    const next = moves[e.key];
    if (next !== undefined) {
      e.preventDefault();
      setActive(next);
      document.getElementById(`${id}-${next}`)?.scrollIntoView?.({ block: "nearest" });
      return;
    }
    const r = recents[index];
    if (e.key === "Enter" && r !== undefined) {
      e.preventDefault();
      onOpen(r.path, states.get(r.path) ?? { kind: "checking" });
    }
  };

  return (
    <div className="recent-table">
      <div className="recent-head" aria-hidden="true">
        <span className="recent-col-name">{t("recent-col-name")}</span>
        <span className="recent-col-size">{t("recent-col-size")}</span>
        <span className="recent-col-dir">{t("recent-col-dir")}</span>
        <span className="recent-col-opened">{t("recent-col-opened")}</span>
        <span className="recent-col-state">{t("recent-col-state")}</span>
      </div>
      <Tooltip content={t("recent-list-tip")} hover={false}>
        <ul
          role="listbox"
          aria-label={t("recent-list-label")}
          aria-activedescendant={count === 0 ? undefined : `${id}-${index}`}
          tabIndex={0}
          className="recent-list"
          data-testid="recent-list"
          onKeyDown={onKeyDown}
        >
          {recents.map((r, i) => {
            const state = states.get(r.path) ?? { kind: "checking" };
            const isUrl = r.kind === "url";
            // Une URL se montre entière (identifiants compris) dans l'infobulle ; la ligne en
            // donne le nom et l'hôte.
            const shownPath = r.path;
            const parts = isUrl ? urlParts(shownPath) : null;
            let info: string | null = null;
            if (isUrl) info = t(forget ? "recent-info-url-bare" : "recent-info-url");
            else if (state.kind === "missing") info = t("recent-info-missing");
            else if (state.kind === "unknown") info = t("recent-info-unknown");
            else if (state.kind === "changed") {
              info = t("recent-info-changed", {
                size: formatBytes(state.stat.size, lang),
                date: formatDate(state.stat.modifiedMs, lang),
              });
            }
            return (
              <Tooltip
                key={r.path}
                content={
                  // Fichier téléchargé (NET.DL.01) : l'URL d'origine, entière, sous le chemin.
                  r.origin === undefined
                    ? t("recent-row-tip", { path: shownPath })
                    : `${t("recent-row-tip", { path: shownPath })}\n${t("recent-origin", { url: r.origin })}`
                }
              >
                <li
                  id={`${id}-${i}`}
                  role="option"
                  aria-selected={i === index}
                  className={state.kind === "missing" ? "recent-row is-missing" : "recent-row"}
                  data-testid="recent-row"
                  data-state={state.kind}
                  onClick={() => {
                    setActive(i);
                    onOpen(r.path, state);
                  }}
                >
                  <span className="recent-col-name">
                    {/* Nom et dossier venus du système de fichiers : jamais traduits. */}
                    <span className="recent-name-line">
                      {isUrl && <Icon name="globe" size={13} />}
                      <span className="recent-name mono" translate="no">
                        {parts === null ? nameOf(r.path) : parts.name}
                      </span>
                    </span>
                    {info !== null && (
                      <span className="recent-info" data-testid="recent-info">
                        {info}
                      </span>
                    )}
                  </span>
                  <span className="recent-col-size mono" data-testid="recent-size">
                    {r.size === null || isUrl ? t("recent-size-unknown") : formatBytes(r.size, lang)}
                  </span>
                  <span className="recent-col-dir mono" data-testid="recent-dir" translate="no">
                    {parts === null ? dirOf(r.path) : parts.host}
                  </span>
                  <span className="recent-col-opened" data-testid="recent-opened">
                    {formatDate(r.openedAt, lang)}
                  </span>
                  <span className="recent-col-state" data-testid="recent-state">
                    <Led state={STATE_LED[state.kind]} size={11} label={t(LED_LABEL_IDS[STATE_LED[state.kind]])} />
                    {t(`recent-state-${state.kind}`)}
                  </span>
                </li>
              </Tooltip>
            );
          })}
        </ul>
      </Tooltip>
    </div>
  );
}
