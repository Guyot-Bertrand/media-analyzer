// Transport du pont : WebSocket et fetch simulés (aucun pont, aucun délai réel).
import { act, render, screen } from "@testing-library/react";
import { createElement, type ReactElement } from "react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { UpdateBanner } from "../components/UpdateBanner/UpdateBanner";
import { I18nProvider } from "../i18n/I18nProvider";
import { createAppStore } from "../store/app";
import { AppProvider, useHostInfoLoader } from "../store/context";
import { memoryPrefs } from "../store/prefs";
import { syntheticSettings } from "../test/fixtures/syntheticEngine";
import { BridgeTransport, bridgeBase, bridgeHost, connectBridge, readToken } from "./bridge";
import { EngineClient } from "./client";
import { EngineFailure, TransportFailure } from "./errors";
import type { Host } from "./types";

// Base des appels : origine du pont et préfixe `/media-analyzer/` (voir `bridgeBase`).
const BASE = new URL("http://127.0.0.1:4321/media-analyzer/");
const TOKEN = "abc123";

/** WebSocket simulé : le test ouvre, ferme et fait parler le pont. */
class FakeSocket extends EventTarget {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  static all: FakeSocket[] = [];
  /** Numéro de la prochaine connexion acceptée (identifiant `c<n>` du salut). */
  static nextConn = 1;
  readyState = FakeSocket.CONNECTING;
  readonly sent: unknown[] = [];

  constructor(
    readonly url: string,
    readonly protocols?: string | string[],
  ) {
    super();
    FakeSocket.all.push(this);
  }

  static last(): FakeSocket {
    const s = FakeSocket.all.at(-1);
    if (s === undefined) throw new Error("aucun WebSocket ouvert");
    return s;
  }

  send(data: string): void {
    this.sent.push(JSON.parse(data));
  }

  close(): void {
    this.drop();
  }

  /** Le pont accepte la connexion et la salue (identifiant `c<n>`) ; rend l'identifiant. */
  accept(): string {
    this.readyState = FakeSocket.OPEN;
    this.dispatchEvent(new Event("open"));
    const conn = `c${FakeSocket.nextConn++}`;
    this.reply({ hello: { conn } });
    return conn;
  }

  /** Reconnexion refusée : connexion remplacée par une prise de main, fermée 4001 sans salut. */
  refuse(): void {
    this.readyState = FakeSocket.OPEN;
    this.dispatchEvent(new Event("open"));
    this.takeOver();
  }

  /** Échec de connexion ou fermeture par le pont (pont absent, panique d'un appel, file pleine). */
  drop(): void {
    if (this.readyState === FakeSocket.CLOSED) return;
    const wasOpen = this.readyState === FakeSocket.OPEN;
    this.readyState = FakeSocket.CLOSED;
    if (!wasOpen) this.dispatchEvent(new Event("error"));
    this.dispatchEvent(new CloseEvent("close", { code: 1006 }));
  }

  /** Un autre onglet a pris la main : le pont ferme avec 4001 `taken-over`. */
  takeOver(): void {
    this.readyState = FakeSocket.CLOSED;
    this.dispatchEvent(new CloseEvent("close", { code: 4001, reason: "taken-over", wasClean: true }));
  }

  reply(msg: unknown): void {
    this.dispatchEvent(new MessageEvent("message", { data: JSON.stringify(msg) }));
  }
}

const WS = FakeSocket as unknown as typeof WebSocket;

afterEach(() => {
  FakeSocket.all = [];
  FakeSocket.nextConn = 1;
  vi.useRealTimers();
});

/** Laisse passer les microtâches en attente. */
async function flush(): Promise<void> {
  for (let i = 0; i < 10; i++) await Promise.resolve();
}

async function connected(): Promise<BridgeTransport> {
  const pending = BridgeTransport.connect({ base: BASE, token: TOKEN, WebSocketImpl: WS });
  await flush();
  FakeSocket.last().accept();
  return pending;
}

test("bridge call matches replies by id", async () => {
  const t = await connected();
  const ws = FakeSocket.last();
  // Jeton en sous-protocole, jamais dans l'URL (revue finale C-m8).
  expect(ws.url).toBe("ws://127.0.0.1:4321/media-analyzer/ws");
  expect(ws.protocols).toEqual(["ma-bridge", `ma-token.${TOKEN}`]);
  const a = t.call("settings", {});
  const b = t.call("session", {});
  const [first, second] = ws.sent as { id: number; method: string; request: unknown }[];
  expect(first?.method).toBe("settings");
  expect(second).toMatchObject({ method: "session", request: {} });
  expect(first?.id).not.toBe(second?.id);
  // Réponses dans le désordre : l'id les relie.
  ws.reply({ id: second?.id, ok: { session: null, state: "idle" } });
  ws.reply({ id: first?.id, ok: { version: 1 } });
  await expect(a).resolves.toEqual({ version: 1 });
  await expect(b).resolves.toEqual({ session: null, state: "idle" });
});

test("bridge maps error and bridge_error replies", async () => {
  const t = await connected();
  const ws = FakeSocket.last();
  const a = t.call("session", {});
  const b = t.call("settings", {});
  const [first, second] = ws.sent as { id: number }[];
  ws.reply({ id: first?.id, error: { type: "no_session" } });
  ws.reply({ id: second?.id, bridge_error: { kind: "unknown_method", detail: "méthode inconnue" } });
  const ea: unknown = await a.catch((e: unknown) => e);
  expect(ea).toBeInstanceOf(EngineFailure);
  expect((ea as EngineFailure).error).toEqual({ type: "no_session" });
  const eb: unknown = await b.catch((e: unknown) => e);
  expect(eb).toBeInstanceOf(TransportFailure);
  expect((eb as TransportFailure).kind).toBe("unknown_method");
});

