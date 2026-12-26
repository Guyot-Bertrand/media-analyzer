// Formats et navigation partagés par l'onglet Segments et la synthèse des variantes.
import type { EventKindName, SegmentOriginName, SegmentView, SessionId } from "@contract";
import type { EngineClient } from "../../api/client";
import { formatDecimal } from "../../i18n/format";
import type { StoreApi } from "zustand";
import type { AppState } from "../../store/app";
import { beginNavigation, goToFrame } from "../../store/goto";
import { urlParts } from "../OpenUrlDialog/url";

/** Espace insécable entre une valeur et son unité. */
export const NBSP = "\u00a0";

/** Origine d'un segment (absente d'un fragment local, ou d'un moteur antérieur : le drapeau seul). */
export function originOf(r: Pick<SegmentView, "origin" | "reconstructed">): SegmentOriginName {
  return r.origin ?? (r.reconstructed ? "reconstructed" : "listed");
}

/** Lettre de chaque origine (jamais une couleur d'état) ; son nom : `seg-origin-<origine>`. */
export const ORIGIN_LETTER: Record<SegmentOriginName, string> = { listed: "L", reconstructed: "R", computed: "C" };

/** Place d'un segment d'un MPD, telle que le moteur la donne. */
export interface DashPlace {
  period?: number | null;
  number?: number | null;
  time?: number | null;
}

/** Vrai pour un segment d'un MPD : sa clé `seq` n'est alors pas un numéro. */
export const hasPeriod = (p: DashPlace): boolean => p.period != null;

/** `$Number$` d'un segment d'un MPD, sinon son `$Time$` ; `null` sans l'un ni l'autre (index `sidx`). */
export function dashNumber(p: DashPlace): string | null {
  // Tels que l'URL les écrit : sans séparateur de milliers.
  return p.number != null ? String(p.number) : p.time != null ? `$Time$ ${p.time}` : null;
}

/** « Period[1] · 5 ». */
export const dashPlace = (p: DashPlace): string => `Period[${p.period ?? 0}] · ${dashNumber(p) ?? "—"}`;

/** Instant dans la variante : « 00:04:48.000 » (heures, minutes, secondes, millisecondes). */
export function timecode(seconds: number): string {
  const ms = Math.max(0, Math.round(seconds * 1000));
  const two = (v: number): string => String(v).padStart(2, "0");
  const h = Math.floor(ms / 3_600_000);
  const m = Math.floor((ms % 3_600_000) / 60_000);
  const s = Math.floor((ms % 60_000) / 1000);
  return `${two(h)}:${two(m)}:${two(s)}.${String(ms % 1000).padStart(3, "0")}`;
}

/** Durée en secondes à trois décimales : « 6,000 s » (fr), « 6.000 s » (en). */
export function seconds(v: number, l: "fr" | "en"): string {
  return `${formatDecimal(v, 3, l)}${NBSP}s`;
}

/** Écart signé en millisecondes : « +40 ms », « −12 ms ». */
export function signedMs(v: number, l: "fr" | "en"): string {
  const r = Math.round(v);
  const sign = r > 0 ? "+" : r < 0 ? "\u2212" : "±";
  return `${sign}${formatDecimal(Math.abs(r), 0, l)}${NBSP}ms`;
}

/** Nom normatif d'un genre d'événement (jamais traduit). */
export const EVENT_KIND_NAME: Record<EventKindName, string> = {
  id3: "ID3",
  scte35_section: "SCTE-35",
  hls_date_range: "EXT-X-DATERANGE",
  hls_cue: "EXT-X-CUE",
  emsg: "emsg",
  emib: "emib",
  dash_event: "EventStream",
};

/** URI montrée : raccourcie au dernier élément de chemin ; entière à part (identifiants compris). */
export function uriParts(uri: string): { short: string; full: string } {
  return { short: urlParts(uri).name, full: uri };
}

/**
 * Amène l'image courante sur l'image `decodeIdx` (ordre de décodage) de la piste montrée : son rang
 * de présentation est lu au moteur (`frame_data`). La dernière navigation gagne ; une réponse
 * arrivée après une autre navigation ou un autre pas est ignorée. Rejette l'échec de la lecture.
 */
export async function goToDecode(
  client: EngineClient,
  store: StoreApi<AppState>,
  session: SessionId,
  decodeIdx: number,
): Promise<void> {
  const s = store.getState();
  const video = s.current?.video ?? s.session?.file?.video ?? s.selection.video;
  if (video === null || video === undefined) return;
  const holds = beginNavigation(store);
  const data = await client.query("frame_data", { session, video, decode_idx: decodeIdx });
  if (!holds()) return;
  goToFrame(store.getState(), data.entry.pres_idx, data.video);
}

/**
 * Amène l'image courante sur la 1re image indexée du segment `index` (rang à partir de 0) ; rend
 * faux si le segment n'en a pas (encore). Rejette l'échec d'une lecture.
 */
export async function goToSegment(
  client: EngineClient,
  store: StoreApi<AppState>,
  session: SessionId,
  index: number,
): Promise<boolean> {
  const page = await client.query("segments", { session, from: index, count: 1 });
  const first = page.rows[0]?.index === index ? page.rows[0].first_frame : null;
  if (first === null) return false;
  await goToDecode(client, store, session, first);
  return true;
}

/** Dernière demande d'ouverture d'un événement, par magasin : une réponse dépassée est ignorée. */
const lastShown = new WeakMap<StoreApi<AppState>, number>();

/**
 * Ouvre Segments › Événements sur l'événement `seq` : la liste est par temps, son rang y est
 * demandé au moteur (`at_seq`). Une demande suivie d'une autre avant sa réponse est sans effet ;
 * un événement absent de la liste n'ouvre rien. Rejette l'échec de la lecture.
 */
export async function showEvent(
  client: EngineClient,
  store: StoreApi<AppState>,
  session: SessionId,
  seq: number,
): Promise<void> {
  const ticket = (lastShown.get(store) ?? 0) + 1;
  lastShown.set(store, ticket);
  const page = await client.query("events", { session, from: 1, count: 1, order: "time", at_seq: seq });
  if (lastShown.get(store) !== ticket || page.from === undefined) return;
  store.getState().showSegments("events", page.from - 1);
}

/**
 * Amène l'image courante sur celle de l'événement `seq` : la sienne, sinon la 1re de son segment
 * (événement de manifeste) ; rend faux sans image. Rejette l'échec d'une lecture.
 */
export async function goToEvent(
  client: EngineClient,
  store: StoreApi<AppState>,
  session: SessionId,
  seq: number,
): Promise<boolean> {
  const page = await client.query("events", { session, from: seq, count: 1 });
  const e = page.rows[0];
  if (e === undefined || e.seq !== seq) return false;
  if (e.frame !== null) {
    await goToDecode(client, store, session, e.frame);
    return true;
  }
  return e.segment === null ? false : goToSegment(client, store, session, e.segment);
}
