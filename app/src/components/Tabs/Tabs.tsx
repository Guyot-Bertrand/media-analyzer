// Barre d'onglets de la vue centrale (Main.dc.html) : onglets à tabulation itinérante (flèches,
// Début, Fin), raccourci Alt+n rappelé dans l'infobulle de chaque onglet.
import { useRef, type JSX, type KeyboardEvent } from "react";
import { useT } from "../../i18n/I18nProvider";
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
}: {
  tabs: TabSpec[];
  active: string | null;
  onSelect: (id: string) => void;
}): JSX.Element {
  const t = useT();
  const refs = useRef(new Map<string, HTMLButtonElement>());
  const usable = tabs.filter((tab) => tab.available);
  const focusable = active ?? usable[0]?.id ?? null;

  const onKeyDown = (e: KeyboardEvent<HTMLButtonElement>, id: string): void => {
    const i = usable.findIndex((tab) => tab.id === id);
    if (i < 0 || usable.length === 0) return;
    const next =
      e.key === "ArrowRight"
        ? (i + 1) % usable.length
        : e.key === "ArrowLeft"
          ? (i - 1 + usable.length) % usable.length
          : e.key === "Home"
            ? 0
            : e.key === "End"
              ? usable.length - 1
              : null;
    if (next === null) return;
    e.preventDefault();
    const target = usable[next];
    if (target === undefined) return;
    onSelect(target.id);
    refs.current.get(target.id)?.focus();
  };

  return (
    <div role="tablist" aria-label={t("views-label")} className="tabbar">
      {tabs.map((tab, i) => {
        const selected = tab.id === active;
        const tip = tab.available ? t(`${tab.labelId}-tip`) : t("tab-unavailable-tip");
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
              disabled={!tab.available}
              className="tab"
              onClick={() => onSelect(tab.id)}
              onKeyDown={(e) => onKeyDown(e, tab.id)}
            >
              {t(tab.labelId)}
            </button>
          </Tooltip>
        );
      })}
    </div>
  );
}
