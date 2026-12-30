// Panneau Données (DataPanel.dc.html) : données de l'image courante en clé / valeur copiables
// (DATA.UI.01), en deux rubriques. « Séquence / Image » : séquence active et statistiques de la
// piste (DATA.SEQ.01, `frame_data` et `seq_stats`), image courante (DATA.PIC.01, `frame_data`),
// statistiques de prédiction annoncées pour plus tard (DATA.UI.02). « Transport » : PID, PTS et DTS
// du flux, position du paquet de début du PES (DATA.TS.01, `frames_window`), et unités des autres
// pistes du programme rattachées à l'image (DATA.ALIGN.01, `alignment`). L'image courante est celle
// du store (UI.SYNC.01) : son rang de décodage vient de `frames_window`. Jamais l'instant de
// l'index (`entry.time`) : seul le PTS du flux est affiché. MP4 (M8b, F31) : l'onglet Transport
// montre le groupe MP4 de l'échantillon de l'image (`FrameData.mp4` : track_ID, numéro, temps,
// décalage CTS, position, morceau ou fragment) à la place du PID, du PTS et de la position du TS.
import { useFrameItem } from "../../hooks/useFrameItem";
import { NotIndexedState } from "../EmptyState/NotIndexedState";
import type { AlignRuleName, Alignment, FactName, FrameData, FrameItem, InterpView, Mp4SampleView, PictureKind, SeqStats, StructureNode, TrackUnitsView, UnitView } from "@contract";
import { useLayoutEffect, useMemo, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { useEngineQuery, valueOf, errorOf } from "../../hooks/useEngineQuery";
import { formatDecimal, formatInt, formatRate } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore } from "../../store/context";
import { EngineFailure } from "../../api/errors";
import { EmptyState, LoadingState, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { isDash } from "../StructureTree/dash";
import { PANEL_SHORTCUTS } from "../TitleBar/TitleBar";
import { isLost, lostDetail, lostLabel, typeLetter } from "../ThumbnailBar/lost";
import { Tooltip } from "../Tooltip/Tooltip";
import { useSheetState } from "../VideoSheet/SheetProvider";
import { CopyContext, KeyValue, useCopyState } from "./KeyValue";
import { Group, Pending } from "./Group";
import { TimingGroup } from "./TimingGroup";
import { EventsGroup, ManifestGroups, SegmentGroup, playlistOf } from "./OttGroups";
import {
  AUDIO_CODEC_NAMES,
  CODEC_NAMES,
  alignLabel,
  aspectLabel,
  durationLabel,
  paramsLabel,
  pidHex,
  pidLabel,
  ptsDelta,
} from "./labels";
import "./DataPanel.css";

type TabId = "seq" | "ts" | "manifest";
const TABS: readonly TabId[] = ["seq", "ts"];
/** Manifeste sans variante analysée (DataPanel.dc.html) : un seul onglet, « Manifeste ». */
const MANIFEST_TABS: readonly TabId[] = ["manifest"];
/** Images lues pour trouver le premier PTS connu, quand celui de la première image ne l'est pas. */
const FIRST_PTS_WINDOW = 32;


const CHROMA: Record<string, string> = { monochrome: "4:0:0", c420: "4:2:0", c422: "4:2:2", c444: "4:4:4" };

/** Valeurs propres à une image, montrées ensemble : celles de l'onglet `tab`, `null` si pas encore lues. */
interface Picture {
  session: number;
  video: number;
  tab: TabId;
  item: FrameItem;
  /** Onglet « Séquence / Image ». */
  frame: FrameData | null;
  /** Image perdue sans aucun octet : le moteur n'a pas de données (`frame` reste `null`). */
  noData: boolean;
  /**
   * Onglet « Transport » : alignement, ou refus du moteur (`unsupported`, quelle qu'en soit la
   * raison : vidéo déclarée par aucun programme, `not_reference_video` ; depuis M8-0, une vidéo
   * secondaire d'un programme est alignée dans son propre repère et n'est plus refusée, mais
   * `no_reference_frame` reste dans le contrat), réponse aussi complète.
   */
  alignment: Alignment | AlignRefusal | null;
}

/** Refus de l'alignement de l'image (réponse du moteur, pas un échec). */
interface AlignRefusal {
  refused: Failure;
}

/** Vrai pour un refus du moteur (`unsupported`, toute raison) : l'alignement ne s'applique pas à cette image. */
function isTrackRefusal(e: Failure | null): e is EngineFailure {
  return e instanceof EngineFailure && e.error.type === "unsupported";
}

/** Refus des données d'une image dont il ne reste rien à lire. */
function isStartLostRefusal(e: Failure | null): boolean {
  return e instanceof EngineFailure && e.error.type === "not_decodable" && e.error.reason === "start_lost";
}

function samePicture(a: Picture, b: Picture): boolean {
  return (
    a.session === b.session && a.video === b.video && a.tab === b.tab && a.item === b.item && a.frame === b.frame && a.noData === b.noData && a.alignment === b.alignment
  );
}

export function DataPanel({
  onHide,
  manifest = null,
  analyzed = null,
}: {
  onHide?: () => void;
  /** Racine d'un manifeste ouvert (OTT), sinon `null`. */
  manifest?: StructureNode | null;
  /** Variante ou rendu analysé du manifeste, sinon `null`. */
  analyzed?: StructureNode | null;
}): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const seconds = (ticks: number): string => `${formatDecimal(ticks / 90_000, 3, l)}\u00a0s`;
  const interp = (v: InterpView | null): string => (v === null ? "—" : v.type === "name" ? v.name : msg(v.message));

  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const isTs = useApp((s) => s.session?.file?.root.type === "transport_stream");
  // MP4 local, ou variante analysée en fMP4 (un segment d'initialisation sous elle).
  const isBmff = useApp((s) => s.session?.file?.root.type === "bmff");
  const mp4 = isBmff || (analyzed?.children.some((c) => c.kind.type === "init_segment") ?? false);
  const current = useApp((s) => s.current);
  const session = ready ? sessionId : null;
  const video = current?.video ?? null;
  const presIdx = current?.presIdx ?? null;
  const [chosenTab, setTab] = useState<TabId>("seq");
  // Manifeste sans variante analysée : l'onglet Manifeste seul.
  const manifestOnly = manifest !== null && analyzed === null;
  const tabs = manifestOnly ? MANIFEST_TABS : TABS;
  const tab: TabId = manifestOnly ? "manifest" : chosenTab === "manifest" ? "seq" : chosenTab;
  const tabRefs = useRef(new Map<TabId, HTMLButtonElement>());
  const copyState = useCopyState();
  const copyStatus = copyState.outcome;

  // Image courante : rang de décodage, PTS, DTS et position (`frames_window`, une image).
  const base = session !== null && video !== null ? { session, video } : null;
  // Règle commune `useFrameItem` : l'image cherchée par son rang (jamais `items[0]`), absente
  // dite pas encore indexée (relue quand l'index avance) ou jamais (indexation arrêtée).
  const { item: read, query: itemQ, missing } = useFrameItem(base, presIdx);

  // Rubrique « Séquence / Image ».
  const seqTab = tab === "seq";
  // Lu aussi dans l'onglet Transport d'un MP4 (groupe MP4).
  const wantFrame = seqTab || mp4;
  const frameQ = useEngineQuery(
    "frame_data",
    wantFrame && base !== null && read !== null ? { ...base, decode_idx: read.decode_idx } : null,
    // Même lecture que la vue Vidéo.
    { shared: true },
  );
  // Nombre d'images, durée et débit grandissent pendant l'indexation : relus à la fin, et entre-temps
  // chaque fois que les images publiées de la piste ont doublé depuis la dernière lecture (un nombre
  // de relectures logarithmique, jamais une par événement).
  // Dernière lecture de la piste courante (jamais celle d'une autre piste montrée pendant le
  // chargement : la cadence repart de la nouvelle piste).
  const statsSeen = useRef<{ video: number; published: number } | null>(null);
  const statsQ = useEngineQuery("seq_stats", seqTab ? base : null, {
    refreshOn: (e) => {
      if (e.type !== "index_progress") return false;
      if (e.index.complete) return true;
      const seen = statsSeen.current;
      if (seen === null || seen.video !== video) return false;
      const now = e.frames.find((f) => f.video === video)?.published ?? 0;
      return now >= 2 * Math.max(seen.published, 1);
    },
  });
  const statsRead = statsQ.status === "ready" ? statsQ.value : null;
  // Effet de mise en page (pendant la validation du rendu), jamais un effet différé : un événement
  // reçu entre l'affichage d'une lecture et un effet différé (le planificateur de React rend la main
  // entre les deux quand la machine est chargée) serait jugé d'après la lecture d'avant, et
  // relancerait une lecture de trop (cause de l'instabilité du test de la cadence).
  useLayoutEffect(() => {
    if (statsRead !== null) statsSeen.current = { video: statsRead.video, published: statsRead.published };
  }, [statsRead]);

  // Rubrique « Transport » : PTS de la première image (PTS0) et autres pistes.
  const firstQ = useEngineQuery(
    "frames_window",
    !seqTab && base !== null ? { ...base, mode: "all", pres_idx: 0, count: 1 } : null,
  );
  const lastFirst = valueOf(firstQ);
  const firstRead = lastFirst?.video === video ? (lastFirst.items[0] ?? null) : null;
  // Capture commencée au milieu d'une image : la première n'a pas de PTS connu, PTS0 est celui de la
  // première image qui en a un. Une image de plus n'est lue que dans ce cas.
  const headUnknown = !seqTab && base !== null && firstRead?.pts_unknown === true;
  const pts0Missing = useRef(false);
  const knownQ = useEngineQuery(
    "frames_window",
    headUnknown && base !== null ? { ...base, mode: "all", pres_idx: 0, count: FIRST_PTS_WINDOW } : null,
    { refreshOn: (e) => e.type === "index_progress" && pts0Missing.current },
  );
  const lastKnown = headUnknown ? valueOf(knownQ) : null;
  const firstKnown = lastKnown?.video === video ? (lastKnown.items.find((i) => i.pts !== null) ?? null) : null;
  const first = headUnknown ? firstKnown : firstRead;
  useLayoutEffect(() => {
    pts0Missing.current = headUnknown && firstKnown === null;
  });
  const alignAgain = useRef(false);
  const alignQ = useEngineQuery(
    "alignment",
    !seqTab && base !== null && presIdx !== null ? { ...base, pres_idx: presIdx } : null,
    // Liste peut-être incomplète, ou image pas encore publiée (`not_ready`), pendant l'indexation :
    // relue quand l'index avance (sans attendre le pas suivant).
    { refreshOn: (e) => e.type === "index_progress" && alignAgain.current },
  );
  const lastAlignment = valueOf(alignQ);
  // Refus propre à la piste : réponse de l'image courante (`errorOf` ne rend que l'échec de la
  // requête en cours), jamais un échec qui retire l'image gardée.
  const alignError = errorOf(alignQ);
  // Objet stable d'un rendu à l'autre (`samePicture` compare par identité).
  const refusal = useMemo<AlignRefusal | null>(() => (isTrackRefusal(alignError) ? { refused: alignError } : null), [alignError]);
  const again =
    (alignError instanceof EngineFailure && alignError.error.type === "not_ready") ||
    (lastAlignment?.tracks.some((tr) => tr.status.type === "partial") ?? false);
  // Même règle que `statsSeen` : à jour dès la validation du rendu.
  useLayoutEffect(() => {
    alignAgain.current = again;
  });

  // Une seule image à la fois : les valeurs de l'image d'avant restent toutes en place (`aria-busy`)
  // jusqu'à ce que celles de la nouvelle soient toutes lues, puis changent ensemble. L'appartenance se
  // lit dans les données (session, piste, image), pas dans l'état des requêtes : `valueOf` peut rendre
  // la réponse d'une autre image ou d'une autre piste. Un échec, une image absente de l'index, un autre
  // onglet, une autre piste ou un autre fichier retirent l'image gardée.
  const isCurrent = (v: { video: number; pres_idx: number }): boolean => v.video === video && v.pres_idx === presIdx;
  const lastFrame = valueOf(frameQ);
  // Image perdue sans aucun octet : le moteur refuse ses données. C'est une réponse, pas un échec ;
  // l'image dit ce que l'index en sait.
  const frameFailure = errorOf(frameQ);
  const noData = read !== null && isLost(read) && isStartLostRefusal(frameFailure);
  const frameError = noData ? null : frameFailure;
  const fresh: Picture | null =
    session === null || video === null || read === null
      ? null
      : {
          session,
          video,
          tab,
          item: read,
          frame: wantFrame && lastFrame !== null && isCurrent({ video: lastFrame.video, pres_idx: lastFrame.entry.pres_idx }) ? lastFrame : null,
          noData,
          alignment: seqTab ? null : refusal ?? (lastAlignment !== null && isCurrent(lastAlignment) ? lastAlignment : null),
        };
  const complete = fresh !== null && (seqTab || fresh.alignment !== null) && (!wantFrame || fresh.frame !== null || noData);
  const failed =
    missing !== null ||
    (errorOf(itemQ) ?? (wantFrame ? frameError : null) ?? (seqTab ? null : refusal === null ? alignError : null)) !== null;
  const [kept, setKept] = useState<Picture | null>(null);
  let next: Picture | null = null;
  if (complete) next = kept !== null && samePicture(kept, fresh) ? kept : fresh;
  else if (!failed && kept !== null && kept.session === session && kept.video === video && kept.tab === tab) next = kept;
  if (next !== kept) setKept(next);
  // Rien de gardé (première image, échec…) : ce qui est déjà lu de l'image courante.
  const picture = next ?? fresh;
  const stale = picture !== null && picture.item.pres_idx !== presIdx;
  // Valeurs de la piste : jamais celles d'une autre, rendues par `valueOf` pendant la lecture.
  const lastStats = valueOf(statsQ);
  const stats = lastStats?.video === video ? lastStats : null;

  const onTabKey = (e: KeyboardEvent<HTMLButtonElement>): void => {
    const i = tabs.indexOf(tab);
    const next = e.key === "ArrowRight" || e.key === "ArrowLeft" ? tabs[(i + 1) % tabs.length] : e.key === "Home" ? tabs[0] : e.key === "End" ? tabs[tabs.length - 1] : undefined;
    if (next === undefined) return;
    e.preventDefault();
    setTab(next);
    tabRefs.current.get(next)?.focus();
  };

  let body: ReactNode;
  if (manifestOnly && manifest !== null) {
    body = <ManifestGroups manifest={manifest} />;
  } else if (session === null || current === null) {
    body = <EmptyState led="off" title={t("data-empty")} body={t("data-empty-body")} />;
  } else if (picture === null) {
    const error = errorOf(itemQ);
    body =
      error !== null ? (
        <Group id="frame" titleId="data-group-pic" error={error} />
      ) : missing !== null ? (
        <NotIndexedState presIdx={current.presIdx} missing={missing} bodyId="data-not-indexed-body" />
      ) : (
        <LoadingState />
      );
  } else if (seqTab) {
    body = (
      <>
        <LostGroup item={picture.item} />
        <SequenceGroup frame={picture.frame} noData={picture.noData} stats={stats} error={frameError ?? errorOf(statsQ)} interp={interp} n={n} />
        <PictureGroup frame={picture.frame} noData={picture.noData} item={picture.item} error={frameError} n={n} />
        {picture.frame?.segment !== undefined ? (
          // Image d'une variante (DataPanel.dc.html) : segment et événements actifs à la place des
          // statistiques de prédiction.
          <>
            <SegmentGroup session={picture.session} frame={picture.frame} />
            <EventsGroup frame={picture.frame} playlist={playlistOf(analyzed)} />
          </>
        ) : (
          <Group id="stats" titleId="data-group-stats" soon>
            {(["intra", "inter", "skip"] as const).map((k) => (
              <KeyValue key={k} keyId={`data-stat-${k}`} tipId="data-stat-tip" value="—" copyable={false} dim />
            ))}
          </Group>
        )}
      </>
    );
  } else {
    const { item, alignment } = picture;
    const pts0 = first?.pts ?? null;
    const stamp = (v: number): string => `${n(v)} · ${seconds(v)}`;
    // Horodatage déduit : celui d'une image perdue n'est pas « absent du flux », il n'a pas été lu.
    const estimated = (v: number, deduced: boolean): string => t(deduced ? "data-pts-deduced" : "data-pts-estimated", { value: stamp(v) });
    // `pts_unknown` d'abord : `pts_estimated` est vrai aussi d'un PTS inconnu.
    const pts =
      item.pts_unknown === true ? t("data-pts-unknown") : item.pts === null ? "—" : item.pts_estimated ? estimated(item.pts, isLost(item)) : stamp(item.pts);
    const dts =
      item.dts !== null
        ? stamp(item.dts)
        : item.dts_estimated === undefined ? "—" : estimated(item.dts_estimated, true);
    // Écart estimé si l'un des deux PTS l'est ; « — » à travers une discontinuité.
    const d = item.pts === null || pts0 === null ? null : ptsDelta(item.pts, pts0);
    const delta =
      d === null
        ? "—"
        : item.pts_estimated || first?.pts_estimated === true
          ? estimated(d, isLost(item) || (first !== null && isLost(first)))
          : stamp(d);
    body = mp4 ? (
      <>
        <Mp4Group sample={picture.frame?.mp4 ?? null} error={errorOf(itemQ) ?? frameError} n={n} l={l} />
        <TimingGroup session={picture.session} video={picture.video} decodeIdx={item.decode_idx} />
        <TracksGroup alignment={alignment} error={refusal === null ? alignError : null} n={n} mp4 />
      </>
    ) : (
      <>
        <LostGroup item={item} />
        <Group id="ts" titleId="data-group-ts" error={errorOf(itemQ) ?? errorOf(firstQ) ?? (headUnknown ? errorOf(knownQ) : null)}>
          <KeyValue keyId="data-pid" tipId="data-pid-tip" value={isTs && video !== null ? pidLabel(video) : "—"} />
          <KeyValue keyId="data-pts" tipId="data-pts-tip" value={pts} />
          <KeyValue keyId="data-dts" tipId="data-dts-tip" value={dts} />
          <KeyValue keyId="data-pts-delta" tipId="data-pts-delta-tip" value={delta} />
        </Group>
        <Group id="pos" titleId="data-group-pos">
          <KeyValue keyId="data-packet" tipId="data-packet-tip" value={item.packet === null ? "—" : n(item.packet)} />
          <KeyValue keyId="data-offset" tipId="data-offset-tip" value={n(item.offset)} />
          <KeyValue keyId="data-offset-hex" tipId="data-offset-hex-tip" value={`0x${item.offset.toString(16).toUpperCase()}`} />
        </Group>
        {isTs && <TimingGroup session={picture.session} video={picture.video} decodeIdx={item.decode_idx} />}
        <TracksGroup alignment={alignment} error={refusal === null ? alignError : null} n={n} />
      </>
    );
  }

  return (
    <div className="dp" data-testid="data-panel">
      <div className="dp-head">
        <span className="dp-title">{t("data-title")}</span>
        <div className="dp-spacer" />
        {onHide !== undefined && (
          <Tooltip content={t("data-hide-tip")} shortcut={PANEL_SHORTCUTS.data}>
            <button type="button" className="dp-icon-button" aria-label={t("data-hide")} onClick={onHide}>
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M9 6l6 6-6 6" />
              </svg>
            </button>
          </Tooltip>
        )}
      </div>
      <div role="tablist" aria-label={t("data-tabs")} className="dp-tabs">
        {tabs.map((id) => (
          <Tooltip key={id} content={t(id === "manifest" && isDash(manifest) ? "data-tab-manifest-dash-tip" : `data-tab-${id}-tip`)}>
            <button
              ref={(el) => {
                if (el === null) tabRefs.current.delete(id);
                else tabRefs.current.set(id, el);
              }}
              type="button"
              role="tab"
              id={`data-tab-${id}`}
              aria-selected={tab === id}
              aria-controls="data-tabpanel"
              tabIndex={tab === id ? 0 : -1}
              className="dp-tab"
              onClick={() => setTab(id)}
              onKeyDown={onTabKey}
            >
              {t(`data-tab-${id}`)}
            </button>
          </Tooltip>
        ))}
      </div>
      <div className="dp-body" role="tabpanel" id="data-tabpanel" aria-labelledby={`data-tab-${tab}`} aria-busy={stale || undefined}>
        <CopyContext.Provider value={copyState}>{body}</CopyContext.Provider>
      </div>
      <p className={`dp-copy-status${copyStatus?.ok === false ? " dp-error" : ""}`} role="status" data-testid="data-copy-status">
        {copyStatus === null
          ? ""
          : copyStatus.ok
            ? t("data-copied", { value: copyStatus.value })
            : t("data-copy-failed", { reason: copyStatus.reason })}
      </p>
    </div>
  );
}

