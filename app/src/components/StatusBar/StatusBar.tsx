// Barre d'état (StatusBar.dc.html, UI.STATUS.01) : fichier ouvert, sa taille et son format
// (`fileFormat` : conteneur, taille des paquets, programmes de l'arbre ; format seul d'un ES), indexation (pourcentage,
// barre et « Annuler » tant qu'elle court ; sa fin, son annulation ou son échec dits ensuite), tâches
// de fond de la session (en cours avec « Annuler », annulée, en échec avec son message), mode de
// décodage de la piste montrée (PERF.HW.01 : ce que le moteur rend, `decode_mode`), journal du moteur
// (`LifecyclePanel`), langue de l'interface et liaison avec le moteur (« Reconnecter »). Rien n'y est
// déduit d'une absence de donnée : un mode inconnu du moteur n'est pas affiché, un index sans
// nouvelle n'est ni « terminé » ni « en cours ». Annonce aux lecteurs d'écran par une région polie qui
// ne change qu'aux changements utiles (fin de l'indexation, repli du décodage, liaison perdue), jamais
// au fil du pourcentage.
import type {
  BmffKindName,
  JobInfo,
  JobKind,
  Language,
  StructureNode,
} from "@contract";
import { useEffect, useId, useRef, useState, type JSX } from "react";
import { asFailure, EngineFailure } from "../../api/errors";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { formatBytes, formatInt } from "../../i18n/format";
import { useAnalyses } from "../../hooks/useAnalyses";
import { useApp, useAppStore, useClient } from "../../store/context";
import { pidHex } from "../DataPanel/labels";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { LifecyclePanel } from "../LifecyclePanel/LifecyclePanel";
import { Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import {
  CERT_IGNORED_PATH,
  LIVE_PATH,
  LOCK_PATH,
  isEncrypted,
} from "../StructureTree/tree";
import { urlParts } from "../OpenUrlDialog/url";
import { isDash, mpdType } from "../StructureTree/dash";
import { useOptionalSettingsFlow } from "../SettingsDialog/settingsFlow";
import { ConformanceStatus, useSaysCheck } from "./ConformanceStatus";
import { fileFormat } from "./fileFormat";
import "./StatusBar.css";

/** Tâches montrées par la barre (l'indexation a sa propre place ; les requêtes différées, aucune). */
const SHOWN_KINDS: readonly JobKind[] = [
  "transport",
  "syntax_check",
  "timing",
  "buffers",
  "export",
  "search_rebuild",
];

/** Dernière tâche (numéro le plus grand) de chaque genre. */
function latestByKind(jobs: Record<number, JobInfo>): Map<JobKind, JobInfo> {
  const out = new Map<JobKind, JobInfo>();
  for (const j of Object.values(jobs)) {
    const prev = out.get(j.kind);
    if (prev === undefined || j.job > prev.job) out.set(j.kind, j);
  }
  return out;
}

/**
 * Tâches d'un genre à montrer : toutes celles en attente ou en cours (plusieurs vidéos ont chacune la leur), sinon la
 * dernière, si elle s'est arrêtée ou a échoué.
 */
function jobsToShow(jobs: Record<number, JobInfo>, kind: JobKind): JobInfo[] {
  const all = Object.values(jobs).filter((j) => j.kind === kind).sort((a, b) => a.job - b.job);
  const active = all.filter((j) => j.state === "pending" || j.state === "running");
  return active.length > 0 ? active : all.slice(-1).filter((j) => j.state !== "done");
}

/** Pourcentage entier, jamais 100 avant la fin (arrondi par défaut). */
function percentOf(done: number, total: number): number {
  if (total <= 0) return 0;
  return Math.min(100, Math.floor((done * 100) / total));
}

/** Demande d'annulation d'une tâche, suivie pour la session qui l'a faite. */
type CancelState = {
  session: number;
  job: number;
  state: "sent" | Failure;
} | null;

export function StatusBar({
  root = null,
}: {
  /** Arbre de structure du fichier (nombre de programmes) ; `null` tant qu'il n'est pas lu. */
  root?: StructureNode | null;
}): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const connection = useApp((s) => s.connection);
  const sessionId = useApp((s) => s.sessionId);
  const file = useApp((s) => s.session?.file ?? null);
  const index = useApp((s) => s.index);
  const jobs = useApp((s) => s.jobs);
  const settings = useApp((s) => s.settings);
  const lifecycle = useApp((s) => s.lifecycle);
  const fallbacks = useApp((s) => s.fallbacks);
  const insecureHosts = useApp((s) => s.insecureHosts);
  const settingsFlow = useOptionalSettingsFlow();
  const mode = useApp((s) => {
    const video = s.current?.video ?? s.session?.file?.video ?? null;
    return video === null ? undefined : s.decodeMode[video];
  });

  // Annulation demandée (indexation ou tâche) : bouton désactivé jusqu'au changement d'état de la
  // tâche, refus du moteur affiché.
  const [cancel, setCancel] = useState<CancelState>(null);
  const cancelJob = (job: number): void => {
    if (sessionId === null) return;
    const session = sessionId;
    setCancel({ session, job, state: "sent" });
    client.call("cancel_job", { session, job }).then(
      () => undefined,
      (e: unknown) => setCancel({ session, job, state: asFailure(e) }),
    );
  };
  const cancelOf = (job: number): "sent" | Failure | null =>
    cancel !== null && cancel.session === sessionId && cancel.job === job
      ? cancel.state
      : null;

  // Reconnexion : en cours, puis échec dit jusqu'à la liaison rétablie ou un nouvel essai.
  // `taking-back` : « Reprendre ici » en cours (libellé de la prise de main gardé jusqu'à l'issue).
  const [reconnect, setReconnect] = useState<
    "idle" | "trying" | "taking-back" | "failed"
  >("idle");
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  // Liaison rétablie (par l'essai ou d'elle-même) : l'échec d'un essai précédent n'est plus dit.
  useEffect(
    () =>
      client.onConnection((up) => {
        if (up) setReconnect("idle");
      }),
    [client],
  );
  const tryReconnect = (): void => {
    setReconnect(connection === "taken-over" ? "taking-back" : "trying");
    store
      .getState()
      .reconnect()
      .then(
        (ok) => {
          if (live.current) setReconnect(ok ? "idle" : "failed");
        },
        () => {
          if (live.current) setReconnect("failed");
        },
      );
  };

  // Langue : réglage du moteur `ui.language` ; refus affiché tant que la langue reste celle d'avant
  // la demande (un changement venu d'ailleurs, réglages ou autre essai, l'efface).
  const [langRefusal, setLangRefusal] = useState<{
    failure: Failure;
    language: Language;
  } | null>(null);
  const setLanguage = (language: Language): void => {
    if (settings === null) return;
    const before = settings.ui.language;
    setLangRefusal(null);
    store
      .getState()
      .saveSettings((fresh) => ({ ...fresh, ui: { ...fresh.ui, language } }))
      .catch((e: unknown) => {
        if (live.current)
          setLangRefusal({ failure: asFailure(e), language: before });
      });
  };
  const langFailure =
    langRefusal !== null && settings?.ui.language === langRefusal.language
      ? langRefusal.failure
      : null;

  const format = file === null ? null : fileFormat(file.root, root);
  const [journalOpen, setJournalOpen] = useState(false);
  const journalButton = useRef<HTMLButtonElement>(null);
  const journalId = useId();
  const offline = connection !== "up";
  const busy =
    reconnect === "trying" ||
    reconnect === "taking-back" ||
    connection === "connecting";
  const takeBack = connection === "taken-over" || reconnect === "taking-back";

  // Indexation : ce que disent l'index publié et la tâche `index` de la session.
  const latest = latestByKind(jobs);
  const saysCheck = useSaysCheck();
  const several = (file?.videos.length ?? 0) > 1;
  const analyses = useAnalyses(several ? sessionId : null);
  const indexJob = latest.get("index") ?? null;
  type IndexView =
    | { kind: "running"; percent: number }
    | { kind: "stale"; percent: number }
    | { kind: "complete" }
    | { kind: "cancelled" }
    | { kind: "failed"; reason: string };
  let indexView: IndexView | null = null;
  if (indexJob?.state === "failed") {
    const error = indexJob.error;
    indexView = {
      kind: "failed",
      reason:
        error === null
          ? t("led-err")
          : failureText(new EngineFailure(error)).message,
    };
  } else if (index?.cancelled === true || indexJob?.state === "cancelled") {
    indexView = { kind: "cancelled" };
  } else if (index?.complete === true) {
    indexView = { kind: "complete" };
  } else if (index !== null) {
    // Liaison perdue : le dernier relevé est dit comme tel, jamais comme une indexation active.
    indexView = {
      kind: offline ? "stale" : "running",
      percent: percentOf(index.bytes_done, index.bytes_total),
    };
  }

  // Tâches de fond montrées : en attente, en cours, annulées ou en échec (une tâche finie s'efface).
  // Le contrôle de la vidéo est dit par le résumé de conformité : une seule fois.
  const shownJobs = SHOWN_KINDS.flatMap((k) => (k === "syntax_check" && saysCheck ? [] : jobsToShow(jobs, k)));
  /** Vidéo d'une tâche, s'il y en a plusieurs ; `null` : inconnue, ou la seule. */
  const videoOf = (job: number): string | null => {
    const video = [...(analyses?.timings ?? []), ...(analyses?.buffers ?? [])].find((x) => x.job === job)?.video;
    if (!several || video === undefined) return null;
    return file?.root.type === "transport_stream" ? pidHex(video) : t("stream-head-track", { id: String(video) });
  };
  const checkJob = latest.get("syntax_check") ?? null;

  const lastFallback = fallbacks.at(-1) ?? null;
  // Région polie : seulement le dernier changement utile (fin de l'indexation, repli du décodage,
  // liaison perdue, prise de main par un autre onglet, reconnexion en échec), jamais le pourcentage ni un cumul d'annonces.
  const indexEnd =
    indexView === null ||
    indexView.kind === "running" ||
    indexView.kind === "stale"
      ? null
      : indexView;
  const events: [key: string | null, text: () => string][] = [
    [
      indexEnd === null ? null : `${sessionId}:${indexEnd.kind}`,
      () =>
        indexEnd?.kind === "failed"
          ? t("status-index-failed", { reason: indexEnd.reason })
          : t(`status-index-${indexEnd?.kind ?? "complete"}`),
    ],
    [
      lastFallback === null ? null : `${sessionId}:${fallbacks.length}`,
      () => (lastFallback === null ? "" : msg(lastFallback.reason)),
    ],
    [
      connection === "down" ? "down" : null,
      () => t("status-connection", { state: "down" }),
    ],
    [
      connection === "taken-over" ? "taken-over" : null,
      () => t("status-connection", { state: "taken-over" }),
    ],
    [connection === "token" ? "token" : null, () => t("err-transport-token")],
    [
      reconnect === "failed" ? "failed" : null,
      () => t("status-reconnect-failed"),
    ],
  ];
  const keys = events.map(([k]) => k).join("|");
  const [announced, setAnnounced] = useState({ keys, text: "" });
  if (announced.keys !== keys) {
    const prev = announced.keys.split("|");
    const changed = events
      .filter(([k], i) => k !== null && k !== prev[i])
      .at(-1);
    setAnnounced({
      keys,
      text: changed === undefined ? announced.text : changed[1](),
    });
  }
  const announce = announced.text;

  const connectionLed: LedState =
    connection === "up" ? "ok" : connection === "connecting" ? "run" : "warn";
  // Source réseau : son hôte, sans les identifiants de l'URL (le nom donne l'URL entière).
  const host = file !== null && /^https?:\/\//i.test(file.path) ? urlParts(file.path).host : "";
  const resolvedLang = locale === "en" ? "en" : locale === "fr" ? "fr" : null;

  return (
    <footer
      className="statusbar sb"
      data-testid="statusbar"
      aria-label={t("region-status")}
    >
      {file === null ? (
        <span className="sb-item">{t("status-no-file")}</span>
      ) : (
        <>
          <Tooltip
            content={[
              t("status-file-tip", { path: file.path }),
              // Aussi ici : une fenêtre étroite les retire de la barre pendant une tâche.
              ...(file.size > 0 ? [`${formatBytes(file.size, l)} · ${t("status-size-tip", { bytes: formatInt(file.size, l) })}`] : []),
              ...(format === null ? [] : [formatParts(format, t, l).map((p) => p.text).join(" · "), formatTip(format, t)]),
            ].join("\n")}
          >
            <span
              className="sb-item sb-file mono"
              tabIndex={0}
              data-testid="status-file"
              translate="no"
            >
              {file.name}
            </span>
          </Tooltip>
          {host !== "" && (
            <Tooltip
              content={`${host}\n${t(file.size > 0 ? "status-host-tip" : "status-host-unsized-tip")}`}
            >
              <span
                className="sb-item sb-host mono"
                tabIndex={0}
                data-testid="status-host"
                translate="no"
              >
                <svg
                  width="12"
                  height="12"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.8"
                  strokeLinecap="round"
                  role="img"
                  aria-label="URL"
                >
                  <path d="M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c3 3.5 3 14.5 0 18M12 3c-3 3.5-3 14.5 0 18" />
                </svg>
                <span className="sb-host-name">{host}</span>
              </span>
            </Tooltip>
          )}
          {/* Taille 0 : inconnue (manifeste sans variante analysée), jamais « 0 o ». */}
          {file.size > 0 && (
            <Tooltip
              content={t("status-size-tip", { bytes: formatInt(file.size, l) })}
            >
              <span
                className="sb-item sb-size mono"
                tabIndex={0}
                data-testid="status-size"
              >
                {formatBytes(file.size, l)}
              </span>
            </Tooltip>
          )}
          <FormatItem format={format} />
          {isDash(root) && root?.kind.type === "manifest" && root.kind.live && (
            <Tooltip content={t("tree-dash-live-tip")}>
              <span
                className="sb-item sb-mark-live"
                tabIndex={0}
                data-testid="status-live-mark"
              >
                <svg
                  width="11"
                  height="11"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="2.2"
                  strokeLinecap="round"
                  aria-hidden="true"
                >
                  <path d={LIVE_PATH} />
                </svg>
                {t("tree-live-badge")}
              </span>
            </Tooltip>
          )}
          {isEncrypted(root) && (
            <Tooltip
              content={t(
                isDash(root) ? "tree-dash-protected-tip" : "status-encrypted-tip",
              )}
            >
              <span
                className="sb-item"
                tabIndex={0}
                data-testid="status-encrypted"
              >
                <svg
                  width="12"
                  height="12"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="2"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  aria-hidden="true"
                >
                  <path d={LOCK_PATH} />
                </svg>
                {t(isDash(root) ? "tree-dash-protected" : "status-encrypted")}
              </span>
            </Tooltip>
          )}
          {insecureHosts.length > 0 && (
            // Certificat ignoré (NET.TLS.02) : une marque, les hôtes (sans doublon) en infobulle ;
            // bouton vers Réglages › Réseau (HANDOFF), qui reprend le focus à leur fermeture.
            <Tooltip
              content={t("status-cert-ignored-tip", {
                n: insecureHosts.length,
                hosts: insecureHosts.join(", "),
              })}
            >
              <button
                type="button"
                className="sb-item sb-mark-cert"
                data-testid="status-cert-ignored"
                data-hosts={insecureHosts.length}
                aria-haspopup="dialog"
                onClick={(e) => {
                  // Focus sur la marque (un clic ne le donne pas partout) : rendu à la fermeture.
                  e.currentTarget.focus();
                  settingsFlow?.openSettings("network");
                }}
              >
                <svg
                  width="11"
                  height="11"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="2"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  aria-hidden="true"
                >
                  <path d={CERT_IGNORED_PATH} />
                </svg>
                {t("status-cert-ignored")}
              </button>
            </Tooltip>
          )}
        </>
      )}
      {indexView !== null && index !== null && (
        <span
          className="sb-group"
          data-testid="status-index"
          data-state={indexView.kind}
        >
          {indexView.kind === "stale" ? (
            <>
              <Tooltip content={t("status-index-stale-tip")}>
                <span className="sb-item" tabIndex={0}>
                  <Led state="off" size={11} label={t("led-off")} />
                  <span data-testid="status-index-text">
                    {t("status-index-stale", {
                      percent: formatInt(indexView.percent, l),
                    })}
                  </span>
                </span>
              </Tooltip>
              <Tooltip content={t("status-cancel-offline-tip")}>
                <button
                  type="button"
                  className="sb-button"
                  data-testid="status-index-cancel"
                  aria-disabled="true"
                >
                  {t("status-index-cancel")}
                </button>
              </Tooltip>
            </>
          ) : indexView.kind === "running" ? (
            <>
              <Tooltip
                content={`${t("status-index-tip")}\n${t("status-index-detail", {
                  done: formatBytes(index.bytes_done, l),
                  total: formatBytes(index.bytes_total, l),
                })}`}
              >
                <span className="sb-item sb-strong" tabIndex={0}>
                  <Led state="run" size={11} label={t("led-run")} />
                  <span data-testid="status-index-text">
                    {t("status-index", {
                      percent: formatInt(indexView.percent, l),
                    })}
                  </span>
                </span>
              </Tooltip>
              <span
                className="sb-progress"
                role="progressbar"
                aria-valuemin={0}
                aria-valuemax={100}
                aria-valuenow={indexView.percent}
                aria-label={t("status-index", {
                  percent: formatInt(indexView.percent, l),
                })}
              >
                <span
                  className="sb-progress-fill"
                  style={{ width: `${indexView.percent}%` }}
                />
              </span>
              <span className="sb-item sb-index-detail mono">
                {t("status-index-detail", {
                  done: formatBytes(index.bytes_done, l),
                  total: formatBytes(index.bytes_total, l),
                })}
              </span>
              <Tooltip content={t("status-index-cancel-tip")}>
                <button
                  type="button"
                  className="sb-button"
                  data-testid="status-index-cancel"
                  aria-disabled={
                    indexJob === null ||
                    cancelOf(indexJob.job) === "sent" ||
                    undefined
                  }
                  onClick={() => {
                    if (indexJob !== null && cancelOf(indexJob.job) !== "sent")
                      cancelJob(indexJob.job);
                  }}
                >
                  {t("status-index-cancel")}
                </button>
              </Tooltip>
              <CancelRefusal
                state={indexJob === null ? null : cancelOf(indexJob.job)}
              />
            </>
          ) : (
            <Tooltip content={t(`status-index-${indexView.kind}-tip`)}>
              <span
                className="sb-item"
                tabIndex={0}
                data-testid="status-index-text"
              >
                <Led
                  state={
                    indexView.kind === "complete"
                      ? "ok"
                      : indexView.kind === "cancelled"
                        ? "warn"
                        : "err"
                  }
                  size={11}
                  label={t(
                    indexView.kind === "complete"
                      ? "led-ok"
                      : indexView.kind === "cancelled"
                        ? "led-warn"
                        : "led-err",
                  )}
                />
                {indexView.kind === "failed"
                  ? t("status-index-failed", { reason: indexView.reason })
                  : t(`status-index-${indexView.kind}`)}
              </span>
            </Tooltip>
          )}
        </span>
      )}
      {shownJobs.map((j) => (
        <JobStatus
          key={j.job}
          job={j}
          video={videoOf(j.job)}
          cancelState={cancelOf(j.job)}
          offline={offline}
          onCancel={() => cancelJob(j.job)}
        />
      ))}
      <ConformanceStatus>
        {checkJob !== null && saysCheck && <JobCancel job={checkJob} cancelState={cancelOf(checkJob.job)} offline={offline} onCancel={() => cancelJob(checkJob.job)} />}
      </ConformanceStatus>
      <div className="sb-spacer" />
      {file !== null && mode !== undefined && (
        <Tooltip content={t("status-decode-tip")}>
          <span
            className="sb-item"
            tabIndex={0}
            data-testid="status-decode"
            data-mode={mode}
          >
            {t("status-decode", { mode })}
          </span>
        </Tooltip>
      )}
      <Tooltip content={t("status-journal-tip")}>
        <button
          ref={journalButton}
          type="button"
          className="sb-button"
          data-testid="status-journal"
          aria-expanded={journalOpen}
          aria-controls={journalId}
          onClick={() => setJournalOpen((o) => !o)}
        >
          {t("status-journal", {
            count: formatInt(lifecycle.length + fallbacks.length, l),
          })}
        </button>
      </Tooltip>
      {journalOpen && (
        <LifecyclePanel
          id={journalId}
          onClose={() => {
            setJournalOpen(false);
            journalButton.current?.focus();
          }}
        />
      )}
      <div className="sb-lang" role="group" aria-label={t("status-lang")}>
        {(["fr", "en"] as const).map((lang) => {
          const inactive = settings === null || connection !== "up";
          return (
            <Tooltip key={lang} content={t("status-lang-tip")}>
              <button
                type="button"
                className="sb-lang-button"
                aria-pressed={resolvedLang === lang}
                aria-disabled={inactive || undefined}
                onClick={() => {
                  if (!inactive) setLanguage(lang);
                }}
              >
                {t(`status-lang-${lang}`)}
              </button>
            </Tooltip>
          );
        })}
      </div>
      {langFailure !== null && (
        <span className="sb-item sb-error" role="alert">
          {t("status-lang-failed", {
            reason: failureText(langFailure).message,
          })}
        </span>
      )}
      <Tooltip
        content={
          connection === "token"
            ? t("err-transport-token")
            : t("status-connection-tip")
        }
      >
        <span
          className="sb-item"
          tabIndex={0}
          data-testid="connection"
          data-state={connection}
        >
          <Led
            state={connectionLed}
            size={11}
            label={t(`led-${connectionLed}`)}
          />
          {t("status-connection", { state: connection })}
        </span>
      </Tooltip>
      {reconnect === "failed" && offline && (
        <span
          className="sb-item sb-error"
          data-testid="status-reconnect-failed"
        >
          {t("status-reconnect-failed")}
        </span>
      )}
      {offline && (
        // Prise de main par un autre onglet : aucun retour automatique, « Reprendre ici » la reprend.
        <Tooltip
          content={t(
            takeBack ? "status-take-back-tip" : "status-reconnect-tip",
          )}
        >
          <button
            type="button"
            className="sb-button"
            data-testid="status-reconnect"
            aria-disabled={busy || undefined}
            onClick={() => {
              if (!busy) tryReconnect();
            }}
          >
            {t(takeBack ? "status-take-back" : "status-reconnect")}
          </button>
        </Tooltip>
      )}
      <span className="sb-live" aria-live="polite" data-testid="status-live">
        {announce}
      </span>
    </footer>
  );
}

