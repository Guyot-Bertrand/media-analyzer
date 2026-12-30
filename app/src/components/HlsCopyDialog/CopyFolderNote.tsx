// Dossier où une copie locale s'écrira, annoncé par le plan avant de lancer (M8g, COPY.PATH.01) : créé
// pour elle dans la destination choisie, ou celui d'une copie de la même adresse, complétée. Un chemin
// que FFmpeg peut lire de travers est signalé, sans rien empêcher ; un chemin refusé est l'échec du plan.
import type { CopyFolder, CopyPathRisk } from "@contract";
import type { JSX } from "react";
import { useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { CopyPath } from "./CopyPath";

const RISKS: Record<CopyPathRisk, string> = { ampersand: "copy-risk-ampersand", dollars: "copy-risk-dollars" };

export function CopyFolderNote({ folder, over = null }: { folder: CopyFolder; over?: { estimate: string; free: string } | null }): JSX.Element {
  const t = useT();
  const warn = (id: string, text: string): JSX.Element => (
    <div key={id} className="open-url-msg hls-copy-warn" data-testid={id}>
      <Led state="warn" size={12} label={t(LED_LABEL_IDS.warn)} />
      {text}
    </div>
  );
  return (
    <>
      <div className="copy-folder" data-testid="copy-folder">
        <span>{t(folder.resumed ? "copy-folder-resumed" : "copy-folder-new")}</span>
        <CopyPath path={folder.path} />
      </div>
      {over !== null && warn("copy-resumed-space", t("copy-resumed-space", over))}
      {folder.risks.map((r) => warn(RISKS[r], t(RISKS[r])))}
    </>
  );
}
