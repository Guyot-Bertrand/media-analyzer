// Fenêtre de choix d'une copie locale HLS (M8c, NET.DL.02 ; sans maquette, Ruling 4 : dialogue
// modal de « Ouvrir une URL », mêmes fond, bord, cases et boutons). Le plan du moteur
// (`download_plan`) est d'abord demandé pour un choix vide (`variants: []`) : la liste des variantes
// revient même quand les copier toutes dépasserait le budget de lecture du manifeste. Il peut
// prendre jusqu'à une minute (maître et playlists lus) : la fenêtre le dit. Toutes les variantes
// sont cochées d'emblée (« toutes » : `variants: null`) ; chaque changement du choix redemande
// l'estimation, un appel à la fois après un court délai (revue I2).
//
// Estimation : Σ débit déclaré × durée des variantes choisies, comparée à la place libre de la
// destination ; au-delà, « Télécharger » est inactif et la raison dite. Une estimation de 0 est
// « inconnue » (débit ou durée non déclarés), jamais présentée comme tenant dans la place libre.
// Playlist en direct : la copie sera un instantané (avertissement). Maître réécrit (le plan le
// dit, `master_rewritten` : variante, rendu ou playlist I-frame non choisis, URI absolue…) : il
// n'est pas copié octet pour octet (dit sous le choix, Ruling 33). Entrée lance (hors d'une case), Échap ferme, focus piégé puis rendu.
import type { DownloadDest, HlsCopyChoice, HlsCopyPlanView, HlsVariantChoice } from "@contract";
import { useEffect, useId, useLayoutEffect, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { asFailure } from "../../api/errors";
import { formatBytes, formatRate } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useClient } from "../../store/context";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "../ErrorDialog/ErrorDialog.css";
import "../OpenUrlDialog/OpenUrlDialog.css";
import "./HlsCopyDialog.css";