/** Nom normatif de la forme d'un MP4 (jamais traduit). */
const BMFF_FORMAT_NAMES = {
  mp4: "MP4",
  mov: "MOV",
  fragmented: "fMP4",
  fragment: "fMP4",
} as const satisfies Record<BmffKindName, string>;

/** Morceaux du format ; `raw` : nom normatif (conteneur, codec), jamais traduit. */
function formatParts(
  format: NonNullable<ReturnType<typeof fileFormat>>,
  t: ReturnType<typeof useT>,
  l: "fr" | "en",
): { text: string; raw?: true }[] {
  switch (format.type) {
    case "es":
      return [{ text: `ES ${format.codec}`, raw: true }];
    case "dash":
      return [
        { text: `DASH · ${mpdType(format.live)}`, raw: true },
        ...(format.periods === null ? [] : [{ text: t("tree-dash-periods", { n: format.periods, count: formatInt(format.periods, l) }) }]),
      ];
    case "mp4":
      return [
        { text: BMFF_FORMAT_NAMES[format.kind], raw: true },
        ...(format.kind === "fragment" ? [{ text: t("status-format-fragment") }] : []),
      ];
    case "ts":
      return [
        { text: "MPEG-2 TS", raw: true },
        { text: t("status-format-packet", { size: formatInt(format.packetSize, l) }) },
        ...(format.programs === null ? [] : [{ text: t("status-format-programs", { n: format.programs, count: formatInt(format.programs, l) }) }]),
      ];
  }
}

