// Détail de la boîte sélectionnée (BoxTree.dc.html) : en-tête (pastille, type, nom du registre,
// norme, état, offset, taille, en-tête 8/16, version, flags, « Voir le message »), avertissements
// visibles (lecture coupée `cut`, nombre d'entrées invalide `invalid_count`), puis trois modes :
// Champs (champ, valeur, interprétation, LED ; schéma de la liste d'édition sous `elst`), Table
// (`PagedTable`, pages de 200) et Octets (`HexView`, pages de 4 Kio lues par `box_bytes`, en-tête
// surligné). Une boîte reconnue mais non décodée, ou inconnue, s'ouvre en Octets ; une table de plus
// d'une entrée en Table.
import {
  MAX_BOX_BYTES_PAGE,
  type BoxBytes,
  type BoxDetail as BoxDetailValue,
  type BoxGroupView,
  type BoxScopeRef,
  type BoxView,
  type ParamValue,
  type SessionId,
} from "@contract";
import { useEffect, useId, useState, type JSX, type MutableRefObject } from "react";
import { asFailure, isAbort } from "../../api/errors";
import { formatHex } from "../../format/pid";
import { formatDecimal, formatInt } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { beginNavigation, goToFrame } from "../../store/goto";
import { useApp, useAppStore, useClient } from "../../store/context";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { HexView } from "../HexView/HexView";
import { Led, LED_LABEL_IDS } from "../Led/Led";
import { revealInReport } from "../ReportTable/reveal";
import { Tooltip } from "../Tooltip/Tooltip";
import { LED_OF_SEVERITY, bytesOfHex, familyOf, formatParam, intOf, stateWord } from "./boxes";
import { PagedTable, TABLE_PAGE, type TableApi } from "./PagedTable";

export type { TableApi };

/** Lien des lignes d'une table vers leur image : rang de la ligne, ou valeur (n° d'échantillon) − 1. */
export interface FrameLink {
  video: number;
  base: number;
  by: "index" | "value";
}

/** Pseudo-champs rendus en avertissements, jamais en champs. */
const WARNING_FIELDS = new Set(["cut", "invalid_count"]);

type Mode = "fields" | "table" | "bytes";

