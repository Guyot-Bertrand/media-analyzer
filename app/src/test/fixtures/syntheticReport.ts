// Moteur factice du rapport : `total` messages synthétiques (le message de rang r a le `seq` r,
// erreur 1.4 sur l'image r modulo 25 de la piste synthétique), compteurs, groupes donnés, pages par
// rang, image d'un message. Une page peut être retenue (`hold`) pour régler sa réponse plus tard.
// Pas des données du corpus ni des maquettes.
import type { ApiError, ReportCounts, ReportFilter, ReportGroup, ReportPage, ReportRow, Reply } from "@contract";
import { FakeTransport } from "../fakeTransport";
import { SYNTHETIC_VIDEO } from "./syntheticEngine";

/** Message synthétique de rang `row` : `seq` = rang, 1.4 « attendu 1, reçu 2 » sur le PID 0x0101. */
export function syntheticReportRow(row: number, over: Partial<ReportRow> = {}): ReportRow {
  const pres = row % 25;
  return {
    seq: row,
    run: 1,
    severity: "error",
    family: "tr101290",
    sub_family: "p1",
    indicator: "1.4",
    tr_priority: "p1",
    frame: { video: SYNTHETIC_VIDEO, decode_idx: pres, pres_idx: pres },
    offset: 188 * (1000 + row),
    description: {
      id: "tr-cc-error",
      params: [
        ["expected", { type: "uint", value: 1 }],
        ["got", { type: "uint", value: 2 }],
      ],
    },
    pid: 0x0101,
    packet: 1000 + row,
    program: 1,
    arrival: null,
    cause: null,
    ...over,
  };
}

/** Page retenue : requête reçue et réglage de sa réponse. */
export interface HeldPage {
  session: number;
  filter: ReportFilter | undefined;
  from: number;
  limit: number;
  resolve(rows?: ReportRow[]): void;
  /** Refus du moteur (erreur interne). */
  fail(): void;
}

export interface SyntheticReport {
  transport: FakeTransport;
  /** Pages retenues, dans l'ordre des requêtes. */
  held: HeldPage[];
}

/**
 * `total` messages (erreurs) ; `groups` : réponse de `report_groups` (aucun groupe par défaut) ;
 * `rowsOf` : messages d'un filtre (par défaut : les `total` messages synthétiques, quel que soit le
 * filtre) ; `hold(from)` : vrai pour retenir la page qui commence au rang `from`.
 */
export function syntheticReportEngine(
  o: {
    total?: number;
    groups?: ReportGroup[];
    truncated?: boolean;
    rowsOf?: (filter: ReportFilter | undefined) => { count: number; row: (r: number) => ReportRow };
    hold?: (from: number, session: number) => boolean;
  } = {},
): SyntheticReport {
  const transport = new FakeTransport();
  const held: HeldPage[] = [];
  const total = o.total ?? 0;
  const rowsOf =
    o.rowsOf ?? (() => ({ count: total, row: (r: number) => syntheticReportRow(r) }));
  transport.on("report_counts", (r) => {
    const value: ReportCounts = { errors: rowsOf(r.filter).count, warnings: 0, infos: 0, muted: 0, runs: [0, 1] };
    return { type: "ready", session: r.session, value };
  });
  transport.on("report_groups", (r) => ({
    type: "ready",
    session: r.session,
    value: { groups: o.groups ?? [], truncated: o.truncated ?? false, runs: [0, 1] },
  }));
  transport.on("report_page", (r) => {
    const src = rowsOf(r.filter);
    const from = r.from.type === "row" ? r.from.row : 0;
    const page = (rows?: ReportRow[]): Reply<ReportPage> => {
      const out = rows ?? [];
      if (rows === undefined) {
        for (let i = from; i < Math.min(src.count, from + r.limit); i++) out.push(src.row(i));
      }
      return { type: "ready", session: r.session, value: { rows: out, total: src.count, first_row: from, runs: [0, 1] } };
    };
    if (o.hold?.(from, r.session) !== true) return page();
    return new Promise<Reply<ReportPage> | ApiError>((resolve) => {
      held.push({
        session: r.session,
        filter: r.filter,
        from,
        limit: r.limit,
        resolve: (rows) => resolve(page(rows)),
        fail: () => resolve({ type: "internal", message: { id: "err-internal-x", params: [] } }),
      });
    });
  });
  transport.on("report_target", (r) => ({
    type: "ready",
    session: r.session,
    value: { video: SYNTHETIC_VIDEO, decode_idx: r.seq % 25, pres_idx: r.seq % 25 },
  }));
  return { transport, held };
}