test("bridge events reach the event listeners", async () => {
  const t = await connected();
  const seen: unknown[] = [];
  t.onEvent((e) => seen.push(e));
  FakeSocket.last().reply({ event: { type: "resync" } });
  expect(seen).toEqual([{ type: "resync" }]);
});

test("bridge disconnect rejects pending calls", async () => {
  const t = await connected();
  const states: boolean[] = [];
  t.onConnection((up) => states.push(up));
  const a = t.call("settings", {});
  const b = t.call("session", {});
  FakeSocket.last().drop();
  for (const p of [a, b]) {
    const e: unknown = await p.catch((x: unknown) => x);
    expect(e).toBeInstanceOf(TransportFailure);
    expect((e as TransportFailure).kind).toBe("disconnected");
  }
  expect(states).toEqual([true, false]);
  // Pendant la coupure, un appel est rejeté aussitôt.
  await expect(t.call("settings", {})).rejects.toMatchObject({ kind: "disconnected" });
});

test("bridge closing the connection lets reconnect publish a snapshot", async () => {
  const t = await connected();
  const client = new EngineClient(t);
  const snapshots: unknown[] = [];
  client.onSnapshot((s) => snapshots.push(s));
  const states: boolean[] = [];
  t.onConnection((up) => states.push(up));
  const pending = client.call("settings", {});
  // Le pont ferme la connexion (appel qui panique, file sortante pleine).
  FakeSocket.last().drop();
  await expect(pending).rejects.toMatchObject({ kind: "disconnected" });
  const reopened = t.reconnect();
  await flush();
  const ws = FakeSocket.last();
  expect(FakeSocket.all).toHaveLength(2);
  // Tentative en cours : un second appel la partage.
  expect(t.reconnect()).toBe(reopened);
  ws.accept();
  await expect(reopened).resolves.toBe(true);
  await expect(t.reconnect()).resolves.toBe(true);
  expect(FakeSocket.all).toHaveLength(2);
  expect(states).toEqual([true, false, true]);
  // Le client relit l'état : session, puis journal (pas de tâches sans session).
  await flush();
  const [session] = ws.sent as { id: number; method: string }[];
  expect(session?.method).toBe("session");
  ws.reply({ id: session?.id, ok: { session: null, state: "idle" } });
  await flush();
  const lifecycle = (ws.sent as { id: number; method: string }[]).find(
    (m) => m.method === "lifecycle",
  );
  expect(lifecycle).toBeDefined();
  ws.reply({ id: lifecycle?.id, ok: { entries: [] } });
  await flush();
  expect(snapshots).toHaveLength(1);
  client.dispose();
  t.dispose();
});

test("bridge connect retries while the bridge is not reachable yet", async () => {
  vi.useFakeTimers();
  const pending = BridgeTransport.connect({ base: BASE, token: TOKEN, WebSocketImpl: WS });
  await flush();
  // Pont pas encore à l'écoute : le navigateur ne voit qu'un échec de connexion, puis sa fermeture.
  FakeSocket.last().drop();
  await vi.runOnlyPendingTimersAsync();
  expect(FakeSocket.all).toHaveLength(2);
  FakeSocket.last().drop();
  await vi.runOnlyPendingTimersAsync();
  expect(FakeSocket.all).toHaveLength(3);
  FakeSocket.last().accept();
  const t = await pending;
  const states: boolean[] = [];
  t.onConnection((up) => states.push(up));
  expect(states).toEqual([true]);
  t.dispose();
});

test("bridge connect gives up after a bounded number of attempts", async () => {
  vi.useFakeTimers();
  const outcome = BridgeTransport.connect({ base: BASE, token: TOKEN, WebSocketImpl: WS }).catch(
    (e: unknown) => e,
  );
  // Attente doublée à chaque échec, plafonnée à 2 s ; 8 essais.
  const waits = [100, 200, 400, 800, 1600, 2000, 2000];
  for (const wait of waits) {
    const before = FakeSocket.all.length;
    await flush();
    FakeSocket.last().drop();
    await flush();
    await vi.advanceTimersByTimeAsync(wait - 1);
    expect(FakeSocket.all).toHaveLength(before);
    await vi.advanceTimersByTimeAsync(1);
    expect(FakeSocket.all).toHaveLength(before + 1);
  }
  FakeSocket.last().drop();
  const e = await outcome;
  expect(e).toBeInstanceOf(TransportFailure);
  expect((e as TransportFailure).kind).toBe("disconnected");
  expect(FakeSocket.all).toHaveLength(8);
  expect(vi.getTimerCount()).toBe(0);
});

test("bridge ignores messages that are not objects", async () => {
  const errors = vi.spyOn(console, "error").mockImplementation(() => undefined);
  const t = await connected();
  const ws = FakeSocket.last();
  const seen: unknown[] = [];
  t.onEvent((e) => seen.push(e));
  const a = t.call("settings", {});
  for (const junk of [null, 42, "x", [1], { id: "1" }]) ws.reply(junk);
  const [first] = ws.sent as { id: number }[];
  // Réponse portant un id, sans ok, error ni bridge_error : rejet propre.
  ws.reply({ id: first?.id });
  await expect(a).rejects.toMatchObject({ kind: "bad_request" });
  expect(seen).toEqual([]);
  expect(errors).toHaveBeenCalled();
  errors.mockRestore();
});

