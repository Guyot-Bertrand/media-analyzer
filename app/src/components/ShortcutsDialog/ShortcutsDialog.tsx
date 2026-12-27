// Dialogue « Raccourcis clavier » (menu Aide) : les raccourcis de l'écran principal, par groupe,
// tirés des constantes du code (`shortcuts.ts`).
import type { JSX } from "react";
import { shortcutLabel } from "../../hooks/useShortcuts";
import { useT } from "../../i18n/I18nProvider";
import { InfoDialog } from "../Dialog/InfoDialog";
import { shortcutGroups } from "./shortcuts";

export function ShortcutsDialog({ onClose }: { onClose: () => void }): JSX.Element {
  const t = useT();
  return (
    <InfoDialog title={t("shortcuts-title")} testId="shortcuts-dialog" onClose={onClose}>
      {shortcutGroups().map((group) => (
        <section key={group.titleId}>
          <h3 className="info-group">{t(group.titleId)}</h3>
          <ul className="info-keys">
            {group.rows.map((row) => (
              <li key={row.labelId}>
                <span>{t(row.labelId)}</span>
                {/* Noms de touches : traduits seulement les touches Maj et Entrée et les libellés de `key-*`. */}
                <kbd
                  className="mono"
                  {...(row.keysLabelId !== undefined || (row.shown === undefined && /Shift|Enter/.test(row.keys[0] ?? "")) ? {} : { translate: "no" as const })}
                >
                  {row.keysLabelId !== undefined
                    ? t(row.keysLabelId)
                    : (row.shown ?? shortcutLabel(row.keys[0] ?? "", t("key-shift"), t("key-enter")))}
                </kbd>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </InfoDialog>
  );
}
