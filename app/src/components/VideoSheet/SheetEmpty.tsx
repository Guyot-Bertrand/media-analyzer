// États sans fiche (Etats.dc.html, « États M8e ») : pas de vidéo, paramètres actifs illisibles. La cause
// montrée est un message du rapport sur les paramètres de cette séquence, jamais un autre ; l'état du contrôle
// et « Lancer le contrôle » restent dits au-dessus.
import type { CodecName, Event, ReportFilter, ReportRow, SessionId, VideoSequenceView, VideoSheet } from "@contract";
import type { JSX } from "react";
import { useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useMsg, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { NARROW_WIDTH, defaultHidden } from "../AppShell/layout";
import { EmptyState } from "../EmptyState/EmptyState";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { Tooltip } from "../Tooltip/Tooltip";
import { canLaunch, checkOfJob } from "./check";
import { SheetBanner } from "./SheetBanner";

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

/** Messages qui disent pourquoi des paramètres manquent ou ne se lisent pas. */
const CAUSES = [
  "syn-h264-pps-sps-missing",
  "syn-h264-slice-pps-missing",
  "syn-h264-sps-id",
  "syn-h264-sps-chroma-format",
  "syn-h264-sps-bit-depth",
  "syn-h264-sps-frame-num-bits",
  "syn-h264-sps-poc-type",
  "syn-h264-sps-poc-lsb-bits",
  "syn-h264-sps-poc-cycle",
  "syn-hevc-sps-vps-missing",
  "syn-hevc-pps-sps-missing",
  "syn-hevc-slice-pps-missing",
  "syn-hevc-sps-id",
  "syn-hevc-sps-chroma-format",
  "syn-hevc-sps-size",
  "syn-hevc-sps-bit-depth",
  "syn-hevc-sps-poc-lsb-bits",
  "syn-hevc-sps-ctb-size",
  "syn-hevc-max-sub-layers",
  "syn-hevc-sps-st-rps-count",
  "syn-hevc-st-rps",
  "syn-hevc-sps-lt-count",
  "syn-mpeg2-seq-size",
  "vid-order-param-unavailable",
  "vid-pass-encrypted",
] as const;
/** Messages lus pour y trouver celui de la séquence. */
const CAUSES_READ = 200;

/** Aucun jeu de paramètres lisible : dans toute la vidéo (`sheet` et `sequence` absentes), ou dans la séquence. */
export function NoParameters({
  session,
  video,
  codec,
  sheet,
  sequence,
  indexComplete,
  onMessage,
}: {
  session: SessionId;
  video: number;
  codec: CodecName | null;
  sheet: VideoSheet | null;
  sequence: VideoSequenceView | null;
  indexComplete: boolean;
  onMessage: (seq: number) => void;
}): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const file = useApp((s) => s.session?.file ?? null);
  const settings = useApp((s) => s.settings);
  const job = useApp((s) => syntaxJob(s.jobs));
  const taken = useApp((s) => s.videoTaken);
  const ts = file?.root.type === "transport_stream";
  const filter: ReportFilter = { ids: [...CAUSES], ...(ts ? { pids: [{ type: "pid", pid: video }] } : {}) };
  const refreshOn = (e: Event): boolean => e.type === "report_counts" || e.type === "resync";
  const query = useEngineQuery("report_page", { session, filter, from: { type: "start" }, limit: CAUSES_READ }, { refreshOn, version: String(taken) });
  // Un message d'une autre séquence, ou d'une autre vidéo, n'est pas la cause.
  const alone = ts || file?.videos.length === 1;
  const isCause = (r: ReportRow): boolean => {
    if (r.frame == null) return alone && (sequence === null || r.description.id === "vid-pass-encrypted");
    if (r.frame.video !== video) return false;
    return sequence === null || r.description.id === "vid-pass-encrypted" || (r.frame.decode_idx >= sequence.first && r.frame.decode_idx <= sequence.last);
  };
  const page = valueOf(query);
  const cause = page?.rows.find(isCause) ?? null;
  // Sans cause parmi les messages lus : y en a-t-il d'autres, au-delà ou en sourdine ?
  const countsQ = useEngineQuery("report_counts", page !== null && cause === null ? { session, filter } : null, { refreshOn });
  const muted = valueOf(countsQ)?.muted ?? 0;
  // Sans fiche, l'état du contrôle est celui de sa tâche.
  const check = sheet ?? checkOfJob(job, settings);
  const { type } = check.pass;
  const body =
    sheet !== null
      ? t("sheet-unread-body")
      : !indexComplete
        ? t("sheet-no-params-index-stopped")
        : t(codec === "mpeg2" ? "sheet-no-params-mpeg2" : "sheet-no-params-body");
  // Sans cause au rapport : ce qui peut encore la donner.
  const hint =
    cause !== null || (sheet === null && !indexComplete)
      ? null
      : canLaunch(check, settings, job)
        ? "sheet-empty-launch"
        : type === "running" || type === "waiting"
          ? "sheet-empty-running"
          : type === "done" && query.status === "ready"
            ? page !== null && page.total > CAUSES_READ
              ? "sheet-empty-cause-beyond"
              : countsQ.status !== "ready"
                ? null
                : muted > 0
                  ? "sheet-empty-cause-muted"
                  : "sheet-empty-no-cause"
            : null;
  return (
    <>
      {/* Avec une fiche, le bandeau est déjà au-dessus ; index arrêté, le texte dit déjà tout. */}
      {sheet === null && indexComplete && <SheetBanner sheet={check} indexEnded />}
      <div className="vsh-empty" data-testid="sheet-empty">
        <EmptyState led="warn" title={t("sheet-no-params")} body={body} live="status">
          {cause !== null && (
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
          )}
          {hint !== null && <span className="vsh-empty-cause">{t(hint, { count: CAUSES_READ })}</span>}
        </EmptyState>
      </div>
    </>
  );
}