export function BoxDetail({
  session,
  scope,
  box,
  link,
  digits,
  tableApi,
  editTimes,
}: {
  session: SessionId;
  scope: BoxScopeRef;
  box: BoxView;
  link: FrameLink | null;
  digits: number;
  tableApi: MutableRefObject<TableApi | null>;
  /** Échelles de temps d'une liste d'édition (`elst`), lues dans sa piste. */
  editTimes?: (box: BoxView, signal: AbortSignal) => Promise<EditTimes>;
}): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const l = useLocale() === "en" ? "en" : "fr";
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const tabsId = useId();

  const [from, setFrom] = useState(0);
  // Dernière réponse, avec la page qu'elle sert : une autre page est « en lecture » jusqu'à la sienne.
  const [state, setState] = useState<{ from: number; value: BoxDetailValue | null; error: Failure | null } | null>(null);
  const [mode, setMode] = useState<Mode | null>(null);
  const [bytesPage, setBytesPage] = useState(0);
  const [notice, setNotice] = useState<string | null>(null);
  const [times, setTimes] = useState<EditTimes | null>(null);
  useEffect(() => {
    if (box.kind !== "elst" || editTimes === undefined) return;
    const ctrl = new AbortController();
    editTimes(box, ctrl.signal).then(
      (v) => {
        if (!ctrl.signal.aborted) setTimes(v);
      },
      () => undefined,
    );
    return () => ctrl.abort();
  }, [box, editTimes]);

  useEffect(() => {
    const ctrl = new AbortController();
    client.query("box_detail", { session, scope, path: box.path, from, count: TABLE_PAGE }, { signal: ctrl.signal }).then(
      (value) => setState({ from, value, error: null }),
      (e: unknown) => {
        if (!isAbort(e)) setState((cur) => ({ from, value: cur?.value ?? null, error: asFailure(e) }));
      },
    );
    return () => ctrl.abort();
  }, [client, session, scope, box.path, from]);

  const d = state?.value ?? null;
  const loading = state === null || state.from !== from;
  const failure = state !== null && state.from === from ? state.error : null;
  const decoded = (d?.known ?? box.known) === "decoded";
  const hasTable = d?.entries !== null && d?.entries !== undefined;
  // Liste d'édition : toujours ses champs et son schéma G4 (D8), même à plusieurs entrées.
  const autoMode: Mode = !decoded ? "bytes" : box.kind !== "elst" && hasTable && (d?.entries?.total ?? 0) > 1 ? "table" : "fields";
  const shown: Mode = mode ?? autoMode;

  const goImage = (decodeIdx: number): void => {
    if (link === null) return;
    const holds = beginNavigation(store);
    client.query("frame_data", { session, video: link.video, decode_idx: decodeIdx }).then(
      (data) => {
        if (holds()) goToFrame(store.getState(), data.entry.pres_idx, data.video);
      },
      (e: unknown) => {
        if (!isAbort(e)) setNotice(failureText(asFailure(e)).message);
      },
    );
  };
  const imageOf =
    link === null
      ? null
      : (index: number, row: readonly ParamValue[]): number | null => {
          if (link.by === "index") return link.base + index;
          const v = intOf(row[0]);
          return v === null || v < 1 ? null : link.base + v - 1;
        };

  const openMessage = (seq: number): void => {
    client.query("report_page", { session, from: seq === 0 ? { type: "start" } : { type: "after", seq: seq - 1 }, limit: 1 }).then(
      (p) => {
        const row = p.rows[0];
        if (row !== undefined) revealInReport(store, row);
      },
      (e: unknown) => {
        if (!isAbort(e)) setNotice(failureText(asFailure(e)).message);
      },
    );
  };

  const word = stateWord(d?.state ?? box.state, d?.known ?? box.known);
  const headWord = word === null ? "box-state-decoded-head" : `box-state-${word}-head`;
  const fields = d?.fields.filter((f) => !WARNING_FIELDS.has(f.name)) ?? [];
  const warnings = d?.fields.filter((f) => WARNING_FIELDS.has(f.name)) ?? [];
  const pagesOfBytes = Math.max(1, Math.ceil(box.size / MAX_BOX_BYTES_PAGE));

  const modes: { id: Mode; label: string; tip: string; disabled: boolean }[] = [
    { id: "fields", label: t("box-mode-fields"), tip: t("box-mode-fields-tip"), disabled: !decoded },
    { id: "table", label: t("box-mode-table"), tip: t("box-mode-table-tip"), disabled: !hasTable },
    { id: "bytes", label: t("box-mode-bytes"), tip: t("box-mode-bytes-tip"), disabled: false },
  ];

  return (
    <div className="bx-d">
      <header className="bx-d-head" data-testid="box-detail-head">
        <div className="bx-d-title">
          <span className={`bx-fam bx-fam--${word === "unknown" ? "unknown" : familyOf(box.kind)}`} aria-hidden="true" />
          <span className="bx-d-kind mono" translate="no">
            {box.kind}
          </span>
          <span className="bx-d-name" translate="no">
            {(d?.name ?? box.name) ?? t("box-unregistered")}
          </span>
          {d?.spec != null && (
            <span className="bx-d-spec" translate="no">
              {d.spec}
            </span>
          )}
          <Tooltip content={t(word === null ? "box-state-decoded-tip" : `box-state-${word}-tip`)}>
            <span className={`box-state box-state--${word ?? "decoded"}`}>{t(headWord)}</span>
          </Tooltip>
          <span className="bx-spacer" />
          {box.led !== null && <Led state={LED_OF_SEVERITY[box.led]} size={12} label={t(LED_LABEL_IDS[LED_OF_SEVERITY[box.led]])} />}
          {d?.message != null && (
            <Tooltip content={t("box-message-tip")}>
              <button type="button" className="bx-msg" onClick={() => openMessage(d.message ?? 0)}>
                {t("box-message")}
              </button>
            </Tooltip>
          )}
        </div>
        <div className="bx-d-meta mono" data-testid="box-meta">
          <span>
            {t("box-meta-offset")} <b>{formatHex(box.offset, digits, upper)}</b>
          </span>
          <span>
            {t("box-meta-size")} <b>{formatInt(box.size, l)}</b>
          </span>
          <span>
            {t("box-meta-header")} <b>{formatInt(box.header_len, l)}</b>
          </span>
          {d?.version != null && (
            <span>
              {t("box-meta-version")} <b>{d.version}</b>
            </span>
          )}
          {d?.flags != null && (
            <span>
              {t("box-meta-flags")} <b>{formatHex(d.flags, 6, upper)}</b>
            </span>
          )}
          {d?.large === true && <span>{t("box-meta-large")}</span>}
        </div>
      </header>
      {warnings.map((w) => {
        const sev = w.led ?? "warning";
        return (
          <p key={w.name} role="alert" className={`bx-warning bx-warning--${sev}`} data-testid="box-warning" data-led={sev}>
            <Led state={LED_OF_SEVERITY[sev]} size={11} label={t(LED_LABEL_IDS[LED_OF_SEVERITY[sev]])} />
            {w.note === null ? t(`box-field-${w.name.replace(/_/g, "-")}`) : msg(w.note)}
          </p>
        );
      })}
      {notice !== null && (
        <p role="status" className="bx-notice" data-testid="box-detail-notice">
          {notice}
        </p>
      )}
      <div role="tablist" aria-label={t("box-modes")} className="bx-modes">
        {modes.map((m) => (
          <Tooltip key={m.id} content={m.tip}>
            <button
              type="button"
              role="tab"
              id={`${tabsId}-${m.id}`}
              aria-selected={shown === m.id}
              aria-disabled={m.disabled || undefined}
              aria-controls={`${tabsId}-panel`}
              className={shown === m.id ? "bx-mode bx-mode--on" : "bx-mode"}
              onClick={() => {
                if (!m.disabled) setMode(m.id);
              }}
            >
              {m.label}
            </button>
          </Tooltip>
        ))}
      </div>
      <div role="tabpanel" id={`${tabsId}-panel`} aria-labelledby={`${tabsId}-${shown}`} className="bx-d-body">
        {failure !== null ? (
          <p className="bx-error">{failureText(failure).message}</p>
        ) : d === null ? (
          <p className="bx-loading">{t("box-loading")}</p>
        ) : shown === "bytes" ? (
          <BoxBytesView session={session} scope={scope} box={box} page={bytesPage} pages={pagesOfBytes} onPage={setBytesPage} digits={digits} />
        ) : shown === "table" && d.entries !== null ? (
          <PagedTable label={box.kind} entries={d.entries} loading={loading} onPage={setFrom} imageOf={imageOf} onImage={goImage} apiRef={tableApi} />
        ) : (
          <>
            {fields.length === 0 ? (
              <p className="bx-none">{t("box-no-fields")}</p>
            ) : (
              <div role="table" aria-label={t("box-mode-fields")} className="bx-fields">
                <div role="row" className="bx-field bx-field--head">
                  <span role="columnheader">{t("box-field-col-name")}</span>
                  <span role="columnheader">{t("box-field-col-value")}</span>
                  <span role="columnheader">{t("box-field-col-note")}</span>
                </div>
                {fields.map((f, i) => (
                  <div key={`${f.name}-${i}`} role="row" className="bx-field" data-testid="box-field" data-name={f.name} data-led={f.led ?? undefined}>
                    <Tooltip content={t(`box-field-${f.name.replace(/_/g, "-")}`)}>
                      <span role="cell" className="bx-f-name mono" translate="no">
                        {f.name}
                      </span>
                    </Tooltip>
                    <span role="cell" className="bx-f-value mono">
                      {formatParam(f.value, l, upper)}
                    </span>
                    <span role="cell" className="bx-f-note">
                      {f.led !== null && <Led state={LED_OF_SEVERITY[f.led]} size={11} label={t(LED_LABEL_IDS[LED_OF_SEVERITY[f.led]])} />}
                      {f.note === null ? "" : msg(f.note)}
                    </span>
                  </div>
                ))}
              </div>
            )}
            {box.kind === "elst" && d.entries !== null && d.entries.rows.length > 0 && <EditList rows={d.entries.rows} columns={d.entries.columns} times={times} />}
          </>
        )}
      </div>
    </div>
  );
}