test("bridge reconnects when the page comes back online or visible", async () => {
  const t = await connected();
  const win = new EventTarget() as unknown as Window;
  const doc = Object.assign(new EventTarget(), { visibilityState: "hidden" }) as unknown as Document;
  t.watchWake(win, doc);
  FakeSocket.last().drop();
  // Page cachée : pas de tentative.
  doc.dispatchEvent(new Event("visibilitychange"));
  expect(FakeSocket.all).toHaveLength(1);
  (doc as unknown as { visibilityState: string }).visibilityState = "visible";
  doc.dispatchEvent(new Event("visibilitychange"));
  expect(FakeSocket.all).toHaveLength(2);
  // Tentative en cours : `online` n'en ouvre pas une seconde.
  win.dispatchEvent(new Event("online"));
  expect(FakeSocket.all).toHaveLength(2);
  FakeSocket.last().accept();
  await flush();
  FakeSocket.last().drop();
  win.dispatchEvent(new Event("online"));
  expect(FakeSocket.all).toHaveLength(3);
  FakeSocket.last().accept();
  // Après dispose, les auditeurs sont retirés.
  t.dispose();
  win.dispatchEvent(new Event("online"));
  doc.dispatchEvent(new Event("visibilitychange"));
  expect(FakeSocket.all).toHaveLength(3);
});

test("bridge reconnects by itself after a loss, waiting longer after each failed round", async () => {
  vi.useFakeTimers();
  const t = await connected();
  t.autoReconnect();
  const states: boolean[] = [];
  t.onConnection((up) => states.push(up));
  // Pont redémarré : connexion perdue, première série après 100 ms.
  FakeSocket.last().drop();
  await vi.advanceTimersByTimeAsync(99);
  expect(FakeSocket.all).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(1);
  expect(FakeSocket.all).toHaveLength(2);
  // La série échoue (8 essais refusés) ; la suivante attend 200 ms de plus.
  for (let i = 0; i < 8; i++) {
    FakeSocket.last().drop();
    await vi.runOnlyPendingTimersAsync();
  }
  const afterFirstRound = FakeSocket.all.length;
  expect(afterFirstRound).toBe(10);
  FakeSocket.last().accept();
  await flush();
  expect(states).toEqual([true, false, true]);
  // Connexion rouverte : l'attente revient au minimum.
  FakeSocket.last().drop();
  await vi.advanceTimersByTimeAsync(100);
  expect(FakeSocket.all).toHaveLength(afterFirstRound + 1);
  t.dispose();
  expect(vi.getTimerCount()).toBe(0);
});

test("bridge taken over by another tab never reconnects on its own", async () => {
  vi.useFakeTimers();
  const t = await connected();
  t.autoReconnect();
  const win = new EventTarget() as unknown as Window;
  const doc = Object.assign(new EventTarget(), { visibilityState: "visible" }) as unknown as Document;
  t.watchWake(win, doc);
  const states: [boolean, string | undefined][] = [];
  t.onConnection((up, reason) => states.push([up, reason]));
  const a = t.call("settings", {});
  FakeSocket.last().takeOver();
  await expect(a).rejects.toMatchObject({ kind: "disconnected" });
  expect(states).toEqual([
    [true, undefined],
    [false, "taken-over"],
  ]);
  // Ni délai, ni retour de la page, ni `online` : aucune tentative.
  await vi.advanceTimersByTimeAsync(60_000);
  doc.dispatchEvent(new Event("visibilitychange"));
  win.dispatchEvent(new Event("online"));
  await flush();
  expect(FakeSocket.all).toHaveLength(1);
  expect(vi.getTimerCount()).toBe(0);
  // Un auditeur tardif apprend la raison.
  const late: [boolean, string | undefined][] = [];
  t.onConnection((up, reason) => late.push([up, reason]));
  expect(late).toEqual([[false, "taken-over"]]);
  // « Reprendre ici » : reconnexion demandée sans identifiant précédent, la main revient à cet
  // onglet.
  const back = t.reconnect();
  expect(FakeSocket.all).toHaveLength(2);
  expect(FakeSocket.last().protocols).toEqual(["ma-bridge", `ma-token.${TOKEN}`]);
  FakeSocket.last().accept();
  await expect(back).resolves.toBe(true);
  expect(states.at(-1)).toEqual([true, undefined]);
  // Reprise faite : une perte ordinaire se retente seule de nouveau.
  FakeSocket.last().drop();
  await vi.advanceTimersByTimeAsync(100);
  expect(FakeSocket.all).toHaveLength(3);
  t.dispose();
});

