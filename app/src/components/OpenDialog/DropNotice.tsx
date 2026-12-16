// Message sur un dépôt de fichiers (application à fenêtre) : plusieurs fichiers déposés (seul le
// premier est ouvert) ou dossier refusé. Dit quelques secondes (`OpenFlowProvider`), fermé d'un clic.
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import "./DropNotice.css";

export interface Notice {
  /** Clé du message (`ui.ftl`). */
  id: "drop-extra" | "drop-directory";
  args?: { count: number };
}

export function DropNotice({ notice, onClose }: { notice: Notice; onClose: () => void }): JSX.Element {
  const t = useT();
  return (
    <Tooltip content={t("drop-notice-tip")}>
      <button type="button" className="drop-notice" role="status" data-testid="drop-notice" onClick={onClose}>
        {t(notice.id, notice.args)}
      </button>
    </Tooltip>
  );
}
