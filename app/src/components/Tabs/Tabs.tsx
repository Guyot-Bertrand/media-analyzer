// Barre d'onglets de la vue centrale (Main.dc.html) : onglets à tabulation itinérante (flèches,
// Début, Fin), raccourci Alt+n rappelé dans l'infobulle de chaque onglet. LED d'état à droite du
// libellé pour les onglets qui en ont une (`leds`, voir `tabLed`) : son état est dit par l'infobulle,
// le nom de l'onglet reste son libellé.
import { useRef, type JSX, type KeyboardEvent } from "react";
import { useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import type { TabSpec } from "./tabs";
import "./Tabs.css";

/** Identifiant DOM d'un onglet (et de son panneau, suffixé). */
export const tabDomId = (id: string): string => `tab-${id}`;

/** Nombre d'onglets activables par Alt+1…Alt+n. */
export const ALT_TABS = 9;

export function TabBar({
  tabs,
  active,
  onSelect,
  leds = {},
}: {
  tabs: TabSpec[];
  active: string | null;
  onSelect: (id: string) => void;
  /** LED des onglets qui en portent une, par identifiant d'onglet. */
  leds?: Partial<Record<string, LedState>>;
}): JSX.Element {
  const t = useT();
  const refs = useRef(new Map<string, HTMLButtonElement>());
  const usable = tabs.filter((tab) => tab.available);
  // Sans onglet disponible (aucun fichier), les onglets restent parcourables pour leur infobulle.
  const reachable = usable.length > 0 ? usable : tabs;
  const focusable = active ?? reachable[0]?.id ?? null;

  const onKeyDown = (e: KeyboardEvent<HTMLButtonElement>, id: string): void => {
    const i = reachable.findIndex((tab) => tab.id === id);
    if (i < 0) return;
    const n = reachable.length;
    const next =
      e.key === "ArrowRight"
        ? (i + 1) % n
        : e.key === "ArrowLeft"
          ? (i - 1 + n) % n
          : e.key === "Home"
            ? 0
            : e.key === "End"
              ? n - 1
              : null;
    if (next === null) return;
    e.preventDefault();
    const target = reachable[next];
    if (target === undefined) return;
    if (target.available) onSelect(target.id);
    refs.current.get(target.id)?.focus();
  };

  return (
    <div role="tablist" aria-label={t("views-label")} className="tabbar">
      {tabs.map((tab, i) => {
        const selected = tab.id === active;
        const led = tab.available ? leds[tab.id] : undefined;
        const base = tab.available ? t(tab.tipId ?? `${tab.labelId}-tip`) : t("tab-unavailable-tip");
        const tip = led === undefined ? base : t("tab-led-tip", { tip: base, state: t(LED_LABEL_IDS[led]) });
        return (
          <Tooltip key={tab.id} content={tip} {...(i < ALT_TABS ? { shortcut: `Alt+${i + 1}` } : {})}>
            <button
              ref={(el) => {
                if (el === null) refs.current.delete(tab.id);
                else refs.current.set(tab.id, el);
              }}
              type="button"
              role="tab"
              id={tabDomId(tab.id)}
              aria-selected={selected}
              aria-controls={selected ? `${tabDomId(tab.id)}-panel` : undefined}
              tabIndex={tab.id === focusable ? 0 : -1}
              aria-disabled={!tab.available || undefined}
              className="tab"
              onClick={() => {
                if (tab.available) onSelect(tab.id);
              }}
              onKeyDown={(e) => onKeyDown(e, tab.id)}
            >
              {t(tab.labelId)}
              {led !== undefined && (
                <span className="tab-led" aria-hidden="true" data-testid={`tab-led-${tab.id}`}>
                  <Led state={led} size={10} label={t(LED_LABEL_IDS[led])} />
                </span>
              )}
            </button>
          </Tooltip>
        );
      })}
    </div>
  );
}