test("bridge automatic reconnection presents the previous connection and stops when refused", async () => {
  vi.useFakeTimers();
  const t = await connected();
  t.autoReconnect();
  const win = new EventTarget() as unknown as Window;
  const doc = Object.assign(new EventTarget(), { visibilityState: "visible" }) as unknown as Document;
  t.watchWake(win, doc);
  const states: [boolean, string | undefined][] = [];
  t.onConnection((up, reason) => states.push([up, reason]));
  // Perte ordinaire (trame 4001 perdue, pont redémarré…) : la reconnexion automatique présente
  // l'identifiant de la connexion précédente.
  FakeSocket.last().drop();
  await vi.advanceTimersByTimeAsync(100);
  expect(FakeSocket.all).toHaveLength(2);
  expect(FakeSocket.last().protocols).toEqual(["ma-bridge", `ma-token.${TOKEN}`, "ma-prev.c1"]);
  // Acceptée : nouvel identifiant, présenté à la reconnexion suivante (ici par `online`).
  FakeSocket.last().accept();
  await flush();
  FakeSocket.last().drop();
  win.dispatchEvent(new Event("online"));
  expect(FakeSocket.all).toHaveLength(3);
  expect(FakeSocket.last().protocols).toContain("ma-prev.c2");
  // Refusée : un autre onglet a remplacé la connexion c2. L'onglet le dit et ne retente plus.
  FakeSocket.last().refuse();
  await flush();
  expect(states).toEqual([
    [true, undefined],
    [false, undefined],
    [true, undefined],
    [false, undefined],
    [false, "taken-over"],
  ]);
  await vi.advanceTimersByTimeAsync(60_000);
  doc.dispatchEvent(new Event("visibilitychange"));
  win.dispatchEvent(new Event("online"));
  await flush();
  expect(FakeSocket.all).toHaveLength(3);
  expect(vi.getTimerCount()).toBe(0);
  // « Reprendre ici » : sans identifiant précédent, la connexion prend la main.
  const back = t.reconnect();
  expect(FakeSocket.all).toHaveLength(4);
  expect(FakeSocket.last().protocols).toEqual(["ma-bridge", `ma-token.${TOKEN}`]);
  FakeSocket.last().accept();
  await expect(back).resolves.toBe(true);
  expect(states.at(-1)).toEqual([true, undefined]);
  t.dispose();
});

test("bridge failed take-back resumes automatic retries without the previous connection", async () => {
  vi.useFakeTimers();
  const t = await connected();
  t.autoReconnect();
  FakeSocket.last().takeOver();
  await flush();
  // « Reprendre ici » pendant que le pont est absent : les 8 essais échouent.
  const back = t.reconnect();
  for (let i = 0; i < 7; i++) {
    FakeSocket.last().drop();
    await vi.runOnlyPendingTimersAsync();
  }
  FakeSocket.last().drop();
  await expect(back).resolves.toBe(false);
  const tried = FakeSocket.all.length;
  // Les reconnexions automatiques reprennent, sans identifiant précédent (prise de main voulue).
  await vi.advanceTimersByTimeAsync(100);
  expect(FakeSocket.all).toHaveLength(tried + 1);
  expect(FakeSocket.last().protocols).toEqual(["ma-bridge", `ma-token.${TOKEN}`]);
  FakeSocket.last().accept();
  await flush();
  const states: boolean[] = [];
  t.onConnection((up) => states.push(up));
  expect(states).toEqual([true]);
  t.dispose();
});

test("bridge is not connected before the bridge greeting", async () => {
  const pending = BridgeTransport.connect({ base: BASE, token: TOKEN, WebSocketImpl: WS });
  await flush();
  const ws = FakeSocket.last();
  ws.readyState = FakeSocket.OPEN;
  ws.dispatchEvent(new Event("open"));
  let settled = false;
  void pending.then(() => (settled = true));
  await flush();
  expect(settled).toBe(false);
  ws.reply({ hello: { conn: "x-9" } });
  const t = await pending;
  const states: boolean[] = [];
  t.onConnection((up) => states.push(up));
  expect(states).toEqual([true]);
  t.dispose();
});

test("bridge host refuses relative paths without asking the bridge", async () => {
  const fetchImpl = vi.fn() as unknown as typeof fetch;
  const host = bridgeHost(BASE, TOKEN, fetchImpl);
  await expect(host.stat("a.ts")).resolves.toBeNull();
  await expect(host.complete("a")).resolves.toEqual([]);
  expect(fetchImpl).not.toHaveBeenCalled();
});

test("bridge bytes map network errors and unreadable bodies", async () => {
  const answers: (() => Promise<Response>)[] = [
    () => Promise.reject(new TypeError("Failed to fetch")),
    () => Promise.resolve(new Response("pas du JSON", { status: 400, statusText: "Bad Request" })),
    () => Promise.resolve(new Response(null, { status: 400, statusText: "Bad Request" })),
    () => Promise.resolve(new Response("<html>", { status: 409, statusText: "Conflict" })),
    () => Promise.resolve(new Response("null", { status: 409, statusText: "Conflict" })),
  ];
  const fetchImpl = vi.fn(() => {
    const next = answers.shift();
    if (next === undefined) throw new Error("réponse simulée absente");
    return next();
  }) as unknown as typeof fetch;
  const pending = BridgeTransport.connect({ base: BASE, token: TOKEN, WebSocketImpl: WS, fetchImpl });
  await flush();
  FakeSocket.last().accept();
  const t = await pending;
  const req = { session: 1, ticket: 1 };
  await expect(t.bytes("frame_pixels", req)).rejects.toMatchObject({ kind: "disconnected" });
  for (const status of ["400 Bad Request", "400 Bad Request", "409 Conflict", "409 Conflict"]) {
    const e: unknown = await t.bytes("frame_pixels", req).catch((x: unknown) => x);
    expect(e).toBeInstanceOf(TransportFailure);
    expect(e).toMatchObject({ kind: "http", detail: status });
  }
});

