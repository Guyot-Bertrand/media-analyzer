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
import { formatInt } from "../../i18n/format";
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
}: {
  session: SessionId;
  scope: BoxScopeRef;
  box: BoxView;
  link: FrameLink | null;
  digits: number;
  tableApi: MutableRefObject<TableApi | null>;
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
  const autoMode: Mode = !decoded ? "bytes" : hasTable && (d?.entries?.total ?? 0) > 1 ? "table" : "fields";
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
            {box.kind === "elst" && d.entries !== null && d.entries.rows.length > 0 && <EditList rows={d.entries.rows} columns={d.entries.columns} />}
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

/** Schéma de la liste d'édition (G4) : temps du média → temps de présentation, entrée par entrée. */
function EditList({ rows, columns }: { rows: ParamValue[][]; columns: string[] }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const dur = columns.indexOf("segment_duration");
  const media = columns.indexOf("media_time");
  const spans = rows.map((r) => ({ duration: intOf(r[dur]) ?? 0, media: intOf(r[media]) }));
  const total = spans.reduce((a, s) => a + s.duration, 0);
  return (
    <figure className="bx-g4" aria-label={t("box-g4")}>
      <figcaption>
        <b>{t("box-g4")}</b> <span>{t("box-g4-sub")}</span>
      </figcaption>
      <div className="bx-g4-bar">
        {spans.map((s, i) => (
          <span
            key={i}
            className={s.media === -1 ? "bx-g4-seg bx-g4-seg--empty" : "bx-g4-seg"}
            style={{ flexGrow: total === 0 ? 1 : Math.max(s.duration / total, 0.02) }}
            title={s.media === -1 ? t("box-g4-empty", { duration: formatInt(s.duration, l) }) : t("box-g4-edit", { duration: formatInt(s.duration, l), media: formatInt(s.media ?? 0, l) })}
          >
            {s.media === -1 ? t("box-g4-empty-short") : formatInt(s.media ?? 0, l)}
          </span>
        ))}
      </div>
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