/** Image au début perdu : le libellé de sa vignette et ce qu'on en sait (LOST.UI.01). */
function LostGroup({ item }: { item: FrameItem }): JSX.Element | null {
  const t = useT();
  if (!isLost(item)) return null;
  return (
    <Group id="lost" titleId="lost-label-start" title={lostLabel(t, item.lost)}>
      {lostDetail(t, item).map((line) => (
        <p key={line} className="dp-note">
          {line}
        </p>
      ))}
    </Group>
  );
}

/** « Fiche › » : la fiche en clair (onglet Syntaxe) à la ligne `fact`, avec son verdict. */
function OpenSheet({ fact }: { fact: FactName }): JSX.Element {
  const t = useT();
  const store = useAppStore();
  const tip = t("data-open-sheet-tip", { row: t(fact === "profile" ? "data-profile" : "data-level") });
  return (
    <Tooltip content={tip}>
      <button type="button" className="kv-action" data-testid="data-open-sheet" aria-label={tip} onClick={() => store.getState().openSheet(fact)}>
        {t("data-open-sheet")}
      </button>
    </Tooltip>
  );
}

// Mêmes éléments à chaque rendu : `KeyValue` est sous `memo`.
const OPEN_PROFILE = <OpenSheet fact="profile" />;
const OPEN_LEVEL = <OpenSheet fact="level" />;

