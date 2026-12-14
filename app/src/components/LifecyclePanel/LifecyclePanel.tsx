// Journal du moteur, ouvert depuis la barre d'état (aucune maquette : écart noté dans docs/12) : messages
// du cycle de vie (`lifecycle`, toutes sessions : nettoyage du dossier de travail refusé, illisible ou
// en échec, reconstruction de la recherche en échec avec sa cause, réglages… ; texte rendu par
// `engine.ftl`) et replis du décodage matériel vers le logiciel de la session (`decode`,
// PERF.HW.01). Plus récent en haut. Panneau non modal posé au-dessus de la barre ; Échap ou
// « Fermer » le ferme (le focus revient au bouton du journal).
import type { Severity } from "@contract";
import { useEffect, useRef, type JSX } from "react";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { formatInt } from "../../i18n/format";
import { useApp } from "../../store/context";
import { Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "./LifecyclePanel.css";

const SEVERITY_LED: Record<Severity, LedState> = { error: "err", warning: "warn", info: "info" };

interface Entry {
  key: string;
  led: LedState;
  text: string;
}

export function LifecyclePanel({ id, onClose }: { id: string; onClose: () => void }): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const lifecycle = useApp((s) => s.lifecycle);
  const fallbacks = useApp((s) => s.fallbacks);
  const panel = useRef<HTMLDivElement>(null);

  // Focus sur le panneau à l'ouverture : Échap le ferme aussitôt.
  useEffect(() => {
    panel.current?.focus();
  }, []);

  // Replis (session courante) puis journal, chacun du plus récent au plus ancien.
  const shown: Entry[] = [
    ...fallbacks
      .map((f, i) => ({
        key: `fallback:${i}`,
        led: "warn" as const,
        text: f.presIdx === null ? msg(f.reason) : t("journal-fallback", { pres: formatInt(f.presIdx, l), reason: msg(f.reason) }),
      }))
      .reverse(),
    ...lifecycle.map((m) => ({ key: `seq:${m.seq}`, led: SEVERITY_LED[m.severity], text: msg(m.message) })).reverse(),
  ];

  return (
    <div
      ref={panel}
      id={id}
      className="lp"
      role="region"
      aria-label={t("journal-title")}
      data-testid="lifecycle-panel"
      tabIndex={-1}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          onClose();
        }
      }}
    >
      <div className="lp-head">
        <span className="lp-title">{t("journal-title")}</span>
        <Tooltip content={t("journal-close-tip")}>
          <button type="button" className="lp-close" aria-label={t("journal-close")} onClick={onClose}>
            <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
              <path d="M6 6l12 12M18 6L6 18" />
            </svg>
          </button>
        </Tooltip>
      </div>
      {shown.length === 0 ? (
        <p className="lp-empty">{t("journal-empty")}</p>
      ) : (
        <ul className="lp-list">
          {shown.map((e) => (
            <li key={e.key} className="lp-item" data-testid="lifecycle-item">
              <Led state={e.led} size={11} label={t(`led-${e.led}`)} />
              <span>{e.text}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
