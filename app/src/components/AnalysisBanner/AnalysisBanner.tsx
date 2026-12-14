// Proposition des analyses (option C, spec M6a §3.8) : à l'arrivée de `analysis_available` (le
// moteur n'a pas lancé les analyses d'office : décodage logiciel, ou lancement à la demande), un
// bandeau propose « Lancer » (`start_analysis` avec les genres reçus) ou « Plus tard » ; jamais de
// lancement implicite. Les genres déjà lancés depuis (vue Transport, vue Syntaxe) sont retirés
// d'après `analyses`, relu quand les tâches de la session changent ; le bandeau disparaît quand
// il ne reste rien à lancer. Un refus du moteur s'affiche dans le bandeau.
import type { AnalysisKind } from "@contract";
import { useEffect, useState, type JSX } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "./AnalysisBanner.css";

export function AnalysisBanner(): JSX.Element | null {
  const t = useT();
  const client = useClient();
  const failureText = useFailureText();
  const sessionId = useApp((s) => s.sessionId);
  const kinds = useApp((s) => s.analysisAvailable);
  const jobCount = useApp((s) => Object.keys(s.jobs).length);
  const software = useApp((s) => {
    const video = s.session?.file?.video ?? null;
    return s.settings?.video.hw_decode === "off" || video === null || s.decodeMode[video] === "software";
  });

  // Genres déjà lancés (relevés par `analyses`), propres à la session qui les a lus.
  const [started, setStarted] = useState<{ session: number; kinds: AnalysisKind[] } | null>(null);
  useEffect(() => {
    if (sessionId === null || kinds === null) return undefined;
    let live = true;
    client.answer("analyses", { session: sessionId }).then(
      (v) => {
        if (live) setStarted({ session: sessionId, kinds: v.analyses.filter((a) => a.current !== null).map((a) => a.kind) });
      },
      // Lecture en échec : les genres de l'événement restent proposés.
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [client, sessionId, kinds, jobCount]);

  const [closed, setClosed] = useState<number | null>(null);
  const [launch, setLaunch] = useState<{ session: number; state: "sent" | Failure } | null>(null);
  if (sessionId === null || kinds === null || closed === sessionId) return null;
  const done = started !== null && started.session === sessionId ? started.kinds : [];
  const left = kinds.filter((k) => !done.includes(k));
  if (left.length === 0) return null;
  const state = launch !== null && launch.session === sessionId ? launch.state : null;

  const run = (): void => {
    const session = sessionId;
    setLaunch({ session, state: "sent" });
    client.answer("start_analysis", { session, kinds: left }).then(
      () => {
        setLaunch(null);
        setClosed(session);
      },
      (e: unknown) => {
        const f = e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
        setLaunch({ session, state: f });
      },
    );
  };
  const list = left.map((k) => t(`analysis-kind-${k}`)).join(t("analysis-list-separator"));
  const error = state !== null && state !== "sent" ? failureText(state).message : null;
  return (
    <div className="ab" role="region" aria-label={t("analysis-banner")} data-testid="analysis-banner">
      <Led state="info" size={12} label={t("led-info")} />
      <span className="ab-text">
        <span>{t(software ? "analysis-banner-software" : "analysis-banner-on-demand")}</span>{" "}
        <span className="ab-kinds">{t("analysis-banner-kinds", { kinds: list })}</span>
      </span>
      {error !== null && (
        <span className="ab-error" role="alert">
          {error}
        </span>
      )}
      <Tooltip content={t("analysis-launch-tip")}>
        <button type="button" className="ab-button ab-primary" data-testid="analysis-launch" disabled={state === "sent"} onClick={run}>
          {t("analysis-launch")}
        </button>
      </Tooltip>
      <Tooltip content={t("analysis-later-tip")}>
        <button type="button" className="ab-button" data-testid="analysis-later" onClick={() => setClosed(sessionId)}>
          {t("analysis-later")}
        </button>
      </Tooltip>
    </div>
  );
}
