// Onglet Segments (SegmentsView.dc.html, UI.SEG.TAB.01) : sous-onglets Segments (table et détail
// du segment dessous), Événements (liste complète) et Alignement (« Alignement des segments »
// entre variantes). Sous-onglets à tabulation itinérante (←, →, Début, Fin), nombre de lignes de
// chacun une fois lu. N'existe que pour une variante ou un rendu analysé (session prête). Variante
// fMP4 ou fMP4 local (M8b) : frise des fragments (G3) en bandeau repliable au-dessus de la table ;
// un clic sur un fragment choisit la ligne de son segment (ou de son fragment). fMP4 local : un
// fichier seul, sans variante ni manifeste ; ni sous-onglet Alignement (entre variantes), ni légende
// d'origine (listé, reconstitué), et un détail vide qui parle de ses boîtes.
import type { StructureNode } from "@contract";
import { useCallback, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { FragmentTimeline } from "../FragmentTimeline/FragmentTimeline";
import { isDash } from "../StructureTree/dash";
import { analyzedOf, bmffSource } from "../StructureTree/tree";
import { Tooltip } from "../Tooltip/Tooltip";
import { AlignmentView } from "./AlignmentView";
import { DashAlignmentView } from "./DashAlignmentView";
import { EventsList } from "./EventsList";
import { SegmentTable } from "./SegmentTable";
import "./SegmentsView.css";

export type SegmentsSubtab = "segments" | "events" | "alignment";

const SUBTABS: readonly { id: SegmentsSubtab; label: string; tip: string; dashTip: string }[] = [
  { id: "segments", label: "seg-sub-segments", tip: "seg-sub-segments-tip", dashTip: "seg-dash-sub-segments-tip" },
  { id: "events", label: "seg-sub-events", tip: "seg-sub-events-tip", dashTip: "seg-dash-sub-events-tip" },
  { id: "alignment", label: "seg-sub-alignment", tip: "seg-sub-alignment-tip", dashTip: "seg-dash-sub-alignment-tip" },
];

export function SegmentsView({ compact = false, root = null }: { compact?: boolean; root?: StructureNode | null }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const session = useApp((s) => (s.session?.state === "ready" ? s.sessionId : null));
  const [chosen, setChosen] = useState<{ session: number | null; tab: SegmentsSubtab }>({ session, tab: "segments" });
  const chosenTab = chosen.session === session ? chosen.tab : "segments";
  const [totals, setTotals] = useState<{ session: number | null; n: Partial<Record<SegmentsSubtab, number>> }>({ session, n: {} });
  const counts = totals.session === session ? totals.n : {};
  const refs = useRef(new Map<SegmentsSubtab, HTMLButtonElement>());
  // Ligne demandée par une autre vue (losange de la barre, panneau Données) : son sous-onglet,
  // puis la ligne rendue active par la liste, qui la dit servie.
  const store = useAppStore();
  const target = useApp((s) => s.segmentsTarget);
  const [seenTarget, setSeenTarget] = useState<number | null>(null);
  if (session !== null && target !== null && target.nonce !== seenTarget) {
    setSeenTarget(target.nonce);
    setChosen({ session, tab: target.sub });
  }
  const served = useCallback(() => {
    if (store.getState().segmentsTarget === target) store.setState({ segmentsTarget: null });
  }, [store, target]);
  const report = useCallback(
    (tab: SegmentsSubtab) => (n: number) =>
      setTotals((cur) => {
        const base = cur.session === session ? cur.n : {};
        return base[tab] === n ? cur : { session, n: { ...base, [tab]: n } };
      }),
    [session],
  );
  const onSegments = useCallback((n: number) => report("segments")(n), [report]);
  const onEvents = useCallback((n: number) => report("events")(n), [report]);
  const onAlignment = useCallback((n: number) => report("alignment")(n), [report]);
  // Frise des fragments (G3) : variante fMP4 ou fMP4 local.
  const source = bmffSource(root);
  const timeline = source === "cmaf" || source === "fmp4";
  const local = source === "fmp4";
  const subtabs = local ? SUBTABS.filter((s) => s.id !== "alignment") : SUBTABS;
  const timelineFolded = useApp((s) => s.prefs.timelineFolded);
  const foldTimeline = useCallback(() => store.getState().updatePrefs({ timelineFolded: !store.getState().prefs.timelineFolded }), [store]);
  // Ligne mise en évidence sur la frise : la ligne active de la table (choisie dans la table, ou par
  // un clic sur la frise, qui la rend active).
  const [picked, setPicked] = useState<{ session: number | null; row: number } | null>(null);
  const pickRow = useCallback((row: number) => store.getState().showSegments("segments", row), [store]);
  const onActiveRow = useCallback((row: number) => setPicked({ session, row }), [session]);
  // MPD : index (`sidx`) de la Representation pas encore lu ou illisible, jamais « 0 segment ».
  const kind = root === null ? undefined : analyzedOf(root)?.kind;
  const rep = kind?.type === "variant" || kind?.type === "rendition" ? (kind.dash ?? null) : null;
  const dash = isDash(root) ? { pending: rep?.index_pending === true, failed: rep?.index_failed === true } : null;
  if (session === null) return null;
  // Alignement demandé (lien d'une autre vue) pour un fMP4 local : la table.
  const sub: SegmentsSubtab = local && chosenTab === "alignment" ? "segments" : chosenTab;

  const select = (tab: SegmentsSubtab): void => setChosen({ session, tab });
  const onKeyDown = (e: KeyboardEvent<HTMLButtonElement>, i: number): void => {
    const k = subtabs.length;
    const next =
      e.key === "ArrowRight" ? (i + 1) % k : e.key === "ArrowLeft" ? (i - 1 + k) % k : e.key === "Home" ? 0 : e.key === "End" ? k - 1 : null;
    if (next === null) return;
    e.preventDefault();
    const target = subtabs[next];
    if (target === undefined) return;
    select(target.id);
    refs.current.get(target.id)?.focus();
  };

  return (
    <div className={compact ? "sg compact" : "sg"} data-testid="segments-view" data-subtab={sub}>
      <div role="tablist" aria-label={t("seg-sub-label")} className="sg-subtabs">
        {subtabs.map((s, i) => {
          const selected = s.id === sub;
          const count = (dash?.pending === true || dash?.failed === true) && counts[s.id] === 0 ? undefined : counts[s.id];
          return (
            <Tooltip key={s.id} content={t(local && s.id === "segments" ? "seg-sub-segments-fmp4-tip" : dash !== null ? s.dashTip : s.tip)}>
              <button
                ref={(el) => {
                  if (el === null) refs.current.delete(s.id);
                  else refs.current.set(s.id, el);
                }}
                type="button"
                role="tab"
                id={`seg-sub-${s.id}`}
                aria-selected={selected}
                aria-controls={selected ? `seg-sub-${s.id}-panel` : undefined}
                tabIndex={selected ? 0 : -1}
                className="sg-subtab"
                data-testid={`seg-sub-${s.id}`}
                onClick={() => select(s.id)}
                onKeyDown={(e) => onKeyDown(e, i)}
              >
                {t(s.label)}
                {count !== undefined && <span className="sg-subtab-n mono">{formatInt(count, l)}</span>}
              </button>
            </Tooltip>
          );
        })}
      </div>
      <div role="tabpanel" id={`seg-sub-${sub}-panel`} aria-labelledby={`seg-sub-${sub}`} className="sg-panel">
        {sub === "segments" && timeline && (
          <FragmentTimeline
            session={session}
            compact={compact}
            folded={timelineFolded}
            onFold={foldTimeline}
            selected={picked !== null && picked.session === session ? picked.row : null}
            onPick={pickRow}
          />
        )}
        {sub === "segments" && (
          <SegmentTable
            session={session}
            compact={compact}
            onTotal={onSegments}
            reveal={target?.sub === "segments" ? target : null}
            onRevealed={served}
            onActiveRow={onActiveRow}
            local={local}
            dash={dash}
          />
        )}
        {sub === "events" && (
          <EventsList session={session} compact={compact} onTotal={onEvents} dash={dash !== null} reveal={target?.sub === "events" ? target : null} onRevealed={served} />
        )}
        {sub === "alignment" &&
          (dash !== null ? <DashAlignmentView session={session} onTotal={onAlignment} /> : <AlignmentView session={session} onTotal={onAlignment} />)}
      </div>
    </div>
  );
}
