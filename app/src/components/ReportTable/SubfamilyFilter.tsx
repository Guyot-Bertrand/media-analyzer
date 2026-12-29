// Sous-famille du rapport quand la famille Vidéo est choisie (Report.dc.html, UI.CONF.REPORT.01) : bouton et
// liste à cases, Timing et Buffer, les sept sous-familles de conformité et « Autres », chacune avec ses messages sous les autres
// filtres de l'écran. Tout coché : pas de filtre. La liste s'ouvre au-dessus du rapport, en bas de la fenêtre,
// là où il y a la place. Flèches entre les cases, Échap ferme et rend le focus au bouton.
import type { ReportFilter, SessionId } from "@contract";
import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type JSX, type KeyboardEvent } from "react";
import { replacedByEngine } from "../../api/client";
import { isAbort } from "../../api/errors";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useClient } from "../../store/context";
import { Tooltip, closeTooltips, focusQuietly } from "../Tooltip/Tooltip";
import { RULES } from "../VideoSheet/check";
import type { RuleFamily } from "../VideoSheet/why";

export type VideoSub = "timing" | "buffer" | RuleFamily | "other";

const TEXTS = {
  timing: { label: "report-sub-video-timing", tip: "report-sub-video-timing-tip" },
  buffer: { label: "report-sub-video-buffer", tip: "report-sub-video-buffer-tip" },
  order: { label: "report-sub-video-order", tip: "report-sub-video-order-tip" },
  profile: { label: "report-sub-video-profile", tip: "report-sub-video-profile-tip" },
  level: { label: "report-sub-video-level", tip: "report-sub-video-level-tip" },
  output: { label: "report-sub-video-output", tip: "report-sub-video-output-tip" },
  systems: { label: "report-sub-video-systems-full", tip: "report-sub-video-systems-tip" },
  dvb: { label: "report-sub-video-dvb", tip: "report-sub-video-dvb-tip" },
  hdr: { label: "report-sub-video-hdr", tip: "report-sub-video-hdr-tip" },
  other: { label: "report-sub-video-other", tip: "report-sub-video-other-tip" },
} as const satisfies Record<VideoSub, { label: string; tip: string }>;

const SUBS: readonly VideoSub[] = ["timing", "buffer", ...RULES, "other"];

/** Noms du moteur ; « Autres » : indexation, lecture d'un MP4, déroulement du contrôle. */
const namesOf = (sub: VideoSub): string[] => (sub === "other" ? ["index", "mp4", "pass"] : [sub]);

/**
 * Sous-familles demandées au moteur ; `null` : toutes. Aucune cochée : un nom vide, que ne porte aucun message
 * (une liste vide ne filtrerait pas).
 */
export function videoSubFamilies(off: ReadonlySet<VideoSub>): string[] | null {
  if (off.size === 0) return null;
  const on = SUBS.filter((s) => !off.has(s));
  return on.length === 0 ? [""] : on.flatMap(namesOf);
}

/** Repos entre deux lectures des nombres pendant une analyse, et avant de relire une case annulée (ms). */
const COUNT_PAUSE_MS = 1000;

type Counts = Partial<Record<VideoSub, number>>;

/**
 * Messages de chaque sous-famille sous `filter`, relus quand le rapport change. Le moteur annule une lecture
 * lente quand une autre de la même méthode arrive : les cases sont lues l'une après l'autre, jamais pendant
 * que le rapport lit ses propres comptes (`reading`), et une case annulée est relue.
 */