test("bridge bytes sends the token header and maps 204 to null", async () => {
  const requests: { url: string; token: string | null }[] = [];
  const answers = [
    new Response(new Uint8Array([1, 2, 3]), { status: 200 }),
    new Response(null, { status: 204 }),
    new Response(JSON.stringify({ type: "session_closed", session: 2 }), { status: 409 }),
    new Response(JSON.stringify({ kind: "bad_request", detail: "requête illisible" }), {
      status: 400,
    }),
  ];
  const fetchImpl = vi.fn((input: string, init?: RequestInit) => {
    requests.push({ url: input, token: new Headers(init?.headers).get("x-ma-token") });
    const next = answers.shift();
    if (next === undefined) throw new Error("réponse simulée absente");
    return Promise.resolve(next);
  }) as unknown as typeof fetch;
  const t = await (async () => {
    const pending = BridgeTransport.connect({
      base: BASE,
      token: TOKEN,
      WebSocketImpl: WS,
      fetchImpl,
    });
    await flush();
    FakeSocket.last().accept();
    return pending;
  })();
  const bytes = await t.bytes("frame_pixels", { session: 2, ticket: 7 });
  expect(bytes === null ? null : [...new Uint8Array(bytes)]).toEqual([1, 2, 3]);
  await expect(
    t.bytes("syntax_bytes", { session: 2, video: 0, decode_idx: 5 }),
  ).resolves.toBeNull();
  const closed: unknown = await t
    .bytes("frame_pixels", { session: 2, ticket: 8 })
    .catch((e: unknown) => e);
  expect(closed).toBeInstanceOf(EngineFailure);
  expect((closed as EngineFailure).error).toEqual({ type: "session_closed", session: 2 });
  await expect(
    t.bytes("syntax_bytes", { session: 2, video: 0, decode_idx: 9 }),
  ).rejects.toMatchObject({ kind: "bad_request" });
  expect(requests).toEqual([
    { url: "http://127.0.0.1:4321/media-analyzer/bytes/frame_pixels/2/7", token: TOKEN },
    { url: "http://127.0.0.1:4321/media-analyzer/bytes/syntax_bytes/2/0/5", token: TOKEN },
    { url: "http://127.0.0.1:4321/media-analyzer/bytes/frame_pixels/2/8", token: TOKEN },
    { url: "http://127.0.0.1:4321/media-analyzer/bytes/syntax_bytes/2/0/9", token: TOKEN },
  ]);
});

test("bridge host reads stat and completion with the token", async () => {
  const urls: string[] = [];
  const answers = [
    new Response(JSON.stringify({ is_file: true, size: 42, modified_ms: 1000 }), { status: 200 }),
    new Response(null, { status: 404 }),
    new Response(JSON.stringify({ entries: [{ name: "a.ts", is_dir: false }] }), { status: 200 }),
  ];
  const fetchImpl = vi.fn((input: string, init?: RequestInit) => {
    urls.push(input);
    expect(new Headers(init?.headers).get("x-ma-token")).toBe(TOKEN);
    const next = answers.shift();
    if (next === undefined) throw new Error("réponse simulée absente");
    return Promise.resolve(next);
  }) as unknown as typeof fetch;
  const host = bridgeHost(BASE, TOKEN, fetchImpl);
  expect(host.kind).toBe("bridge");
  expect(host.canDropFiles).toBe(false);
  await expect(host.stat("/x/a b.ts")).resolves.toEqual({
    isFile: true,
    size: 42,
    modifiedMs: 1000,
  });
  await expect(host.stat("/absent")).resolves.toBeNull();
  await expect(host.complete("/x/a")).resolves.toEqual([{ name: "a.ts", isDir: false }]);
  expect(urls).toEqual([
    "http://127.0.0.1:4321/media-analyzer/host/stat?path=%2Fx%2Fa+b.ts",
    "http://127.0.0.1:4321/media-analyzer/host/stat?path=%2Fabsent",
    "http://127.0.0.1:4321/media-analyzer/host/complete?prefix=%2Fx%2Fa",
  ]);
});

test("bridge base is the origin and the build base, whatever the page path", () => {
  for (const href of [
    "http://127.0.0.1:4321/media-analyzer/",
    "http://127.0.0.1:4321/media-analyzer/?token=ab#x",
    "http://127.0.0.1:4321/media-analyzer/index.html",
  ]) {
    expect(bridgeBase(href, "/media-analyzer/").href).toBe("http://127.0.0.1:4321/media-analyzer/");
  }
  // Serveur Vite de `ui serve --dev` : même préfixe sur son origine.
  expect(bridgeBase("http://127.0.0.1:5173/media-analyzer/?token=ab", "/media-analyzer/").href).toBe(
    "http://127.0.0.1:5173/media-analyzer/",
  );
});

