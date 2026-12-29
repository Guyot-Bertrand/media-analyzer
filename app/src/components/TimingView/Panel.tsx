// Panneau de l'onglet Timing : en-tête toujours visible (repli, voyant, réglages, chiffres, agrandir) et contenu.
// Replié, le contenu est gardé avec son état ; le focus qu'il avait passe à l'en-tête.
import { useLayoutEffect, useRef, type JSX, type ReactNode } from "react";
import { useT } from "../../i18n/I18nProvider";
import type { TimingPanel } from "../../store/app";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";

export function Panel({
  id,
  title,
  tip,
  open,
  maximized,
  led = null,
  tools,
  stats,
  onFold,
  onMaximize,
  children,
}: {
  id: TimingPanel;
  title: string;
  tip: string;
  open: boolean;
  maximized: boolean;
  led?: LedState | null;
  tools?: ReactNode;
  stats?: ReactNode;
  onFold: () => void;
  onMaximize: () => void;
  children: ReactNode;
}): JSX.Element {
  const t = useT();
  const fold = useRef<HTMLButtonElement>(null);
  const body = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!open && body.current?.contains(document.activeElement) === true) fold.current?.focus();
  }, [open]);
  return (
    <section className={`tm-panel tm-panel-${id}`} data-testid={`timing-panel-${id}`} data-open={open} aria-label={title}>
      <div className="tm-head">
        <Tooltip content={`${tip} ${t("timing-fold-tip")}`}>
          <button type="button" ref={fold} className="tm-fold" data-testid={`timing-fold-${id}`} aria-expanded={open} onClick={onFold}>
            <svg width="9" height="9" viewBox="0 0 24 24" aria-hidden="true" className="tm-chevron">
              <path d="M9 6l6 6-6 6" />
            </svg>
            {title}
          </button>
        </Tooltip>
        {led !== null && <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />}
        {tools}
        <div className="tm-spacer" />
        {stats}
        <Tooltip content={t(maximized ? "timing-restore-tip" : "timing-max-tip")}>
          <button type="button" className="tm-icon" data-testid={`timing-max-${id}`} aria-label={t("timing-max", { panel: title })} aria-pressed={maximized} onClick={onMaximize}>
            <svg width="12" height="12" viewBox="0 0 24 24" aria-hidden="true" className="tm-stroke">
              <path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" />
            </svg>
          </button>
        </Tooltip>
      </div>
      <div ref={body} className="tm-body" inert={!open}>
        {children}
      </div>
    </section>
  );
}