function useCounts(session: SessionId | null, filter: ReportFilter, version: string, reading: boolean): Counts {
  const client = useClient();
  const base: ReportFilter = { ...filter };
  delete base.sub_families;
  const key = JSON.stringify([session, base, version]);
  const [read, setRead] = useState<{ key: string; counts: Counts }>({ key: "", counts: {} });
  /** Le rapport lit ses comptes ; lecture en vol à lui céder, et suite à donner quand il a fini. */
  const gate = useRef<{ closed: boolean; inFlight: AbortController | null; resume: (() => void) | null }>({ closed: false, inFlight: null, resume: null });
  // Avant l'effet du rapport qui lance sa lecture (effets de mise en page d'abord).
  useLayoutEffect(() => {
    const g = gate.current;
    g.closed = reading;
    if (reading) g.inFlight?.abort();
    else g.resume?.();
  }, [reading]);
  useEffect(() => {
    if (session === null) return undefined;
    const g = gate.current;
    const under = (JSON.parse(key) as [SessionId, ReportFilter])[1];
    const severities = under.severities ?? ["error", "warning", "info"];
    let ended = false;
    let changed = true;
    let busy = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const opened = (): Promise<void> =>
      new Promise((resolve) => {
        if (g.closed) g.resume = resolve;
        else resolve();
      });
    const pause = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, COUNT_PAUSE_MS));
    /** Nombre d'une case ; `undefined` : illisible (la liste, elle, dit ses échecs) ou abandonné. */
    const count = async (sub: VideoSub): Promise<number | undefined> => {
      for (;;) {
        await opened();
        if (ended) return undefined;
        const ctrl = new AbortController();
        g.inFlight = ctrl;
        try {
          const c = await client.query("report_counts", { session, filter: { ...under, sub_families: namesOf(sub) } }, { signal: ctrl.signal });
          return (severities.includes("error") ? c.errors : 0) + (severities.includes("warning") ? c.warnings : 0) + (severities.includes("info") ? c.infos : 0);
        } catch (e) {
          if (ended) return undefined;
          // Cédée au rapport : reprise dès qu'il a fini. Annulée par une autre vue : après un repos.
          if (isAbort(e)) continue;
          if (!replacedByEngine(e)) return undefined;
          await pause();
        } finally {
          if (g.inFlight === ctrl) g.inFlight = null;
        }
      }
    };
    const sweep = async (): Promise<void> => {
      timer = null;
      busy = true;
      changed = false;
      const counts: Counts = {};
      for (const sub of SUBS) {
        const n = await count(sub);
        if (ended) return;
        if (n !== undefined) counts[sub] = n;
      }
      setRead({ key, counts });
      busy = false;
      if (changed) timer = setTimeout(() => void sweep(), COUNT_PAUSE_MS);
    };
    void sweep();
    const stop = client.onEvent((e) => {
      if (e.type !== "resync" && !(e.type === "report_counts" && e.session === session)) return;
      changed = true;
      if (!busy && timer === null) timer = setTimeout(() => void sweep(), COUNT_PAUSE_MS);
    });
    return () => {
      ended = true;
      g.inFlight?.abort();
      if (timer !== null) clearTimeout(timer);
      stop();
    };
  }, [client, session, key]);
  return read.key === key ? read.counts : {};
}

export function SubfamilyFilter({
  session,
  filter,
  version,
  reading,
  off,
  onChange,
}: {
  session: SessionId | null;
  /** Filtre de l'écran ; ses sous-familles sont ignorées dans les nombres. */
  filter: ReportFilter;
  /** Change avec les analyses courantes. */
  version: string;
  /** Le rapport lit ses propres comptes : la liste attend. */
  reading: boolean;
  off: ReadonlySet<VideoSub>;
  onChange: (off: ReadonlySet<VideoSub>) => void;
}): JSX.Element {
  const t = useT();
  const id = useId();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const on = SUBS.length - off.size;

  useEffect(() => {
    if (!open) return undefined;
    const close = (): void => setOpen(false);
    const onDown = (e: MouseEvent): void => {
      if (!(e.target instanceof Node) || !root.current?.contains(e.target)) close();
    };
    document.addEventListener("mousedown", onDown);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("mousedown", onDown);
      window.removeEventListener("resize", close);
    };
  }, [open]);

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (!open) {
      if (e.key !== "ArrowDown") return;
      e.preventDefault();
      setOpen(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      setOpen(false);
      button.current?.focus();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const boxes = [...(root.current?.querySelectorAll<HTMLElement>('input[type="checkbox"]') ?? [])];
      const at = boxes.indexOf(document.activeElement as HTMLElement);
      const to = e.key === "ArrowDown" ? at + 1 : at < 0 ? boxes.length - 1 : at - 1;
      boxes[(to + boxes.length) % boxes.length]?.focus();
    }
  };

  return (
    <div
      ref={root}
      className="rp-field"
      onKeyDown={onKeyDown}
      onBlur={(e) => {
        // Focus passé ailleurs (Tab) ; sans destination (clic, sous WebKit), l'appui au-dehors ferme.
        if (e.relatedTarget instanceof Node && !root.current?.contains(e.relatedTarget)) setOpen(false);
      }}
    >
      <span id={`${id}-label`}>{t("report-subfamily")}</span>
      <Tooltip content={t("report-subfamily-video-tip")}>
        <button
          ref={button}
          type="button"
          className="rp-sub-button"
          data-testid="report-subfamily-menu"
          aria-labelledby={`${id}-label ${id}-value`}
          aria-expanded={open}
          aria-controls={open ? `${id}-list` : undefined}
          onClick={() => setOpen((o) => !o)}
        >
          <span id={`${id}-value`}>{on === SUBS.length ? t("report-all") : on === 0 ? t("report-subfamily-none") : `${on} / ${SUBS.length}`}</span>
          <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
            <path d="M6 9l6 6 6-6" />
          </svg>
        </button>
      </Tooltip>
      {open && <SubfamilyList id={`${id}-list`} anchor={button} session={session} filter={filter} version={version} reading={reading} off={off} onChange={onChange} />}
    </div>
  );
}