test("token is moved from the url to session storage", () => {
  const store = new Map<string, string>();
  const storage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  } as unknown as Storage;
  const replaced: string[] = [];
  const hist = {
    state: null,
    replaceState: (_s: unknown, _t: string, url: string) => void replaced.push(url),
  } as unknown as History;
  const loc = {
    pathname: "/media-analyzer/",
    search: `?token=${TOKEN}&mock=ts_ref`,
    hash: "#x",
  } as unknown as Location;
  expect(readToken(loc, hist, storage)).toBe(TOKEN);
  expect(replaced).toEqual(["/media-analyzer/?mock=ts_ref#x"]);
  // Rechargement : l'URL n'a plus de jeton, la session de l'onglet le garde.
  const reloaded = { pathname: "/", search: "", hash: "" } as unknown as Location;
  expect(readToken(reloaded, hist, storage)).toBe(TOKEN);
  expect(replaced).toHaveLength(1);
  const empty = new Map<string, string>();
  const fresh = {
    getItem: (k: string) => empty.get(k) ?? null,
    setItem: () => undefined,
  } as unknown as Storage;
  expect(readToken(reloaded, hist, fresh)).toBeNull();
});

describe("bridge host list and home", () => {
  const json = (body: unknown, status = 200): Response =>
    new Response(JSON.stringify(body), {
      status,
      headers: { "content-type": "application/json" },
    });

  test("list translates fields and sends the token", async () => {
    const fetchImpl = vi.fn(() =>
      Promise.resolve(
        json({
          entries: [
            { name: "a.ts", is_dir: false, size: 5, modified_ms: 7 },
            { name: "d", is_dir: true, size: null, modified_ms: null },
          ],
          truncated: true,
        }),
      ),
    );
    const host = bridgeHost(BASE, TOKEN, fetchImpl);
    await expect(host.list("/home/x")).resolves.toEqual({
      ok: true,
      listing: {
        entries: [
          { name: "a.ts", isDir: false, size: 5, modifiedMs: 7 },
          { name: "d", isDir: true, size: null, modifiedMs: null },
        ],
        truncated: true,
      },
    });
    const calls = fetchImpl.mock.calls as unknown as [string, RequestInit][];
    const [url, init] = calls[0] ?? ["", {}];
    expect(new URL(url).pathname).toBe("/media-analyzer/host/list");
    expect(new URL(url).searchParams.get("dir")).toBe("/home/x");
    expect(init.headers).toMatchObject({ "x-ma-token": TOKEN });
  });

  test("list maps 404 and 403, and raises transport failures", async () => {
    const answer = (res: Response): Host =>
      bridgeHost(BASE, TOKEN, () => Promise.resolve(res));
    await expect(answer(json({ kind: "missing" }, 404)).list("/a")).resolves.toEqual({
      ok: false,
      reason: "missing",
    });
    await expect(answer(json({ kind: "denied" }, 403)).list("/a")).resolves.toEqual({
      ok: false,
      reason: "denied",
    });
    await expect(answer(new Response("oops", { status: 500 })).list("/a")).rejects.toBeInstanceOf(TransportFailure);
    await expect(answer(new Response("{}", { status: 400 })).list("/a")).rejects.toBeInstanceOf(TransportFailure);
  });

  test("home returns the path, or null on 404", async () => {
    const answer = (res: Response): Host =>
      bridgeHost(BASE, TOKEN, () => Promise.resolve(res));
    await expect(answer(json({ path: "/home/x" })).home()).resolves.toBe("/home/x");
    await expect(answer(new Response("", { status: 404 })).home()).resolves.toBeNull();
    await expect(answer(new Response("", { status: 500 })).home()).rejects.toBeInstanceOf(TransportFailure);
  });
});

