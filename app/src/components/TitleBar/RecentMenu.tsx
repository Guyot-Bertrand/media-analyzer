// Bouton « Récents » de la barre d'outils : ouvre la liste des fichiers récents (`RecentList`, la
// même liste et les mêmes états que l'accueil) dans un panneau sous le bouton. Le focus va à la
// liste ; Entrée ouvre le fichier et ferme le panneau ; Échap ferme et rend le focus au bouton ;
// clic ailleurs ou focus sorti du panneau ferme. Sans récent, le bouton est inactif (focalisable,
// son infobulle le dit). Un fichier disparu est dit « introuvable » par la liste et n'est pas
// ouvert : le moteur ferme le fichier courant à toute ouverture, même en échec ; l'écran principal
// reste donc celui qu'il était, sur son fichier.
import { useEffect, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { useT } from "../../i18n/I18nProvider";
import { useApp } from "../../store/context";
import { Tooltip } from "../Tooltip/Tooltip";
import { RecentList } from "../WelcomeScreen/RecentList";
import { Icon } from "./icons";

export function RecentMenu({ compact, onOpen }: { compact: boolean; onOpen: (path: string) => void }): JSX.Element {
  const t = useT();
  const recent = useApp((s) => s.prefs.recent);
  const empty = recent.length === 0;
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  // Liste vidée (effacée depuis l'accueil, par exemple) : rien à montrer.
  const shown = open && !empty;

  useEffect(() => {
    if (!shown) return;
    root.current?.querySelector<HTMLElement>('[role="listbox"]')?.focus();
    const onDown = (e: MouseEvent): void => {
      if (!(e.target instanceof Node) || !root.current?.contains(e.target)) setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [shown]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (shown && e.key === "Escape") {
      e.preventDefault();
      setOpen(false);
      button.current?.focus();
    }
  };

  return (
    <div
      ref={root}
      className="recent-menu"
      onKeyDown={onKeyDown}
      onBlur={(e) => {
        // Focus sorti du panneau (Tab, clic ailleurs) : fermé.
        if (e.relatedTarget instanceof Node && !root.current?.contains(e.relatedTarget)) setOpen(false);
      }}
    >
      <Tooltip content={t(empty ? "tb-recent-none-tip" : "tb-recent-tip")}>
        <button
          ref={button}
          type="button"
          className="tool-button"
          aria-label={t("tb-recent")}
          aria-haspopup="true"
          aria-expanded={shown}
          aria-disabled={empty || undefined}
          data-testid="toolbar-recent"
          onClick={() => {
            if (!empty) setOpen((o) => !o);
          }}
        >
          <Icon name="recent" />
          {!compact && <span>{t("tb-recent")}</span>}
        </button>
      </Tooltip>
      {shown && (
        <div className="recent-panel" data-testid="recent-panel">
          <RecentList
            recents={recent}
            onOpen={(path, state) => {
              // Fichier que l'hôte dit introuvable : rien n'est ouvert (l'ouverture fermerait le
              // fichier courant pour un échec annoncé) ; la ligne dit déjà pourquoi, le panneau reste.
              if (state.kind === "missing") return;
              setOpen(false);
              onOpen(path);
            }}
          />
        </div>
      )}
    </div>
  );
}