/** Marge de la liste au bouton et au bord de la fenêtre (px). */
const GAP = 4;

function SubfamilyList({
  id,
  anchor,
  session,
  filter,
  version,
  reading,
  off,
  onChange,
}: {
  id: string;
  anchor: { current: HTMLElement | null };
  session: SessionId | null;
  filter: ReportFilter;
  version: string;
  reading: boolean;
  off: ReadonlySet<VideoSub>;
  onChange: (off: ReadonlySet<VideoSub>) => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const counts = useCounts(session, filter, version, reading);
  const list = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<CSSProperties>({ left: 0, top: 0 });
  // Mesurée puis placée avant l'affichage : sous le bouton, sinon au-dessus.
  useLayoutEffect(() => {
    const at = anchor.current?.getBoundingClientRect();
    const box = list.current;
    if (at === undefined || box === null) return;
    const below = at.bottom + GAP;
    const top = below + box.offsetHeight + GAP <= window.innerHeight ? below : at.top - GAP - box.offsetHeight;
    setPlace({ left: Math.max(GAP, Math.min(at.left, window.innerWidth - box.offsetWidth - GAP)), top: Math.max(GAP, top) });
    // Les infobulles ne couvrent pas les cases : aucune à l'ouverture, puis à côté de la liste.
    closeTooltips();
    const first = box.querySelector("input");
    if (first !== null) focusQuietly(first);
  }, [anchor]);

  const every = SUBS.map((s) => counts[s]);
  const total = every.every((n) => n !== undefined) ? every.reduce((sum, n) => sum + n, 0) : undefined;
  const number = (n: number | undefined): JSX.Element => <span className="rp-sub-n mono">{n === undefined ? "" : formatInt(n, l)}</span>;
  return (
    <div ref={list} id={id} role="group" aria-label={t("report-subfamily")} className="rp-sub-list" style={place} data-testid="report-subfamily-list">
      <label className="rp-sub-item rp-sub-all">
        <Tooltip content={t("report-subfamily-all-tip")} side="end" beside=".rp-sub-item">
          <input
            type="checkbox"
            checked={off.size === 0}
            ref={(el) => {
              if (el !== null) el.indeterminate = off.size > 0 && off.size < SUBS.length;
            }}
            onChange={() => onChange(new Set(off.size === 0 ? SUBS : []))}
          />
        </Tooltip>
        <span className="rp-sub-name">{t("report-all")}</span>
        {number(total)}
      </label>
      {SUBS.map((s) => (
        <label key={s} className="rp-sub-item">
          <Tooltip content={t(TEXTS[s].tip)} side="end" beside=".rp-sub-item">
            <input
              type="checkbox"
              checked={!off.has(s)}
              data-testid={`report-sub-${s}`}
              onChange={() => {
                const next = new Set(off);
                if (!next.delete(s)) next.add(s);
                onChange(next);
              }}
            />
          </Tooltip>
          <span className="rp-sub-name">{t(TEXTS[s].label)}</span>
          {number(counts[s])}
        </label>
      ))}
    </div>
  );
}
