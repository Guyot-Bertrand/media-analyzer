// Proposition des analyses (option C, spec M6a §3.8) : le moteur n'a pas lancé les analyses d'office
// (décodage logiciel, ou lancement à la demande) ; un bandeau propose « Lancer » (`start_analysis`)
// ou « Plus tard » ; jamais de lancement implicite. Les genres proposés viennent de `analyses` :
// disponibles, décision automatique prise sans lancement (`auto === false`) et jamais lancés
// (`current === null`). L'état est relu à l'arrivée de `analysis_available`, quand les tâches de la
// session changent, après une relecture de l'état (`resync`) et à l'ouverture de la vue : un
// rechargement de la page retrouve la proposition sans attendre l'événement. Lecture en échec : rien
// n'est proposé (un `start_analysis` en double relance l'analyse en cours depuis le début, voir
// `launch.rs`), l'échec est dit avec « Réessayer ». Un refus du moteur s'affiche dans le bandeau.
import type { AnalysisKind } from "@contract";
import { useEffect, useState, type JSX } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "./AnalysisBanner.css";

function asFailure(e: unknown): Failure {
  return e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
}

/** Ce que les réglages et le moteur disent de la raison (jamais déduite d'une absence de piste). */
function reasonId(decode: string | undefined, hwDecode: string | undefined, launch: string | undefined): string {
  if (decode === "software") return "analysis-banner-software";
  if (hwDecode === "off") return "analysis-banner-hw-off";
  if (launch === "on_demand") return "analysis-banner-on-demand";
  return "analysis-banner-generic";
}

export function AnalysisBanner(): JSX.Element | null {
  const t = useT();
  const client = useClient();
  const failureText = useFailureText();
  const sessionId = useApp((s) => s.sessionId);
  const available = useApp((s) => s.analysisAvailable);
  const jobCount = useApp((s) => Object.keys(s.jobs).length);
  const decode = useApp((s) => {
    const video = s.session?.file?.video ?? null;
    return video === null ? undefined : s.decodeMode[video];
  });
  const hwDecode = useApp((s) => s.settings?.video.hw_decode);
  const policy = useApp((s) => s.settings?.analysis.launch);

  // Relectures demandées : `resync` et « Réessayer ».
  const [reads, setReads] = useState(0);
  useEffect(
    () =>
      client.onEvent((e) => {
        if (e.type === "resync") setReads((n) => n + 1);
      }),
    [client],
  );

  // Genres à proposer, relevés par `analyses` pour la session qui les a lus.
  const [proposal, setProposal] = useState<
    { session: number; kinds: AnalysisKind[] } | { session: number; failed: Failure } | null
  >(null);
  useEffect(() => {
    if (sessionId === null) return undefined;
    let live = true;
    client.answer("analyses", { session: sessionId }).then(
      (v) => {
        const kinds = v.analyses.filter((a) => a.available && a.auto === false && a.current === null).map((a) => a.kind);
        if (live) setProposal({ session: sessionId, kinds });
      },
      (e: unknown) => {
        if (live) setProposal({ session: sessionId, failed: asFailure(e) });
      },
    );
    return () => {
      live = false;
    };
  }, [client, sessionId, available, jobCount, reads]);

  const [closed, setClosed] = useState<number | null>(null);
  const [launch, setLaunch] = useState<{ session: number; state: "sent" | Failure } | null>(null);
  if (sessionId === null || closed === sessionId || proposal === null || proposal.session !== sessionId) return null;
  // Lecture en échec : dite seulement si le moteur a proposé des analyses (événement reçu).
  const failed = "failed" in proposal ? proposal.failed : null;
  if (failed !== null && available === null) return null;
  const left = "kinds" in proposal ? proposal.kinds : [];
  if (failed === null && left.length === 0) return null;
  const state = launch !== null && launch.session === sessionId ? launch.state : null;

  const run = (): void => {
    const session = sessionId;
    setLaunch({ session, state: "sent" });
    client.answer("start_analysis", { session, kinds: left }).then(
      () => {
        setLaunch(null);
        setClosed(session);
      },
      (e: unknown) => setLaunch({ session, state: asFailure(e) }),
    );
  };
  const list = left.map((k) => t(`analysis-kind-${k}`)).join(t("analysis-list-separator"));
  const error = state !== null && state !== "sent" ? failureText(state).message : null;
  return (
    <div className="ab" role="region" aria-label={t("analysis-banner")} data-testid="analysis-banner">
      <Led state={failed === null ? "info" : "warn"} size={12} label={t(failed === null ? "led-info" : "led-warn")} />
      {failed === null ? (
        <span className="ab-text">
          <span>{t(reasonId(decode, hwDecode, policy))}</span>{" "}
          <span className="ab-kinds">{t("analysis-banner-kinds", { kinds: list })}</span>
        </span>
      ) : (
        <span className="ab-text" role="alert" data-testid="analysis-banner-failed">
          {t("analysis-banner-failed", { reason: failureText(failed).message })}
        </span>
      )}
      {error !== null && (
        <span className="ab-error" role="alert">
          {error}
        </span>
      )}
      {failed === null ? (
        <Tooltip content={t("analysis-launch-tip")}>
          <button type="button" className="ab-button ab-primary" data-testid="analysis-launch" disabled={state === "sent"} onClick={run}>
            {t("analysis-launch")}
          </button>
        </Tooltip>
      ) : (
        <Tooltip content={t("analysis-reread-tip")}>
          <button type="button" className="ab-button" data-testid="analysis-reread" onClick={() => setReads((n) => n + 1)}>
            {t("action-retry")}
          </button>
        </Tooltip>
      )}
      <Tooltip content={t("analysis-later-tip")}>
        <button type="button" className="ab-button" data-testid="analysis-later" onClick={() => setClosed(sessionId)}>
          {t("analysis-later")}
        </button>
      </Tooltip>
    </div>
  );
}
