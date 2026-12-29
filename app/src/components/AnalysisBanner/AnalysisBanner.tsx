// Proposition des analyses (option C, spec M6a §3.8) : le moteur n'a pas lancé les analyses d'office
// (décodage logiciel, ou lancement à la demande) ; un bandeau propose « Lancer » (`start_analysis`)
// ou « Plus tard » ; jamais de lancement implicite. Les genres proposés viennent de `analyses` :
// disponibles, décision automatique prise sans lancement (`auto === false`) et jamais lancés
// (`current === null`). L'état est relu à l'arrivée de `analysis_available`, quand les tâches de la
// session changent, après une relecture de l'état (`resync`) et à l'ouverture de la vue : un
// rechargement de la page retrouve la proposition sans attendre l'événement. Lecture en échec : rien
// n'est proposé (un `start_analysis` en double relance l'analyse en cours depuis le début, voir
// `launch.rs`), l'échec est dit avec « Réessayer ». Un refus du moteur s'affiche dans le bandeau.
//
// Place réservée (`.ab-slot`, 36 px sous les onglets) : la vue ne saute pas quand le bandeau arrive
// ou se retire. Rien à proposer : une ligne d'état discrète la remplit (Ruling 41, décision du
// porteur du 2026-12-23) — analyses en cours, interrompues ou terminées, lancées automatiquement
// (décodage matériel VA-API), buffers qui attendent l'ouverture de l'onglet Timing, ou d'office (réglages), décision attendue à la fin de l'indexation,
// ou non lancées après « Plus tard ». Une source sans aucune analyse (MP4, MOV, fMP4, fragment
// seul : `analyses` n'en annonce aucune) n'a pas de place réservée ; tant que l'état n'est pas lu,
// la place est gardée pour un TS (racine autre que `bmff`), pas pour un MP4.
import { useSessionAction } from "../../hooks/useSessionAction";
import type { AnalysisKind, AnalysisStatus, Settings } from "@contract";
import { useEffect, useState, type JSX } from "react";
import { asFailure } from "../../api/errors";
import { useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { isOutdated } from "../VideoSheet/check";
import "./AnalysisBanner.css";


/**
 * Ce que les réglages et le moteur disent de la raison (jamais déduite d'une absence de piste). Le décodage
 * logiciel n'est nommé que s'il y a une vidéo et qu'elle est, ou serait, décodée ainsi.
 */
function reasonId(video: boolean, decode: string | undefined, hwDecode: string | undefined, launch: string | undefined): string {
  if (video && hwDecode === "off") return "analysis-banner-hw-off";
  if (video && decode === "software") return "analysis-banner-software";
  if (launch === "on_demand") return "analysis-banner-on-demand";
  return "analysis-banner-generic";
}

/**
 * Raisons des genres proposés, telles que le moteur les donne (`AnalysisStatus.wait`), une fois chacune ; sans
 * elles, celle que disent les réglages.
 */
function reasonIds(proposed: readonly Pick<AnalysisStatus, "kind" | "wait">[], settings: Settings | null, video: boolean, decode: string | undefined, hwDecode: string | undefined, launch: string | undefined): string[] {
  const outdated = proposed.filter((a) => isOutdated(a.wait, settings));
  // Le contrôle de la vidéo n'est nommé que s'il est seul dans ce cas.
  const changed = outdated.every((a) => a.kind === "syntax") ? "analysis-banner-settings-changed" : "analysis-banner-settings-changed-all";
  const ids = proposed.map(({ wait }) => {
    if (isOutdated(wait, settings)) return changed;
    switch (wait) {
      case "remote_media":
        return "analysis-banner-remote";
      case "on_demand":
        return "analysis-banner-on-demand";
      case "software_decoding":
        return reasonId(video, decode, hwDecode, undefined);
      case "conformance_off":
        return "analysis-banner-conformance-off";
      case "no_rule":
        return "analysis-banner-no-rule";
      default:
        return reasonId(video, decode, hwDecode, launch);
    }
  });
  return [...new Set(ids)];
}

/**
 * La passe des buffers part seule à l'ouverture de l'onglet Timing : rien à proposer. Le moteur dit alors
 * `on_demand`, comme pour le réglage « à la demande » ; seul `after_index` l'aurait lancée sans l'onglet.
 */
const waitsForTab = (a: AnalysisStatus, settings: Settings | null): boolean =>
  a.kind === "buffers" && a.available && a.auto === false && a.current === null && a.wait === "on_demand" && settings?.timing?.buffers !== "after_index";

type Translate = (id: string, args?: Record<string, string | number>) => string;

/**
 * Ligne d'état quand rien n'est à proposer : `null` si la source n'a aucune analyse. `closed` :
 * « Plus tard » choisi pour la session. `tab` : la passe des buffers attend l'onglet Timing.
 */
function statusText(
  t: Translate,
  analyses: readonly AnalysisStatus[],
  closed: boolean,
  decode: string | undefined,
  policy: string | undefined,
  indexStopped: boolean,
  tab: boolean,
): string | null {
  if (!analyses.some((a) => a.available || a.current !== null)) return null;
  const list = (kinds: readonly AnalysisStatus[]): string =>
    kinds.map((a) => t(`analysis-kind-${a.kind}`)).join(t("analysis-list-separator"));
  const started = analyses.filter((a) => a.current !== null);
  const running = started.filter((a) => a.current?.state === "running");
  const stopped = started.filter((a) => a.current?.state === "cancelled" || a.current?.state === "failed");
  const done = started.filter((a) => a.current?.state === "complete");
  // Dite en dernier ; seule s'il n'y a rien d'autre.
  const withTab = (text: string): string => (tab ? `${text}${t("analysis-status-sep")}${t("analysis-status-buffers-tab")}` : text);
  if (tab && !closed && !indexStopped && analyses.every((a) => a.kind === "buffers" || !a.available)) return t("analysis-status-buffers-tab");
  let text: string;
  if (running.length > 0) text = t("analysis-status-running", { kinds: list(running) });
  else if (stopped.length > 0) text = t("analysis-status-stopped", { kinds: list(stopped) });
  else if (done.length > 0) text = t("analysis-status-done", { kinds: list(done) });
  else if (closed) return t("analysis-status-later");
  // Lancement automatique décidé, tâche pas encore connue : en cours de lancement.
  else if (analyses.some((a) => a.auto === true)) text = t("analysis-status-starting");
  // Index incomplet : le moteur refuserait aussi une demande.
  else if (indexStopped) return t("analysis-status-impossible");
  else return t("analysis-status-waiting");
  // Lancement automatique retenu par le moteur : d'office (réglages) ou d'après le décodage matériel.
  if (!analyses.some((a) => a.auto === true)) return withTab(text);
  const how = policy === "always" ? "analysis-status-auto-always" : decode === "hardware" ? "analysis-status-auto-hw" : null;
  return withTab(how === null ? text : `${text}${t("analysis-status-sep")}${t(how)}`);
}

export function AnalysisBanner(): JSX.Element | null {
  const t = useT();
  const client = useClient();
  const failureText = useFailureText();
  const sessionId = useApp((s) => s.sessionId);
  const available = useApp((s) => s.analysisAvailable);
  // Tâches de la session et leur état (pas leur avancement) : une tâche lancée, finie ou interrompue
  // fait relire l'état des analyses (les tâches finies restent dans `jobs` : leur nombre ne suffit pas).
  const jobStates = useApp((s) =>
    Object.values(s.jobs)
      .filter((j) => j.session === s.sessionId)
      .map((j) => `${j.job}=${j.state}`)
      .join(","),
  );
  // Dernière étape de la session (numéro croissant, jamais plafonné comme la liste).
  const lifecycleSeq = useApp((s) => s.lifecycle.at(-1)?.seq ?? null);
  const decode = useApp((s) => {
    const video = s.session?.file?.video ?? null;
    return video === null ? undefined : s.decodeMode[video];
  });
  const hasVideo = useApp((s) => (s.session?.file?.video ?? null) !== null);
  const settings = useApp((s) => s.settings);
  const hwDecode = useApp((s) => s.settings?.video.hw_decode);
  const policy = useApp((s) => s.settings?.analysis.launch);
  const indexStopped = useApp(
    (s) => s.index?.cancelled === true || Object.values(s.jobs).some((j) => j.session === s.sessionId && j.kind === "index" && (j.state === "failed" || j.state === "cancelled")),
  );
  // Racine MP4 (connue dès la session prête) : pas de place réservée avant la lecture de l'état.
  const bmff = useApp((s) => s.session?.file?.root.type === "bmff");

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
  // Lecture voulue : toute tâche ou étape de la session (une passe tout juste lancée depuis une vue
  // compte) la rend périmée ; tant que sa relecture n'est pas revenue, « Lancer » reste inactif
  // (jamais une passe en cours remplacée par une proposition d'avant son lancement).
  const readKey = `${sessionId ?? ""}:${available === null ? "" : available.join(",")}:${jobStates}:${lifecycleSeq ?? ""}:${reads}`;
  const [proposal, setProposal] = useState<
    | { session: number; key: string; kinds: AnalysisKind[]; analyses: AnalysisStatus[] }
    | { session: number; key: string; failed: Failure }
    | null
  >(null);
  useEffect(() => {
    if (sessionId === null) return undefined;
    let live = true;
    client.answer("analyses", { session: sessionId }).then(
      (v) => {
        const kinds = v.analyses.filter((a) => a.available && a.auto === false && a.current === null).map((a) => a.kind);
        if (live) setProposal({ session: sessionId, key: readKey, kinds, analyses: v.analyses });
      },
      (e: unknown) => {
        if (live) setProposal({ session: sessionId, key: readKey, failed: asFailure(e) });
      },
    );
    return () => {
      live = false;
    };
  }, [client, sessionId, readKey]);

  const [closed, setClosed] = useState<number | null>(null);
  const launch = useSessionAction(sessionId);
  if (sessionId === null) return null;
  /** Place réservée, vide : état pas encore lu (ou illisible sans proposition) d'une source à analyses. */
  const reserved = bmff ? null : <div className="ab-slot" data-testid="analysis-slot" />;
  if (proposal === null || proposal.session !== sessionId) return reserved;
  // Lecture en échec : dite seulement si le moteur a proposé des analyses (événement reçu).
  const failed = "failed" in proposal ? proposal.failed : null;
  if (failed !== null && available === null) return reserved;
  // D'après les réglages du moment : le moteur rend cette raison à chaque lecture, pas à l'ouverture.
  const tab = "analyses" in proposal ? proposal.analyses.filter((a) => waitsForTab(a, settings)).map((a) => a.kind) : [];
  const left = "kinds" in proposal && closed !== sessionId ? proposal.kinds.filter((k) => !tab.includes(k)) : [];
  if (failed === null && left.length === 0) {
    const text = "analyses" in proposal ? statusText(t, proposal.analyses, closed === sessionId, decode, policy, indexStopped, tab.length > 0) : null;
    if (text === null) return null;
    return (
      <div className="ab-slot" data-testid="analysis-slot">
        <div className="ab-status" role="status" aria-label={t("analysis-banner")}>
          <span className="ab-status-text" data-testid="analysis-status">
            {text}
          </span>
        </div>
      </div>
    );
  }
  const state = launch.state;
  const stale = proposal.key !== readKey;

  const run = (): void =>
    launch.run(
      (session) => client.answer("start_analysis", { session, kinds: left }),
      (session) => setClosed(session),
    );
  const list = left.map((k) => t(`analysis-kind-${k}`)).join(t("analysis-list-separator"));
  const error = state !== null && state !== "sent" ? failureText(state).message : null;
  const banner = (
    <div className="ab" role="region" aria-label={t("analysis-banner")} data-testid="analysis-banner">
      <Led state={failed === null ? "info" : "warn"} size={12} label={t(failed === null ? "led-info" : "led-warn")} />
      {failed === null ? (
        <span className="ab-text">
          <span>
            {reasonIds("analyses" in proposal ? proposal.analyses.filter((a) => left.includes(a.kind)) : [], settings, hasVideo, decode, hwDecode, policy)
              .map((id) => t(id))
              .join(" ")}
          </span>{" "}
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
          <button type="button" className="ab-button ab-primary" data-testid="analysis-launch" disabled={state === "sent" || stale} onClick={run}>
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
  return (
    <div className="ab-slot" data-testid="analysis-slot">
      {banner}
    </div>
  );
}