function SequenceGroup({
  frame,
  noData,
  stats,
  error,
  interp,
  n,
}: {
  frame: FrameData | null;
  /** Image perdue sans aucun octet : les valeurs de la piste restent montrées. */
  noData: boolean;
  stats: SeqStats | null;
  error: Failure | null;
  interp: (v: InterpView | null) => string;
  n: (v: number) => string;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  // HEVC codé en trames : taille et rapport d'image sont ceux d'une trame, le moteur le dit dans la fiche.
  const oneField = useSheetState()?.sheet?.rows.some((r) => r.value.type === "size" && r.value.one_field) === true;
  const ofField = (value: string): string => (oneField ? t("sheet-v-one-field", { value }) : value);
  if (frame === null && !noData) {
    return <Group id="seq" titleId="data-group-seq" error={error}>{error === null && <Pending />}</Group>;
  }
  const s = frame?.sequence ?? null;
  const dash = "—";
  let level = dash;
  // Non traduisible seulement fait de noms normatifs (comme le profil) : un niveau ou un tier
  // rendu par un message du moteur (`msg`) se traduit.
  let levelRaw = false;
  let fps = dash;
  let depth = dash;
  if (s !== null) {
    const tier = s.codec === "hevc" ? s.tier : null;
    level = `${interp(s.level)} · ${tier !== null ? `${interp(tier)} tier` : dash}`;
    levelRaw = s.level?.type !== "msg" && tier?.type !== "msg";
    const r = s.frame_rate;
    fps =
      r === null
        ? dash
        : t("data-fps-value", { fps: r.den === 1 ? String(r.num) : formatDecimal(r.num / r.den, 2, l), scan: s.scan });
    depth =
      s.bit_depth_luma === s.bit_depth_chroma
        ? t("data-depth-same", { bits: s.bit_depth_luma })
        : t("data-depth-split", { luma: s.bit_depth_luma, chroma: s.bit_depth_chroma });
  }
  return (
    <Group id="seq" titleId="data-group-seq" error={error}>
      <KeyValue keyId="data-codec" tipId="data-codec-tip" value={s === null ? dash : CODEC_NAMES[s.codec]} raw />
      <KeyValue keyId="data-profile" tipId="data-profile-tip" value={s === null ? dash : interp(s.profile)} raw={s?.profile?.type === "name"} action={OPEN_PROFILE} />
      <KeyValue keyId="data-level" tipId="data-level-tip" value={level} raw={levelRaw} action={OPEN_LEVEL} />
      <KeyValue keyId="data-resolution" tipId="data-resolution-tip" value={s === null ? dash : ofField(`${s.width} × ${s.height}`)} {...(s === null ? {} : { copyValue: `${s.width} × ${s.height}` })} />
      <KeyValue keyId="data-fps" tipId="data-fps-tip" value={fps} />
      <KeyValue
        keyId="data-aspect"
        tipId="data-aspect-tip"
        value={s === null ? dash : `${aspectLabel("sar", s.sar)} / ${ofField(aspectLabel("dar", s.dar))}`}
        {...(s === null ? {} : { copyValue: `${aspectLabel("sar", s.sar)} / ${aspectLabel("dar", s.dar)}` })}
        raw={!oneField}
      />
      <KeyValue keyId="data-chroma" tipId="data-chroma-tip" value={s === null ? dash : (CHROMA[s.chroma] ?? dash)} />
      <KeyValue keyId="data-depth" tipId="data-depth-tip" value={depth} />
      <KeyValue
        keyId="data-ctb"
        tipId="data-ctb-tip"
        value={s?.ctb_size == null ? dash : `${s.ctb_size} × ${s.ctb_size}`}
      />
      <KeyValue
        keyId="data-frames"
        tipId="data-frames-tip"
        value={
          stats === null
            ? dash
            : stats.start_lost === undefined
              ? n(stats.published)
              : t("data-frames-lost", { n: stats.published, lost: stats.start_lost })
        }
      />
      <KeyValue
        keyId="data-duration"
        tipId="data-duration-tip"
        value={stats?.duration == null ? dash : durationLabel(stats.duration)}
      />
      <KeyValue
        keyId="data-bitrate"
        tipId="data-bitrate-tip"
        value={stats?.mean_bps == null ? dash : formatRate(stats.mean_bps, l)}
      />
    </Group>
  );
}

/** Type de l'image : unité `nal` si elle est lue, sinon la lettre du type, ou « type inconnu ». */
function TypeRow({ picture, nal }: { picture: PictureKind; nal: string | null }): JSX.Element {
  const t = useT();
  const unknown = picture === "UNKNOWN";
  return (
    <KeyValue
      keyId="data-type"
      tipId={unknown ? "type-unknown-tip" : "data-type-tip"}
      value={nal ?? (unknown ? t("type-unknown") : picture)}
      raw={!unknown || nal !== null}
      lead={
        <span className={`dp-badge dp-badge-${picture}`} aria-hidden="true" translate="no">
          {typeLetter(picture)}
        </span>
      }
    />
  );
}

function PictureGroup({
  frame,
  noData,
  item,
  error,
  n,
}: {
  frame: FrameData | null;
  noData: boolean;
  /** Entrée de l'index : tout ce qu'on sait d'une image perdue sans aucun octet (`noData`). */
  item: FrameItem;
  error: Failure | null;
  n: (v: number) => string;
}): JSX.Element {
  const t = useT();
  // Début perdu : la structure n'a pas été lue, le moteur en rend une par défaut.
  const startLost = isLost(item);
  if (frame === null) {
    if (!noData) return <Group id="pic" titleId="data-group-pic">{error === null && <Pending />}</Group>;
    return (
      <Group id="pic" titleId="data-group-pic">
        <TypeRow picture={item.picture} nal={null} />
        <KeyValue keyId="data-decode" tipId="data-decode-tip" value={n(item.decode_idx)} />
        <KeyValue keyId="data-pres" tipId="data-pres-tip" value={n(item.pres_idx)} />
        <KeyValue keyId="data-size" tipId="data-size-tip" value={t("data-size-value", { n: n(item.size) })} />
      </Group>
    );
  }
  const p = frame.pic;
  const tiles = frame.tiles;
  const tileText =
    tiles !== null ? `${tiles.col_bd.length - 1} × ${tiles.row_bd.length - 1}` : p.tiles === null ? "—" : String(p.tiles);
  const tc = p.timecode;
  const two = (v: number): string => String(v).padStart(2, "0");
  return (
    <Group id="pic" titleId="data-group-pic">
      <TypeRow picture={p.picture} nal={p.nal_unit_name === null ? null : `${p.nal_unit_name} (${p.nal_unit_type ?? "—"})`} />
      <KeyValue keyId="data-decode" tipId="data-decode-tip" value={n(frame.entry.decode_idx)} />
      <KeyValue keyId="data-pres" tipId="data-pres-tip" value={n(frame.entry.pres_idx)} />
      {frame.poc === null && p.temporal_reference !== null ? (
        <KeyValue keyId="data-tref" tipId="data-tref-tip" value={String(p.temporal_reference)} />
      ) : (
        <KeyValue keyId="data-poc" tipId="data-poc-tip" value={frame.poc === null ? "—" : String(frame.poc)} />
      )}
      <KeyValue keyId="data-size" tipId="data-size-tip" value={t("data-size-value", { n: n(frame.size) })} />
      <KeyValue keyId="data-structure" tipId="data-structure-tip" value={startLost ? "—" : t("data-structure-value", { s: p.structure })} mono={false} />
      <KeyValue keyId="data-scan" tipId="data-scan-tip" value={t("data-scan-value", { scan: p.scan })} mono={false} />
      <KeyValue keyId="data-slices" tipId="data-slices-tip" value={p.slices === 0 ? "—" : `${p.slices} · ${tileText}`} />
      <KeyValue keyId="data-params" tipId="data-params-tip" value={paramsLabel(p.param_sets)} raw />
      {tc !== null && (
        <KeyValue
          keyId="data-timecode"
          tipId="data-timecode-tip"
          value={`${two(tc.hours)}:${two(tc.minutes)}:${two(tc.seconds)}${tc.drop_frame ? ";" : ":"}${two(tc.frames)}`}
        />
      )}
      {p.afd !== null && <KeyValue keyId="data-afd" tipId="data-afd-tip" value={String(p.afd)} />}
    </Group>
  );
}

/**
 * Groupe MP4 de l'onglet Transport (DataPanel.dc.html, F31) : échantillon de l'image. Temps et
 * décalage CTS dans la timescale de la piste, suivis des secondes ; position en hexadécimal ;
 * morceau (`stsc`) d'un MP4 non fragmenté, fragment d'un fMP4.
 */
function Mp4Group({
  sample,
  error,
  n,
  l,
}: {
  sample: Mp4SampleView | null;
  error: Failure | null;
  n: (v: number) => string;
  l: "fr" | "en";
}): JSX.Element {
  const t = useT();
  if (sample === null) {
    return <Group id="mp4" titleId="data-group-mp4" error={error}>{error === null && <Pending />}</Group>;
  }
  const secs = (v: number): string => (sample.timescale > 0 ? ` · ${formatDecimal(v / sample.timescale, 3, l)}\u00a0s` : "");
  const cts = sample.cts_offset;
  return (
    <Group id="mp4" titleId="data-group-mp4" error={error}>
      <KeyValue keyId="data-mp4-track" tipId="data-mp4-track-tip" value={String(sample.track_id)} />
      <KeyValue keyId="data-mp4-sample" tipId="data-mp4-sample-tip" value={n(sample.sample)} />
      <KeyValue keyId="data-mp4-timestamp" tipId="data-mp4-timestamp-tip" value={`${n(sample.dts)}${secs(sample.dts)}`} />
      <KeyValue keyId="data-mp4-cts" tipId="data-mp4-cts-tip" value={`${cts > 0 ? "+" : ""}${n(cts)}${secs(cts)}`} />
      <KeyValue keyId="data-mp4-position" tipId="data-mp4-position-tip" value={`0x${sample.offset.toString(16).toUpperCase()}`} />
      <KeyValue
        keyId="data-mp4-chunk"
        tipId="data-mp4-chunk-tip"
        value={
          sample.chunk !== null
            ? n(sample.chunk)
            : sample.fragment !== null
              ? t("data-mp4-fragment", { n: n(sample.fragment) })
              : "—"
        }
      />
    </Group>
  );
}

function TracksGroup({
  alignment,
  error,
  n,
  mp4 = false,
}: {
  alignment: Alignment | AlignRefusal | null;
  error: Failure | null;
  n: (v: number) => string;
  /** Pistes d'un MP4 : désignées par leur track_ID, unités par leur instant brut (`raw_time`). */
  mp4?: boolean;
}): JSX.Element {
  const t = useT();
  const failureText = useFailureText();
  if (alignment === null) {
    return <Group id="tracks" titleId="data-group-tracks" error={error}>{error === null && <Pending />}</Group>;
  }
  if ("refused" in alignment) {
    // Ce que le moteur dit de la piste, en note : une réponse, pas une alerte répétée à chaque pas.
    return (
      <Group id="tracks" titleId="data-group-tracks">
        <p className="dp-note" data-testid="data-tracks-refused">
          {failureText(alignment.refused).message}
        </p>
      </Group>
    );
  }
  if (alignment.start_lost !== undefined) {
    return (
      <Group id="tracks" titleId="data-group-tracks" error={error}>
        <p className="dp-note" data-testid="data-tracks-start-lost">
          {t("data-tracks-start-lost", { why: alignment.start_lost })}
        </p>
      </Group>
    );
  }
  const trackValue = (track: TrackUnitsView): string => {
    const codec = track.kind.type === "audio" && track.kind.codec !== null ? ` ${AUDIO_CODEC_NAMES[track.kind.codec]}` : "";
    const parts = [`${mp4 ? `track_ID ${track.pid}` : pidHex(track.pid)}${codec}`, t(`data-units-${track.unit}`, { n: track.units.length })];
    const times = new Set(track.units.map((u) => unitTime(u)));
    if (times.size > 0) parts.push([...times].join(", "));
    if (track.unplaced > 0) parts.push(t("data-unplaced", { n: track.unplaced }));
    if (track.status.type !== "complete") parts.push(alignLabel(track.status, t));
    return parts.join(" · ");
  };
  const ruleTip = (r: AlignRuleName): string => `data-rule-${r}-tip`;
  /** Instant brut d'une unité : PTS du flux, PTS dérivé, ou instant d'arrivée (sections). */
  function unitTime(u: UnitView): string {
    // Échantillon MP4 : instant brut dans le repère de sa piste (timescale, liste d'édition appliquée).
    if (u.pts33 === null) return u.raw_time == null ? "—" : t("data-unit-raw", { time: n(u.raw_time) });
    switch (u.time_kind) {
      case "pts":
        return `PTS ${n(u.pts33)}`;
      case "derived":
        return t("data-unit-derived", { time: n(u.pts33) });
      case "arrival":
        return t("data-unit-arrival", { time: n(u.pts33) });
      case "none":
        return "—";
    }
  }
  return (
    <Group id="tracks" titleId="data-group-tracks" error={error}>
      {alignment.tracks.length === 0 && !alignment.captions && <p className="dp-note">{t("data-no-tracks")}</p>}
      {alignment.tracks.map((track) => (
        <KeyValue key={track.pid} keyId={`data-track-${track.kind.type}`} tipId={ruleTip(track.rule)} value={trackValue(track)} />
      ))}
      {alignment.captions && (
        <KeyValue keyId="data-captions" tipId="data-captions-tip" value={t("data-captions-value")} mono={false} />
      )}
    </Group>
  );
}
