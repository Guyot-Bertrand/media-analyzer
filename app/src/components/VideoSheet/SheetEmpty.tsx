// États sans fiche (Etats.dc.html, « États M8e ») : pas de vidéo, paramètres actifs illisibles. La cause
// montrée est le premier message d'erreur du rapport sur cette vidéo ; sans contrôle fait, elle peut encore
// manquer, et « Lancer le contrôle » est là pour la trouver.
import type { CodecName, SessionId, VideoSheet } from "@contract";
import type { JSX } from "react";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useMsg, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { NARROW_WIDTH, defaultHidden } from "../AppShell/layout";
import { EmptyState } from "../EmptyState/EmptyState";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { Tooltip } from "../Tooltip/Tooltip";
import { LaunchCheck, canLaunch, waitOf } from "./SheetBanner";

/** Contenu sans flux vidéo ; `searching` : l'indexation peut encore en trouver un. */
export function NoVideo({ searching }: { searching: boolean }): JSX.Element {
  const t = useT();
  const store = useAppStore();
  const showStructure = (): void => {
    const s = store.getState();
    const hidden = s.prefs.hidden ?? defaultHidden(window.innerWidth < NARROW_WIDTH);
    s.updatePrefs({ hidden: { ...hidden, structure: false } });
  };
  if (searching) return <EmptyState led="run" title={t("sheet-no-video-yet")} live="status" />;
  return (
    <EmptyState led="off" title={t("sheet-no-video")} body={t("sheet-no-video-body")}>
      <Tooltip content={t("sheet-show-structure-tip")}>
        <button type="button" className="button button-secondary" onClick={showStructure}>
          {t("sheet-show-structure")}
        </button>
      </Tooltip>
    </EmptyState>
  );
}

/** Aucun jeu de paramètres lisible : dans toute la vidéo (`sheet` absente), ou dans la séquence. */
export function NoParameters({
  session,
  video,
  codec,
  sheet,
  indexComplete,
  onMessage,
}: {
  session: SessionId;
  video: number;
  codec: CodecName | null;
  sheet: VideoSheet | null;
  indexComplete: boolean;
  onMessage: (seq: number) => void;
}): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const ts = useApp((s) => s.session?.file?.root.type === "transport_stream");
  const job = useApp((s) => syntaxJob(s.jobs));
  const query = useEngineQuery(
    "report_page",
    {
      session,
      filter: { severities: ["error"], families: ["syntax", "video"], ...(ts ? { pids: [{ type: "pid", pid: video }] } : {}) },
      from: { type: "start" },
      limit: 1,
    },
    { refreshOn: (e) => e.type === "report_counts" || e.type === "resync" },
  );
  const cause = valueOf(query)?.rows[0] ?? null;
  // Sans fiche, l'état du contrôle est celui de sa tâche.
  const launch = sheet !== null ? canLaunch(sheet) : indexComplete && (job === null || job.state === "cancelled" || job.state === "failed");
  const body =
    sheet !== null
      ? t("sheet-unread-body")
      : !indexComplete
        ? t("sheet-no-params-index-stopped")
        : t(codec === "mpeg2" ? "sheet-no-params-mpeg2" : "sheet-no-params-body");
  return (
    <div className="vsh-empty" data-testid="sheet-empty">
      <EmptyState led="warn" title={t("sheet-no-params")} body={body} live="status">
        {cause !== null ? (
          <>
            <span className="vsh-empty-cause" data-testid="sheet-empty-cause">
              {msg(cause.description)}
            </span>
            <Tooltip content={t("sheet-message-tip")}>
              <button type="button" className="button button-secondary" onClick={() => onMessage(cause.seq)}>
                {t("sheet-go-message")}
              </button>
            </Tooltip>
          </>
        ) : (
          launch && (
            <>
              <span className="vsh-empty-cause">{`${sheet?.pass.type === "off" ? `${t(waitOf(sheet.wait).id)} ` : ""}${t("sheet-empty-launch")}`}</span>
              <LaunchCheck again={sheet !== null ? sheet.pass.type !== "off" : job !== null} />
            </>
          )
        )}
      </EmptyState>
    </div>
  );
}
