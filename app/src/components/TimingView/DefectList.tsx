// Liste des défauts : un par ligne, avec début, durée et pire valeur, et de quoi aller au graphe, à l'image et au
// message. La piste de solution n'est ouverte que sous le défaut choisi.
import type { EpisodeGroup, EpisodeView } from "@contract";
import { useEffect, useRef, useState, type JSX, type ReactNode } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { episodeMeta, episodeTitle, timeText } from "./format";
import { SEVERITY_LEDS } from "./verdict";

/** Lignes d'une page : un flux très abîmé en a des milliers. */
const PAGE = 200;

const ICONS = {
  graph: "M3 17l5-6 4 4 6-8 3 3",
  picture: "M4 5h16v14H4zM9 9l6 3-6 3z",
  message: "M4 5h16v11H9l-5 4z",
} as const;

function Action({ id, label, tip, compact, disabled = false, onClick }: { id: keyof typeof ICONS; label: string; tip: string; compact: boolean; disabled?: boolean; onClick: () => void }): JSX.Element {
  return (
    <Tooltip content={tip}>
      <button
        type="button"
        className="tm-action"
        data-testid={`timing-${id}`}
        aria-label={label}
        aria-disabled={disabled || undefined}
        onClick={() => {
          if (!disabled) onClick();
        }}
      >
        <svg width="11" height="11" viewBox="0 0 24 24" aria-hidden="true" className="tm-stroke">
          <path d={ICONS[id]} />
        </svg>
        {!compact && label}
      </button>
    </Tooltip>
  );
}

export function DefectList({
  owner,
  episodes,
  total,
  groups,
  chosen,
  threshold,
  compact,
  empty,
  notes,
  notice,
  onChoose,
  onGraph,
  onPicture,
  onMessage,
}: {
  /** Vidéo de la liste : une autre repart de la première page. */
  owner: string;
  episodes: readonly EpisodeView[];
  total: number;
  /** Tous les défauts, par règle ; montrés si la liste ne tient pas sur une page. */
  groups: readonly EpisodeGroup[];
  /** Rang du défaut choisi ; −1 : aucun. */
  chosen: number;
  threshold: number;
  compact: boolean;
  /** Ce que dit la liste sans défaut. */
  empty: ReactNode;
  /** Ce qui n'est pas jugé sans rien changer au verdict. */
  notes: readonly string[];
  notice: string | null;
  onChoose: (at: number) => void;
  onGraph: (at: number) => void;
  onPicture: (e: EpisodeView) => void;
  onMessage: (seq: number) => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const pages = Math.max(1, Math.ceil(episodes.length / PAGE));
  // Page du défaut choisi, jusqu'à ce que l'utilisateur en ouvre une autre.
  const key = `${owner} ${chosen}`;
  const [turned, setTurned] = useState({ key: "", page: 0 });
  const page = Math.min(turned.key === key ? turned.page : Math.floor(Math.max(0, chosen) / PAGE), pages - 1);
  const turn = (to: number): void => setTurned({ key, page: Math.min(Math.max(0, to), pages - 1) });
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    list.current?.querySelector<HTMLElement>('[data-chosen="true"]')?.scrollIntoView?.({ block: "nearest" });
  }, [chosen, owner]);
  const first = page * PAGE;
  return (
    <div className="tm-defects" ref={list}>
      {notice !== null && (
        <div className="tm-note tm-error" role="alert">
          {notice}
        </div>
      )}
      {episodes.length === 0 && empty}
      {groups.length > 1 && total > PAGE && (
        <div className="tm-notes" data-testid="timing-groups">
          {groups.map((g) => t("timing-group", { title: episodeTitle(g, threshold, t), count: formatInt(g.episodes, l) })).join(" · ")}
        </div>
      )}
      {episodes.length > 0 && (
        <div role="list" aria-label={t("timing-nav")}>
          {episodes.slice(first, first + PAGE).map((e, i) => {
            const at = first + i;
            const selected = at === chosen;
            const start = timeText(e.start);
            const meta = episodeMeta(e, l, t);
            return (
              <div role="listitem" key={at} className="tm-defect" data-testid="timing-defect" data-chosen={selected} data-severity={e.severity}>
                <div className="tm-defect-row">
                  <Led state={SEVERITY_LEDS[e.severity]} size={12} label={t(LED_LABEL_IDS[SEVERITY_LEDS[e.severity]])} />
                  <Tooltip content={t("timing-defect-tip", { start, meta })}>
                    <button type="button" className="tm-defect-title" data-testid="timing-defect-title" aria-current={selected || undefined} onClick={() => onChoose(at)}>
                      <span className="mono tm-dim">{start}</span>
                      <span className="tm-defect-name">{episodeTitle(e, threshold, t)}</span>
                      {!compact && <span className="mono tm-dim tm-defect-meta">{meta}</span>}
                    </button>
                  </Tooltip>
                  <Action id="graph" label={t("timing-graph")} tip={t("timing-graph-tip")} compact={compact} onClick={() => onGraph(at)} />
                  <Action id="picture" label={t("timing-picture")} tip={t("timing-picture-tip", { n: formatInt(e.worst_idx, l) })} compact={compact} onClick={() => onPicture(e)} />
                  <Action
                    id="message"
                    label={t("timing-message")}
                    tip={t(e.message === null ? "timing-message-muted-tip" : "timing-message-tip")}
                    compact={compact}
                    disabled={e.message === null}
                    onClick={() => {
                      if (e.message !== null) onMessage(e.message);
                    }}
                  />
                </div>
                {selected && (
                  <div className="tm-hint" data-testid="timing-hint">
                    {compact && <div className="mono">{meta}</div>}
                    <span className="tm-dim">{t("timing-hint")}</span>{" "}
                    <span>{t(e.hint)}</span>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
      {notes.length > 0 && (
        <div className="tm-notes" role="note" data-testid="timing-notes">
          {notes.join(" ")}
        </div>
      )}
      {(pages > 1 || total > episodes.length) && (
        <div className="tm-pages" data-testid="timing-pages">
          <span>
            {t(total > episodes.length ? "timing-pages-cut" : "timing-pages", {
              from: formatInt(first + 1, l),
              to: formatInt(Math.min(first + PAGE, episodes.length), l),
              listed: formatInt(episodes.length, l),
              total: formatInt(total, l),
            })}
          </span>
          {pages > 1 && (
            <>
              <button type="button" className="tm-button" aria-disabled={page === 0 || undefined} onClick={() => turn(page - 1)}>
                {t("timing-page-prev")}
              </button>
              <button type="button" className="tm-button" aria-disabled={page === pages - 1 || undefined} onClick={() => turn(page + 1)}>
                {t("timing-page-next")}
              </button>
            </>
          )}
        </div>
      )}
    </div>
  );
}