function formatTip(format: NonNullable<ReturnType<typeof fileFormat>>, t: ReturnType<typeof useT>): string {
  switch (format.type) {
    case "es":
      return t("status-format-es-tip");
    case "dash":
      return t("status-format-dash-tip");
    case "mp4":
      return t("status-format-mp4-tip");
    case "ts":
      return t("status-format-ts-tip", { arrival: format.arrival });
  }
}

/** Format du fichier : conteneur, taille des paquets et programmes, format d'un ES, ou forme d'un MP4. */
function FormatItem({ format }: { format: ReturnType<typeof fileFormat> }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  if (format === null) return null;
  return (
    <Tooltip content={formatTip(format, t)}>
      <span className="sb-item sb-format" tabIndex={0} data-testid="status-format">
        {formatParts(format, t, l).flatMap((p, i) => [
          ...(i === 0 ? [] : [" · "]),
          <span key={p.text} {...(p.raw === true ? { translate: "no" as const } : {})}>
            {p.text}
          </span>,
        ])}
      </span>
    </Tooltip>
  );
}

/** Refus d'une annulation, dit à côté du bouton. */
function CancelRefusal({
  state,
}: {
  state: "sent" | Failure | null;
}): JSX.Element | null {
  const t = useT();
  const failureText = useFailureText();
  if (state === null || state === "sent") return null;
  return (
    <span className="sb-item sb-error" role="alert">
      {t("status-cancel-failed", { reason: failureText(state).message })}
    </span>
  );
}