/** Durée « h:mm:ss » ou « m:ss » (chiffres seulement : la même dans les deux langues). */
export function formatClock(seconds: number): string {
  const total = Math.round(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

/** Délai entre le dernier changement du choix et la demande de son estimation (revue I2). */
export const ESTIMATE_DEBOUNCE_MS = 300;

/** Choix envoyé au moteur : toutes cochées ⇒ `null` (toutes, maître copié tel quel). */
function choiceOf(variants: readonly HlsVariantChoice[], checked: ReadonlySet<number>, audio: boolean, iframe: boolean): HlsCopyChoice {
  const all = variants.length > 0 && variants.every((v) => checked.has(v.rank));
  return { variants: all ? null : variants.filter((v) => checked.has(v.rank)).map((v) => v.rank), audio, iframe };
}

type Plan =
  | { status: "pending" }
  | { status: "ready"; view: HlsCopyPlanView }
  | { status: "failed"; message: string; detail: string | null };

export function HlsCopyDialog({
  url,
  dest,
  onStart,
  onClose,
}: {
  url: string;
  dest: DownloadDest;
  /** « Télécharger » : choix fait ; `live` : une playlist choisie est en direct. */
  onStart: (choice: HlsCopyChoice, live: boolean) => void;
  onClose: () => void;
}): JSX.Element {
  useModal();
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const id = useId();
  const client = useClient();
  const failureText = useFailureText();
  const dialog = useRef<HTMLDivElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  /** Variantes proposées (plan du choix vide) ; `null` tant qu'il n'est pas rendu. */
  const [list, setList] = useState<Plan>({ status: "pending" });
  /** Dernière estimation rendue, et le choix (`choiceKey`) qu'elle estime. */
  const [estimated, setEstimated] = useState<{ key: string; plan: Plan } | null>(null);
  const [checked, setChecked] = useState<ReadonlySet<number>>(new Set());
  const [audio, setAudio] = useState(true);
  const [iframe, setIframe] = useState(false);
  /** Une estimation est en vol ; choix à estimer maintenant ; fenêtre encore montée. */
  const inFlight = useRef(false);
  const latest = useRef<string | null>(null);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  useEffect(() => {
    const before = document.activeElement;
    closeButton.current?.focus();
    return () => restoreFocus(before);
  }, []);

  // Liste des variantes : plan d'un choix vide (rendu même au-delà du budget du manifeste).
  useEffect(() => {
    let live = true;
    client.call("download_plan", { url, choice: { variants: [], audio: false, iframe: false }, dest }).then(
      (view) => {
        if (!live) return;
        setList({ status: "ready", view });
        setChecked(new Set(view.variants.map((v) => v.rank)));
      },
      (e: unknown) => {
        if (!live) return;
        const f = failureText(asFailure(e));
        setList({ status: "failed", ...f });
      },
    );
    return () => {
      live = false;
    };
    // Une seule lecture par fenêtre : `failureText` change avec la langue, pas le plan.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, url, dest]);

  const variants = list.status === "ready" ? list.view.variants : [];
  const choice = choiceOf(variants, checked, audio, iframe);
  const none = list.status === "ready" && choice.variants !== null && choice.variants.length === 0;
  const choiceKey = JSON.stringify(choice);

  // Estimation du choix courant (revue I2) : chaque `download_plan` relit les playlists (jusqu'à
  // une minute, sans annulation) ; un seul est donc en vol, demandé `ESTIMATE_DEBOUNCE_MS` après
  // le dernier changement du choix. Une réponse ne vaut que pour le choix courant ; sinon, le
  // choix courant est demandé à son tour. En attente tant qu'aucune réponse n'estime ce choix.
  const wanted = list.status === "ready" && !none ? choiceKey : null;
  const send = useRef<(key: string) => void>(() => undefined);
  useLayoutEffect(() => {
    send.current = (key: string): void => {
      inFlight.current = true;
      const settle = (plan: Plan): void => {
        inFlight.current = false;
        if (!alive.current) return;
        if (key === latest.current) setEstimated({ key, plan });
        else if (latest.current !== null) send.current(latest.current);
      };
      client.call("download_plan", { url, choice: JSON.parse(key) as HlsCopyChoice, dest }).then(
        (view) => settle({ status: "ready", view }),
        (e: unknown) => settle({ status: "failed", ...failureText(asFailure(e)) }),
      );
    };
  });
  useEffect(() => {
    latest.current = wanted;
    if (wanted === null) return;
    const timer = window.setTimeout(() => {
      if (!inFlight.current) send.current(wanted);
    }, ESTIMATE_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [wanted]);
  const estimate: Plan = estimated !== null && estimated.key === choiceKey ? estimated.plan : { status: "pending" };

  const plan = estimate.status === "ready" ? estimate.view : null;
  const unknown = plan !== null && plan.estimate_bytes === 0;
  const tooLarge = plan !== null && !unknown && plan.estimate_bytes > plan.free_bytes;
  // Le moteur dit si le maître sera réécrit (Ruling 33) ; inconnu : rien n'est dit.
  const rewritten = plan?.master_rewritten === true;
  const live = plan?.live === true || (list.status === "ready" && list.view.live);
  const ready = plan !== null && !none && !tooLarge;
  const bytes = (n: number): string => formatBytes(n, l);

  const start = (): void => {
    if (ready && plan !== null) onStart(choice, plan.live);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === "Enter" && !(e.target instanceof HTMLInputElement) && !(e.target instanceof HTMLButtonElement)) {
      e.preventDefault();
      start();
      return;
    }
    trapTab(e, dialog.current);
  };

  const toggle = (rank: number, on: boolean): void => {
    setChecked((c) => {
      const next = new Set(c);
      if (on) next.add(rank);
      else next.delete(rank);
      return next;
    });
  };
  const allChecked = variants.length > 0 && variants.every((v) => checked.has(v.rank));
  const someChecked = variants.some((v) => checked.has(v.rank));

  let reason: JSX.Element | null = null;
  if (none) reason = <span>{t("hls-copy-none")}</span>;
  else if (estimate.status === "failed") {
    reason = (
      <span className="hls-copy-error-text">
        <span>{estimate.message}</span>
        {estimate.detail !== null && <span className="open-url-failure-detail">{estimate.detail}</span>}
      </span>
    );
  } else if (tooLarge && plan !== null) {
    reason = <span>{t("hls-copy-too-large", { estimate: bytes(plan.estimate_bytes), free: bytes(plan.free_bytes) })}</span>;
  }

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        className="open-url-dialog hls-copy-dialog"
        data-testid="hls-copy-dialog"
        onKeyDown={onKeyDown}
      >
        <div className="open-url-head">
          <span id={`${id}-title`} className="open-url-title">
            {t("hls-copy-title")}
          </span>
          <Tooltip content={t("hls-copy-close-tip")}>
            <button ref={closeButton} type="button" className="open-url-close" aria-label={t("hls-copy-close")} onClick={onClose}>
              ×
            </button>
          </Tooltip>
        </div>
        <span className="hls-copy-url mono" translate="no" data-testid="hls-copy-url">
          {url}
        </span>
        <span className="hls-copy-dest">{t(dest === "workspace" ? "hls-copy-dest-workspace" : "hls-copy-dest-downloads")}</span>
        {list.status === "pending" && (
          <div className="open-url-msg" role="status" data-testid="hls-copy-pending">
            <Led state="run" size={12} label={t(LED_LABEL_IDS.run)} />
            {t("hls-copy-pending")}
          </div>
        )}
        {list.status === "failed" && (
          <div className="open-url-failure" role="alert" data-testid="hls-copy-failed">
            <Led state="err" size={12} label={t(LED_LABEL_IDS.err)} />
            <div className="open-url-failure-text">
              <span>{list.message}</span>
              {list.detail !== null && <span className="open-url-failure-detail">{list.detail}</span>}
            </div>
          </div>
        )}
        {list.status === "ready" && (
          <>
            <fieldset className="hls-copy-group">
              <legend className="open-url-recent-title">{t("hls-copy-variants")}</legend>
              <Tooltip content={t("hls-copy-all-tip")}>
                <label className="open-url-check">
                  <input
                    type="checkbox"
                    data-testid="hls-copy-all"
                    checked={allChecked}
                    ref={(el) => {
                      if (el !== null) el.indeterminate = someChecked && !allChecked;
                    }}
                    onChange={(e) => {
                      const on = e.currentTarget.checked;
                      setChecked(new Set(on ? variants.map((v) => v.rank) : []));
                    }}
                  />
                  {t("hls-copy-all")}
                </label>
              </Tooltip>
              <ul className="hls-copy-variants" aria-label={t("hls-copy-variants")}>
                {variants.map((v) => {
                  const size = v.bandwidth * v.duration_s / 8;
                  return (
                    <li key={v.rank}>
                      <label className="open-url-check hls-copy-variant" data-testid="hls-copy-variant">
                        <input type="checkbox" checked={checked.has(v.rank)} onChange={(e) => toggle(v.rank, e.currentTarget.checked)} />
                        <span className="hls-copy-variant-name">{t("hls-copy-variant", { rank: v.rank })}</span>
                        <span className="mono" translate="no">
                          {v.resolution === null ? "" : `${v.resolution[0]}×${v.resolution[1]}`}
                        </span>
                        <span className="mono">{v.bandwidth === 0 ? t("hls-copy-variant-rate-unknown") : formatRate(v.bandwidth, l)}</span>
                        <span className="mono">{v.duration_s === 0 ? t("hls-copy-variant-duration-unknown") : formatClock(v.duration_s)}</span>
                        <span className="mono hls-copy-variant-size">{size === 0 ? t("hls-copy-variant-size-unknown") : `≈ ${bytes(size)}`}</span>
                      </label>
                    </li>
                  );
                })}
              </ul>
            </fieldset>
            <div className="hls-copy-options">
              <Tooltip content={t("hls-copy-audio-tip")}>
                <label className="open-url-check">
                  <input type="checkbox" data-testid="hls-copy-audio" checked={audio} onChange={(e) => setAudio(e.currentTarget.checked)} />
                  {t("hls-copy-audio")}
                </label>
              </Tooltip>
              <Tooltip content={t("hls-copy-iframe-tip")}>
                <label className="open-url-check">
                  <input type="checkbox" data-testid="hls-copy-iframe" checked={iframe} onChange={(e) => setIframe(e.currentTarget.checked)} />
                  {t("hls-copy-iframe")}
                </label>
              </Tooltip>
            </div>
            <div className="open-url-msg" role="status" data-testid="hls-copy-estimate">
              {none ? null : estimate.status === "pending" ? (
                <>
                  <Led state="run" size={12} label={t(LED_LABEL_IDS.run)} />
                  {t("hls-copy-estimating")}
                </>
              ) : plan === null ? null : unknown ? (
                t("hls-copy-estimate-unknown", { free: bytes(plan.free_bytes) })
              ) : (
                t("hls-copy-estimate", { estimate: bytes(plan.estimate_bytes), free: bytes(plan.free_bytes) })
              )}
            </div>
            {live && (
              <div className="open-url-msg hls-copy-warn" data-testid="hls-copy-live">
                <Led state="warn" size={12} label={t(LED_LABEL_IDS.warn)} />
                {t("hls-copy-live")}
              </div>
            )}
            {rewritten && !none && (
              <div className="open-url-msg hls-copy-note" data-testid="hls-copy-rewritten">
                <Led state="info" size={12} label={t(LED_LABEL_IDS.info)} />
                {t("hls-copy-rewritten")}
              </div>
            )}
            {reason !== null && (
              <div className="open-url-msg is-error" role="alert" data-testid="hls-copy-reason">
                <Led state="err" size={12} label={t(LED_LABEL_IDS.err)} />
                {reason}
              </div>
            )}
          </>
        )}
        <div className="open-url-foot">
          <span className="open-url-hint" />
          <Tooltip content={t("hls-copy-cancel-tip")}>
            <button type="button" className="button button-secondary" onClick={onClose}>
              {t("action-cancel")}
            </button>
          </Tooltip>
          <Tooltip content={t("hls-copy-start-tip")}>
            <button
              type="button"
              className="button button-primary"
              data-testid="hls-copy-start"
              aria-disabled={!ready || undefined}
              onClick={start}
            >
              {t("hls-copy-start")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
