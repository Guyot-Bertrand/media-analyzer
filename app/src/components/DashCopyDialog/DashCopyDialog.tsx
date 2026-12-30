// Fenêtre de choix d'une copie locale DASH (M8d, NET.DL.03 ; sans maquette : gabarit de la copie
// HLS, `HlsCopyDialog`). Le plan du moteur (`download_plan_dash`) est d'abord demandé pour un choix
// vide : toutes les Representations du MPD reviennent, même quand les copier toutes dépasserait un
// budget. Vidéos (et contenus d'un autre genre) : une case chacune, groupées par Period puis
// AdaptationSet ; audio, sous-titres et vignettes : une option chacun (tout ou rien), inactive si le
// MPD n'en porte pas. Tout ce que le MPD porte est coché d'emblée ; chaque changement redemande
// l'estimation (`useCopyEstimate`).
//
// La fenêtre dit avant de lancer ce que la copie ne sera pas : Representations non choisies (non
// copiées), bases ajoutées parce qu'une couche choisie en dépend, Representations lues en ligne (`online` : copie pas entièrement hors ligne), instantané d'un direct, éléments xlink ni résolus ni copiés.
// Elle montre le dossier où la copie s'écrira et les risques de son chemin (M8g, `CopyFolderNote`) ; un
// dossier choisi refusé est l'échec du plan, dit ici, avant tout lancement.
// Entrée lance (hors d'une case), Échap ferme, focus piégé puis rendu.
import type { DashCopyChoiceView, DashCopyPlanView, DashRepChoice, DashRepKey, DownloadDest } from "@contract";
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { formatBytes, formatInt, formatRate } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useClient } from "../../store/context";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { CopyFolderNote } from "../HlsCopyDialog/CopyFolderNote";
import { announcedFolder, localDate, useCopyEstimate, useCopyList } from "../HlsCopyDialog/useCopyEstimate";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "../ErrorDialog/ErrorDialog.css";
import "../OpenUrlDialog/OpenUrlDialog.css";
import "../HlsCopyDialog/HlsCopyDialog.css";
import "./DashCopyDialog.css";

const keyOf = (k: DashRepKey): string => `${k.period}:${k.aset}:${k.rep}`;

/** Representation à cocher une à une (les autres suivent leur option). */
const isListed = (r: DashRepChoice): boolean => r.kind === "video" || r.kind === "other";

/** Representations à cocher, par AdaptationSet, dans l'ordre du MPD. */
function setsOf(reps: readonly DashRepChoice[]): { key: string; reps: DashRepChoice[] }[] {
  const sets = new Map<string, DashRepChoice[]>();
  for (const r of reps) {
    const key = `${r.key.period}:${r.key.aset}`;
    const set = sets.get(key);
    if (set === undefined) sets.set(key, [r]);
    else set.push(r);
  }
  return [...sets].map(([key, list]) => ({ key, reps: list }));
}

/** Options (tout ou rien) : genre, nom du champ du choix, libellé et infobulle. */
const OPTIONS = [
  { kind: "audio", field: "audio", label: "dash-copy-audio", tip: "dash-copy-audio-tip" },
  { kind: "text", field: "text", label: "dash-copy-text", tip: "dash-copy-text-tip" },
  { kind: "image", field: "images", label: "dash-copy-images", tip: "dash-copy-images-tip" },
] as const;

type Options = Record<(typeof OPTIONS)[number]["field"], boolean>;

/** Choix envoyé au moteur : toutes les vidéos, et elles seules ⇒ `reps: null`. */
function choiceOf(listed: readonly DashRepChoice[], checked: ReadonlySet<string>, options: Options): DashCopyChoiceView {
  const all = listed.every((r) => checked.has(keyOf(r.key)) === (r.kind === "video"));
  return { reps: all ? null : listed.filter((r) => checked.has(keyOf(r.key))).map((r) => r.key), ...options };
}