describe("bridge without a token (installed app, token disabled)", () => {
  const json = (body: unknown, status = 200): Response =>
    new Response(JSON.stringify(body), {
      status,
      headers: { "content-type": "application/json" },
    });
  type Call = [string, RequestInit | undefined];

  test("info is read without a token when none is known, with it otherwise", async () => {
    const fetchImpl = vi.fn<typeof fetch>(() =>
      Promise.resolve(json({ version: "0.6.0", mode: "foreground", token: false })),
    );
    await expect(bridgeHost(BASE, null, fetchImpl).info()).resolves.toEqual({
      version: "0.6.0",
      mode: "foreground",
      token: false,
    });
    await bridgeHost(BASE, TOKEN, fetchImpl).info();
    const [bare, withToken] = fetchImpl.mock.calls as unknown as Call[];
    expect(bare?.[0]).toBe("http://127.0.0.1:4321/media-analyzer/host/info");
    expect(bare?.[1]?.headers).not.toHaveProperty("x-ma-token");
    expect(withToken?.[1]?.headers).toMatchObject({ "x-ma-token": TOKEN });
    // Corps illisible ou mode inconnu : échec du transport.
    const answer = (body: unknown): Promise<unknown> =>
      bridgeHost(BASE, null, () => Promise.resolve(json(body))).info();
    await expect(answer({ version: "1", mode: "other", token: false })).rejects.toBeInstanceOf(TransportFailure);
    await expect(answer({ mode: "dev", token: false })).rejects.toBeInstanceOf(TransportFailure);
    await expect(
      bridgeHost(BASE, null, () => Promise.resolve(new Response("", { status: 401 }))).info(),
    ).rejects.toBeInstanceOf(TransportFailure);
  });

  test("quit posts to host/quit; a refusal rejects", async () => {
    const fetchImpl = vi.fn<typeof fetch>(() =>
      Promise.resolve(new Response(null, { status: 202 })),
    );
    await expect(bridgeHost(BASE, null, fetchImpl).quit()).resolves.toBeUndefined();
    const [[url, init]] = fetchImpl.mock.calls as unknown as [Call];
    expect(url).toBe("http://127.0.0.1:4321/media-analyzer/host/quit");
    expect(init?.method).toBe("POST");
    expect(init?.headers).not.toHaveProperty("x-ma-token");
    await bridgeHost(BASE, TOKEN, fetchImpl).quit();
    expect((fetchImpl.mock.calls as unknown as Call[])[1]?.[1]?.headers).toMatchObject({ "x-ma-token": TOKEN });
    const refused = bridgeHost(BASE, null, () => Promise.resolve(json({ kind: "not_foreground" }, 403)));
    await expect(refused.quit()).rejects.toBeInstanceOf(TransportFailure);
  });

  test("transport offers only ma-bridge and sends no token header", async () => {
    const fetchImpl = vi.fn<typeof fetch>(() => Promise.resolve(new Response(null, { status: 204 })));
    const pending = BridgeTransport.connect({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl });
    await flush();
    FakeSocket.last().accept();
    const t = await pending;
    expect(FakeSocket.last().protocols).toEqual(["ma-bridge"]);
    await expect(t.bytes("frame_pixels", { session: 1, ticket: 2 })).resolves.toBeNull();
    const [[, init]] = fetchImpl.mock.calls as unknown as [Call];
    expect(init?.headers ?? {}).not.toHaveProperty("x-ma-token");
    // Reconnexion automatique : identifiant précédent, toujours sans jeton.
    vi.useFakeTimers();
    t.autoReconnect();
    FakeSocket.last().drop();
    await vi.advanceTimersByTimeAsync(100);
    expect(FakeSocket.last().protocols).toEqual(["ma-bridge", "ma-prev.c1"]);
    t.dispose();
  });

  test("connectBridge reads info first and uses the token only when the bridge wants one", async () => {
    const infoFetch = (token: boolean) =>
      vi.fn<typeof fetch>(() =>
        Promise.resolve(json({ version: "0.6.0", mode: "foreground", token })),
      );
    // Aucun jeton connu, aucun exigé : connexion sans jeton.
    let fetchImpl = infoFetch(false);
    let pending = connectBridge({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl });
    await flush();
    FakeSocket.last().accept();
    let b = await pending;
    expect(b.info).toEqual({ version: "0.6.0", mode: "foreground", token: false });
    expect(FakeSocket.last().protocols).toEqual(["ma-bridge"]);
    b.transport.dispose();
    // Jeton connu (favori d'avant), plus exigé : il n'est plus envoyé.
    fetchImpl = infoFetch(false);
    pending = connectBridge({ base: BASE, token: TOKEN, WebSocketImpl: WS, fetchImpl });
    await flush();
    FakeSocket.last().accept();
    b = await pending;
    expect(FakeSocket.last().protocols).toEqual(["ma-bridge"]);
    await b.host.home().catch(() => null);
    const calls = fetchImpl.mock.calls as unknown as Call[];
    expect(calls[0]?.[1]?.headers).toMatchObject({ "x-ma-token": TOKEN });
    expect(calls[1]?.[1]?.headers).not.toHaveProperty("x-ma-token");
    b.transport.dispose();
    // Jeton exigé et connu : envoyé partout.
    fetchImpl = infoFetch(true);
    pending = connectBridge({ base: BASE, token: TOKEN, WebSocketImpl: WS, fetchImpl });
    await flush();
    FakeSocket.last().accept();
    b = await pending;
    expect(FakeSocket.last().protocols).toEqual(["ma-bridge", `ma-token.${TOKEN}`]);
    b.transport.dispose();
    // Jeton exigé mais inconnu : aucune connexion tentée ; échec `token`, qui dit où trouver l'URL.
    const opened = FakeSocket.all.length;
    const missing = connectBridge({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl: infoFetch(true) });
    await expect(missing).rejects.toMatchObject({ kind: "token" });
    await expect(missing).rejects.toMatchObject({
      detail: expect.stringContaining("media-analyzer url --with-token") as unknown,
    });
    expect(FakeSocket.all).toHaveLength(opened);
  });
});