/** « Annuler » d'une tâche en attente ou en cours, et le refus de sa demande. */
function JobCancel({
  job,
  cancelState,
  offline,
  onCancel,
}: {
  job: JobInfo;
  cancelState: "sent" | Failure | null;
  /** Liaison perdue : l'état n'est plus suivi, « Annuler » est inactif. */
  offline: boolean;
  onCancel: () => void;
}): JSX.Element {
  const t = useT();
  const active = job.state === "pending" || job.state === "running";
  const inactive = offline || cancelState === "sent";
  return (
    <>
      {active && (
        <Tooltip
          content={t(
            offline ? "status-cancel-offline-tip" : "status-job-cancel-tip",
          )}
        >
          <button
            type="button"
            className="sb-button"
            aria-disabled={inactive || undefined}
            onClick={() => {
              if (!inactive) onCancel();
            }}
          >
            {t("status-index-cancel")}
          </button>
        </Tooltip>
      )}
      <CancelRefusal state={cancelState} />
    </>
  );
}

/** Tâche de fond de la session : en attente ou en cours (avec « Annuler »), annulée, en échec. */
function JobStatus({
  job,
  video,
  cancelState,
  offline,
  onCancel,
}: {
  job: JobInfo;
  /** Vidéo de la tâche, à nommer ; `null` : rien à en dire. */
  video: string | null;
  cancelState: "sent" | Failure | null;
  /** Liaison perdue : l'état n'est plus suivi, « Annuler » est inactif. */
  offline: boolean;
  onCancel: () => void;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const failureText = useFailureText();
  const kind = t(`status-job-${job.kind}`);
  const name = video === null ? kind : t("status-job-video", { job: kind, video });
  const active = job.state === "pending" || job.state === "running";
  let text: string;
  let led: LedState;
  switch (job.state) {
    case "cancelled":
      text = t("status-job-cancelled", { job: name });
      led = "warn";
      break;
    case "failed":
      text = t("status-job-failed", {
        job: name,
        reason:
          job.error === null
            ? t("led-err")
            : failureText(new EngineFailure(job.error)).message,
      });
      led = "err";
      break;
    case "pending":
      text = t("status-job-pending", { job: name });
      led = "run";
      break;
    default:
      text =
        job.progress === null
          ? t("status-job-running", { job: name })
          : t("status-job-percent", {
              job: name,
              percent: formatInt(percentOf(job.progress, 1), l),
            });
      led = "run";
  }
  if (offline && active) led = "off";
  return (
    <span
      className={active ? "sb-group sb-job" : "sb-group sb-job-ended"}
      data-testid={`status-job-${job.kind}`}
      data-state={job.state}
    >
      <Tooltip content={`${text}\n${t("status-job-tip")}`}>
        <span className="sb-item" tabIndex={0}>
          <Led state={led} size={11} label={t(`led-${led}`)} />
          <span className="sb-job-text">{text}</span>
        </span>
      </Tooltip>
      <JobCancel job={job} cancelState={cancelState} offline={offline} onCancel={onCancel} />
    </span>
  );
}