export function DashCopyDialog({
  url,
  dest,
  onStart,
  onClose,
}: {
  url: string;
  dest: DownloadDest;
  /** « Télécharger » : choix fait ; `live` : le MPD est en direct ; `folder` : nom de dossier annoncé. */
  onStart: (choice: DashCopyChoiceView, live: boolean, folder: string | null) => void;
  onClose: () => void;
}): JSX.Element {
  useModal();
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const id = useId();
  const client = useClient();
  const dialog = useRef<HTMLDivElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const [checked, setChecked] = useState<ReadonlySet<string>>(new Set());
  const [options, setOptions] = useState<Options>({ audio: false, text: false, images: false });

  useEffect(() => {
    const before = document.activeElement;
    closeButton.current?.focus();
    return () => restoreFocus(before);
  }, []);

  const planOf = (choice: DashCopyChoiceView): Promise<DashCopyPlanView> => client.call("download_plan_dash", { url, choice, dest, date: localDate() });
  const list = useCopyList(
    `${dest} ${url}`,
    () => planOf({ reps: [], audio: false, text: false, images: false }),
    (view) => {
      const has = (kind: string): boolean => view.reps.some((r) => r.kind === kind);
      setChecked(new Set(view.reps.filter(isListed).map((r) => keyOf(r.key))));
      setOptions({ audio: has("audio"), text: has("text"), images: has("image") });
    },
  );

  const reps = list.status === "ready" ? list.view.reps : [];
  const listed = reps.filter(isListed);
  const choice = choiceOf(listed, checked, options);
  const none = list.status === "ready" && checked.size === 0 && !options.audio && !options.text && !options.images;
  const { estimate, last } = useCopyEstimate(list.status === "ready" && !none ? choice : null, planOf);

  const plan = estimate.status === "ready" ? estimate.view : null;
  const unknown = plan !== null && plan.estimate_bytes === 0;
  // Dossier annoncé avec la liste, puis pour le choix courant : dit avant que « Télécharger » soit actif.
  const folder = announcedFolder(list, last);
  // L'estimation vaut pour tout le choix : une copie complétée n'écrit que ce qui lui manque, et le moteur
  // juge de la place au lancement.
  const over = plan !== null && !unknown && plan.estimate_bytes > plan.free_bytes;
  const resumed = plan?.folder?.resumed === true;
  const tooLarge = over && !resumed;
  const ready = plan !== null && !none && !tooLarge;
  const left = plan === null ? 0 : plan.reps.filter((r) => !r.chosen).length;
  // Bases ajoutées par le moteur : une couche cochée en dépend.
  const added = plan === null || estimate.status !== "ready" ? 0 : plan.reps.filter((r) => r.chosen && isListed(r) && !checked.has(keyOf(r.key))).length;
  const live = plan?.live === true || (list.status === "ready" && list.view.live);
  const xlinks = list.status === "ready" ? list.view.xlinks : 0;
  const bytes = (n: number): string => formatBytes(n, l);

  const start = (): void => {
    if (ready && plan !== null) onStart(choice, plan.live, plan.folder?.name ?? null);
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

  const toggle = (key: string, on: boolean): void => {
    setChecked((c) => {
      const next = new Set(c);
      if (on) next.add(key);
      else next.delete(key);
      return next;
    });
  };
  const allChecked = listed.length > 0 && listed.every((r) => checked.has(keyOf(r.key)));

  let reason: ReactNode = null;
  if (none) reason = <span>{t("dash-copy-none")}</span>;
  else if (estimate.status === "failed") {
    reason = (
      <span className="hls-copy-error-text">
        <span>{estimate.message}</span>
        {estimate.detail !== null && <span className="open-url-failure-detail">{estimate.detail}</span>}
      </span>
    );
  } else if (tooLarge && plan !== null) {
    reason = <span>{t("dash-copy-too-large", { estimate: bytes(plan.estimate_bytes), free: bytes(plan.free_bytes) })}</span>;
  }

  const note = (testId: string, state: "warn" | "info", text: string): JSX.Element => (
    <div className={`open-url-msg ${state === "warn" ? "hls-copy-warn" : "hls-copy-note"}`} data-testid={testId}>
      <Led state={state} size={12} label={t(LED_LABEL_IDS[state])} />
      {text}
    </div>
  );

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        className="open-url-dialog hls-copy-dialog"
        data-testid="dash-copy-dialog"
        onKeyDown={onKeyDown}
      >
        <div className="open-url-head">
          <span id={`${id}-title`} className="open-url-title">
            {t("dash-copy-title")}
          </span>
          <Tooltip content={t("hls-copy-close-tip")}>
            <button ref={closeButton} type="button" className="open-url-close" aria-label={t("hls-copy-close")} onClick={onClose}>
              ×
            </button>
          </Tooltip>
        </div>
        <span className="hls-copy-url mono" translate="no" data-testid="dash-copy-url">
          {url}
        </span>
        <span className="hls-copy-dest">{t(dest === "workspace" ? "hls-copy-dest-workspace" : "hls-copy-dest-downloads")}</span>
        {list.status === "pending" && (
          <div className="open-url-msg" role="status" data-testid="dash-copy-pending">
            <Led state="run" size={12} label={t(LED_LABEL_IDS.run)} />
            {t("dash-copy-pending")}
          </div>
        )}
        {list.status === "failed" && (
          <div className="open-url-failure" role="alert" data-testid="dash-copy-failed">
            <Led state="err" size={12} label={t(LED_LABEL_IDS.err)} />
            <div className="open-url-failure-text">
              <span>{list.message}</span>
              {list.detail !== null && <span className="open-url-failure-detail">{list.detail}</span>}
            </div>
          </div>
        )}
        {list.status === "ready" && (
          <>
            {listed.length > 0 && (
              <fieldset className="hls-copy-group">
                <legend className="open-url-recent-title">{t("dash-copy-reps")}</legend>
                <Tooltip content={t("dash-copy-all-tip")}>
                  <label className="open-url-check">
                    <input
                      type="checkbox"
                      data-testid="dash-copy-all"
                      checked={allChecked}
                      ref={(el) => {
                        if (el !== null) el.indeterminate = checked.size > 0 && !allChecked;
                      }}
                      onChange={(e) => setChecked(new Set(e.currentTarget.checked ? listed.map((r) => keyOf(r.key)) : []))}
                    />
                    {t("dash-copy-all")}
                  </label>
                </Tooltip>
                <ul className="dash-copy-sets" aria-label={t("dash-copy-reps")}>
                  {setsOf(listed).map((set) => {
                    const first = set.reps[0] as DashRepChoice;
                    const name = t("dash-copy-set", { period: first.key.period, aset: first.key.aset, kind: first.kind });
                    return (
                      <li key={set.key} data-testid="dash-copy-set">
                        <span className="dash-copy-set-name">{name}</span>
                        <ul aria-label={name}>
                          {set.reps.map((r) => (
                            <li key={keyOf(r.key)}>
                              <label className="open-url-check dash-copy-rep" data-testid="dash-copy-rep">
                                <input
                                  type="checkbox"
                                  checked={checked.has(keyOf(r.key))}
                                  onChange={(e) => toggle(keyOf(r.key), e.currentTarget.checked)}
                                />
                                <span className="mono dash-copy-rep-id" translate="no" title={r.id}>
                                  {r.id === "" ? `Representation[${r.key.rep}]` : r.id}
                                </span>
                                <span className="mono" translate="no">
                                  {r.resolution === null ? "" : `${r.resolution[0]}×${r.resolution[1]}`}
                                </span>
                                <span className="mono dash-copy-rep-rate">
                                  {r.bandwidth === null ? t("hls-copy-variant-rate-unknown") : formatRate(r.bandwidth, l)}
                                </span>
                              </label>
                            </li>
                          ))}
                        </ul>
                      </li>
                    );
                  })}
                </ul>
              </fieldset>
            )}
            <div className="hls-copy-options">
              {OPTIONS.map((o) => {
                const n = reps.filter((r) => r.kind === o.kind).length;
                return (
                  <Tooltip key={o.field} content={t(o.tip)}>
                    <label className={n === 0 ? "open-url-check is-disabled" : "open-url-check"}>
                      <input
                        type="checkbox"
                        data-testid={`dash-copy-${o.field}`}
                        checked={options[o.field]}
                        disabled={n === 0}
                        onChange={(e) => {
                          const on = e.currentTarget.checked;
                          setOptions((c) => ({ ...c, [o.field]: on }));
                        }}
                      />
                      {t(o.label, { count: formatInt(n, l) })}
                    </label>
                  </Tooltip>
                );
              })}
            </div>
            <div className="open-url-msg" role="status" data-testid="dash-copy-estimate">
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
            {folder !== null && (
              <CopyFolderNote
                folder={folder}
                over={over && resumed ? { estimate: bytes(plan.estimate_bytes), free: bytes(plan.free_bytes) } : null}
              />
            )}
            {live && note("dash-copy-live", "warn", t("dash-copy-live"))}
            {plan !== null && !none && plan.online > 0 && note("dash-copy-online", "warn", t("dash-copy-online", { n: plan.online, count: formatInt(plan.online, l) }))}
            {!none && added > 0 && note("dash-copy-added", "info", t("dash-copy-added", { n: added, count: formatInt(added, l) }))}
            {!none && left > 0 && note("dash-copy-partial", "info", t("dash-copy-partial", { n: left, count: formatInt(left, l) }))}
            {xlinks > 0 && note("dash-copy-xlinks", "info", t("dash-copy-xlinks", { n: xlinks, count: formatInt(xlinks, l) }))}
            {reason !== null && (
              <div className="open-url-msg is-error" role="alert" data-testid="dash-copy-reason">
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
          <Tooltip content={t("dash-copy-start-tip")}>
            <button
              type="button"
              className="button button-primary"
              data-testid="dash-copy-start"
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