/** Octets de la boîte par pages de 4 Kio (`box_bytes`), en-tête surligné sur la 1re page. */
function BoxBytesView({
  session,
  scope,
  box,
  page,
  pages,
  onPage,
  digits,
}: {
  session: SessionId;
  scope: BoxScopeRef;
  box: BoxView;
  page: number;
  pages: number;
  onPage: (p: number) => void;
  digits: number;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const client = useClient();
  const failureText = useFailureText();
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const [got, setGot] = useState<{ page: number; value: BoxBytes | null; error: Failure | null } | null>(null);
  useEffect(() => {
    const ctrl = new AbortController();
    client.query("box_bytes", { session, scope, path: box.path, from: page * MAX_BOX_BYTES_PAGE, len: MAX_BOX_BYTES_PAGE }, { signal: ctrl.signal }).then(
      (value) => setGot({ page, value, error: null }),
      (e: unknown) => {
        if (!isAbort(e)) setGot({ page, value: null, error: asFailure(e) });
      },
    );
    return () => ctrl.abort();
  }, [client, session, scope, box.path, page]);
  const current = got !== null && got.page === page ? got : null;
  const bytes = current?.value === null || current === null ? null : bytesOfHex(current.value.hex);
  const from = page * MAX_BOX_BYTES_PAGE;
  return (
    <div className="bx-bytes">
      <div role="toolbar" aria-label={t("box-bytes-pager")} className="bx-pager">
        <button type="button" className="bx-icon" aria-label={t("box-bytes-prev")} disabled={page === 0} onClick={() => onPage(page - 1)}>
          ‹
        </button>
        <span className="bx-range mono" data-testid="box-bytes-page">
          {t("box-bytes-page", { page: formatInt(page + 1, l), pages: formatInt(pages, l) })}
        </span>
        <button type="button" className="bx-icon" aria-label={t("box-bytes-next")} disabled={page >= pages - 1} onClick={() => onPage(page + 1)}>
          ›
        </button>
        <span className="bx-hint">{t("box-bytes-per-page")}</span>
      </div>
      <HexView
        unit={bytes === null ? null : { key: `${box.path.join("/")}:${page}`, auOffset: 0, length: bytes.length, emulation: [] }}
        bytes={bytes}
        node={null}
        upper={upper}
        status={current === null ? t("box-loading") : current.error !== null ? failureText(current.error).message : null}
        onPick={() => undefined}
        base={box.offset + from}
        marked={page === 0 ? { first: 0, last: box.header_len - 1 } : null}
        title={t("box-bytes-title")}
        summary={t("box-bytes-summary", { first: formatHex(box.offset + from, digits, upper), header: formatInt(box.header_len, l) })}
        legend={t("box-bytes-legend")}
        bits={false}
      />
    </div>
  );
}

/**
 * Échelles de temps d'une liste d'édition : film (`mvhd`), média (`mdhd`), durée d'une image (`stts`,
 * piste vidéo seulement).
 */
export interface EditTimes {
  movie: number | null;
  media: number | null;
  delta: number | null;
}

/** Instant en secondes : « 0 », « 0,08 s », « 30:00,08 », « 1:30:00,08 ». */
export function clockOf(s: number, l: "fr" | "en"): string {
  if (s === 0) return "0";
  if (Math.abs(s) < 60) return `${formatDecimal(s, 2, l)}\u00a0s`;
  const cs = Math.round(s * 100);
  const two = (n: number): string => String(n).padStart(2, "0");
  const h = Math.floor(cs / 360_000);
  const m = Math.floor(cs / 6_000) % 60;
  const sec = Math.floor(cs / 100) % 60;
  const head = h > 0 ? `${h}:${two(m)}` : String(m);
  return `${head}:${two(sec)}${l === "fr" ? "," : "."}${two(cs % 100)}`;
}

/** Largeur du schéma (unités du `viewBox`). */
const G4_W = 560;

/**
 * Schéma de la liste d'édition (G4, BoxTree.dc.html) : temps du média (échelle `mdhd`) en haut,
 * temps de présentation (échelle du film) en bas, chaque édition reliée de l'un à l'autre, en
 * secondes ; le début du média sauté (`media_time` de la 1re édition) dit en images décodées et non
 * présentées (durée d'une image : `stts`). Sans échelle connue, les valeurs brutes.
 */
function EditList({ rows, columns, times }: { rows: ParamValue[][]; columns: string[]; times: EditTimes | null }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const dur = columns.indexOf("segment_duration");
  const mediaCol = columns.indexOf("media_time");
  const movieTs = times?.movie ?? null;
  const mediaTs = times?.media ?? null;
  const known = movieTs !== null && movieTs > 0 && mediaTs !== null && mediaTs > 0;
  // Éditions en secondes (ou en unités brutes sans échelle) sur les deux axes.
  const edits: { start: number; end: number; media: number | null; raw: number | null }[] = [];
  for (const r of rows) {
    const d = intOf(r[dur]) ?? 0;
    const m = intOf(r[mediaCol]);
    const length = known ? d / (movieTs ?? 1) : d;
    const start = edits.at(-1)?.end ?? 0;
    edits.push({ start, end: start + length, media: m === null || m < 0 ? null : known ? m / (mediaTs ?? 1) : m, raw: m });
  }
  const at = edits.at(-1)?.end ?? 0;
  const shown = edits.filter((e) => e.media !== null);
  const span = Math.max(at, ...shown.map((e) => (e.media ?? 0) + (e.end - e.start)), 1e-9);
  const x = (v: number): number => (v / span) * G4_W;
  const label = (from: number, to: number): string => (known ? t("box-g4-span", { from: clockOf(from, l), to: clockOf(to, l) }) : t("box-g4-span", { from: formatInt(from, l), to: formatInt(to, l) }));
  const first = shown[0];
  const skipRaw = first?.raw ?? 0;
  const skipS = known && first !== undefined ? (first.media ?? 0) : null;
  const pictures = times?.delta != null && times.delta > 0 && skipRaw > 0 ? Math.round(skipRaw / times.delta) : null;
  const ms = skipS === null ? null : formatInt(Math.round(skipS * 1000), l);
  const skipText =
    skipRaw <= 0
      ? null
      : pictures !== null
        ? t("box-g4-skip", { time: formatInt(skipRaw, l), n: pictures, count: formatInt(pictures, l) })
        : ms !== null
          ? t("box-g4-skip-time", { time: formatInt(skipRaw, l), ms })
          : null;
  const alt =
    skipRaw > 0 && ms !== null && pictures !== null
      ? t("box-g4-alt", { ms, n: pictures, count: formatInt(pictures, l) })
      : t("box-g4-alt-plain", { n: rows.length, count: formatInt(rows.length, l) });
  return (
    <figure className="bx-g4" aria-label={t("box-g4")}>
      <figcaption>
        <b>{t("box-g4")}</b> <span>{t("box-g4-sub")}</span>
      </figcaption>
      <svg role="img" aria-label={alt} width="100%" height="104" viewBox={`0 0 ${G4_W} 104`} preserveAspectRatio="none" className="bx-g4-svg">
        <text x="0" y="12" className="bx-g4-axis">
          {mediaTs !== null ? t("box-g4-media", { timescale: formatInt(mediaTs, l) }) : t("box-g4-media-plain")}
        </text>
        <rect x="0" y="18" width={G4_W} height="14" rx="2" className="bx-g4-track" />
        {first !== undefined && (first.media ?? 0) > 0 && <rect x="0" y="18" width={x(first.media ?? 0)} height="14" rx="2" className="bx-g4-skipped" />}
        {edits.map((e, i) =>
          e.media === null ? (
            <rect key={`p${i}`} x={x(e.start)} y="72" width={Math.max(x(e.end) - x(e.start), 1)} height="14" rx="2" className="bx-g4-track" />
          ) : (
            <g key={`e${i}`}>
              <rect x={x(e.media)} y="18" width={Math.max(x(e.end - e.start), 1)} height="14" rx="2" className="bx-g4-edit" />
              <polygon points={`${x(e.media)},32 ${x(e.media + e.end - e.start)},32 ${x(e.end)},72 ${x(e.start)},72`} className="bx-g4-link" />
              <line x1={x(e.media)} y1="32" x2={x(e.start)} y2="72" className="bx-g4-line" />
              <rect x={x(e.start)} y="72" width={Math.max(x(e.end) - x(e.start), 1)} height="14" rx="2" className="bx-g4-edit" />
              <text x={x(e.media) + 4} y="29" className="bx-g4-label">
                {label(e.media, e.media + e.end - e.start)}
              </text>
              <text x={x(e.start) + 4} y="83" className="bx-g4-label">
                {label(e.start, e.end)}
              </text>
            </g>
          ),
        )}
        <text x="0" y="100" className="bx-g4-axis">
          {t("box-g4-pres")}
        </text>
        {skipText !== null && first !== undefined && (
          <text x={x(first.media ?? 0) + 4} y="48" className="bx-g4-skip">
            {skipText}
          </text>
        )}
      </svg>
    </figure>
  );
}

/** Détail d'un groupe de fragments (arbre groupé d'un fMP4 local). */
export function GroupDetail({ label, group }: { label: string; group: BoxGroupView }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  return (
    <div className="bx-d">
      <header className="bx-d-head" data-testid="box-detail-head">
        <div className="bx-d-title">
          <span className="bx-fam bx-fam--frag" aria-hidden="true" />
          <span className="bx-d-name">{label}</span>
          <span className="bx-spacer" />
          {group.led !== null && <Led state={LED_OF_SEVERITY[group.led]} size={12} label={t(LED_LABEL_IDS[LED_OF_SEVERITY[group.led]])} />}
        </div>
        <div className="bx-d-meta mono">
          <span>{t("box-group-fragments", { count: group.count, n: formatInt(group.count, l) })}</span>
        </div>
      </header>
      <p className="bx-none">{t("box-group-tip")}</p>
    </div>
  );
}