describe("bridge review round (security S1, minors M3, M5, M6)", () => {
  const json = (body: unknown, status = 200): Response =>
    new Response(JSON.stringify(body), {
      status,
      headers: { "content-type": "application/json" },
    });
  type Call = [string, RequestInit | undefined];
  const INFO = { version: "0.6.0", mode: "foreground", token: false };

  test("every bridge request carries x-ma-client, with or without a token", async () => {
    const fetchImpl = vi.fn<typeof fetch>(() => Promise.resolve(json(INFO)));
    for (const token of [null, TOKEN]) {
      const host = bridgeHost(BASE, token, fetchImpl);
      await host.info();
      await host.stat("/x").catch(() => null);
      await host.home().catch(() => null);
      await host.quit().catch(() => null);
    }
    const pending = BridgeTransport.connect({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl });
    await flush();
    FakeSocket.last().accept();
    const t = await pending;
    await t.bytes("frame_pixels", { session: 1, ticket: 2 }).catch(() => null);
    t.dispose();
    const calls = fetchImpl.mock.calls as unknown as Call[];
    expect(calls).toHaveLength(9);
    for (const [url, init] of calls) expect(init?.headers, url).toMatchObject({ "x-ma-client": "1" });
  });

  test("an http failure keeps its status", async () => {
    const host = bridgeHost(BASE, null, () => Promise.resolve(new Response("", { status: 401 })));
    await expect(host.info()).rejects.toMatchObject({ kind: "http", status: 401 });
    // Jeton refusé à la connexion : `token`, sans WebSocket.
    await expect(
      connectBridge({ base: BASE, token: TOKEN, WebSocketImpl: WS, fetchImpl: () => Promise.resolve(new Response("", { status: 401 })) }),
    ).rejects.toMatchObject({ kind: "token", status: 401 });
    expect(FakeSocket.all).toHaveLength(0);
  });

  test("the info read by connectBridge is not fetched again", async () => {
    const fetchImpl = vi.fn<typeof fetch>(() => Promise.resolve(json(INFO)));
    const pending = connectBridge({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl });
    await flush();
    FakeSocket.last().accept();
    const b = await pending;
    await expect(b.host.info()).resolves.toEqual(INFO);
    expect(fetchImpl).toHaveBeenCalledTimes(1);
    b.transport.dispose();
  });

  test("connectBridge retries info while the bridge is not reachable yet, then gives up", async () => {
    vi.useFakeTimers();
    let failures = 2;
    const fetchImpl = vi.fn<typeof fetch>(() =>
      failures-- > 0 ? Promise.reject(new TypeError("connection refused")) : Promise.resolve(json(INFO)),
    );
    const pending = connectBridge({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl });
    await vi.advanceTimersByTimeAsync(100 + 200);
    expect(fetchImpl).toHaveBeenCalledTimes(3);
    FakeSocket.last().accept();
    await expect(pending).resolves.toMatchObject({ info: INFO });
    // Pont jamais joignable : 8 tentatives (même calendrier que le WebSocket), puis `disconnected`.
    const down = vi.fn<typeof fetch>(() => Promise.reject(new TypeError("connection refused")));
    const failed = connectBridge({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl: down });
    const settled = expect(failed).rejects.toMatchObject({ kind: "disconnected" });
    await vi.advanceTimersByTimeAsync(10_000);
    await settled;
    expect(down).toHaveBeenCalledTimes(8);
    // Une réponse HTTP (même un refus) n'est pas réessayée.
    const refusing = vi.fn<typeof fetch>(() => Promise.resolve(new Response("", { status: 500 })));
    await expect(connectBridge({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl: refusing })).rejects.toBeInstanceOf(
      TransportFailure,
    );
    expect(refusing).toHaveBeenCalledTimes(1);
  });
});

/**
 * Report des paquets 0.6 : `host/info` n'était lu qu'une fois par onglet ; un pont relancé dans une
 * autre version (mise à jour du paquet) n'était pas vu tant que l'onglet restait ouvert. Il est relu
 * à chaque connexion rétablie après une perte, et le bandeau de mise à jour paraît.
 */
test("host_info_is_reread_after_reconnect", async () => {
  let version = __APP_VERSION__;
  const fetchImpl = vi.fn<typeof fetch>(() =>
    Promise.resolve(
      new Response(JSON.stringify({ version, mode: "foreground", token: false }), {
        headers: { "content-type": "application/json" },
      }),
    ),
  );
  /** Le pont répond à chaque appel du client (relecture de l'état à la connexion). */
  const serve = (ws: FakeSocket): void => {
    ws.send = (data: string): void => {
      const m = JSON.parse(data) as { id: number; method: string };
      const answers: Record<string, unknown> = {
        session: { session: null, state: "idle", file: null, error: null, suggested: null },
        lifecycle: { messages: [] },
        settings: syntheticSettings(),
      };
      queueMicrotask(() => ws.reply({ id: m.id, ok: answers[m.method] ?? null }));
    };
  };
  const pending = connectBridge({ base: BASE, token: null, WebSocketImpl: WS, fetchImpl });
  await flush();
  serve(FakeSocket.last());
  FakeSocket.last().accept();
  const b = await pending;
  const client = new EngineClient(b.transport);
  const store = createAppStore(client, memoryPrefs());
  function Loaded(): ReactElement | null {
    useHostInfoLoader();
    return createElement(UpdateBanner);
  }
  const view = render(
    createElement(I18nProvider, {
      locale: "fr",
      children: createElement(AppProvider, { client, host: b.host, store, children: createElement(Loaded) }),
    }),
  );
  await act(flush);
  // Même version : aucun bandeau ; le lancement lu par `connectBridge` n'est pas redemandé.
  expect(store.getState().hostInfo).toEqual({ version: __APP_VERSION__, mode: "foreground", token: false });
  expect(screen.queryByTestId("update-banner")).toBeNull();
  expect(fetchImpl).toHaveBeenCalledTimes(1);

  // Le pont est relancé, mis à jour : la connexion tombe, puis revient.
  version = "99.0.0";
  act(() => FakeSocket.last().drop());
  expect(store.getState().connection).toBe("down");
  let back: Promise<boolean> | undefined;
  act(() => {
    back = store.getState().reconnect();
  });
  await act(flush);
  serve(FakeSocket.last());
  act(() => {
    FakeSocket.last().accept();
  });
  await act(async () => {
    await expect(back).resolves.toBe(true);
    await flush();
  });
  expect(fetchImpl).toHaveBeenCalledTimes(2);
  expect(store.getState().hostInfo?.version).toBe("99.0.0");
  expect((await screen.findByTestId("update-banner")).dataset["mode"]).toBe("foreground");

  view.unmount();
  store.dispose();
  client.dispose();
  b.transport.dispose();
});
