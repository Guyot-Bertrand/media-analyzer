// Ce que la vue Manifeste garde quand elle n'est plus montée (onglet quitté, analyse en échec) ou que
// la session change (UI.DASH.MANIFEST.01, UI.MANIFEST.01). MPD : par manifeste (`manifestSession`), les
// sessions d'une analyse, d'une annulation et d'un retour partageant son texte et ses rangs. HLS : par
// session, dont dépendent la playlist montrée et ses lignes reconstituées. La place est une ligne,
// jamais des pixels : elle vaut pour une autre largeur ou une autre hauteur.
import type { SessionId } from "@contract";
import type { Computed, MpdPlace, MpdRow } from "../components/ManifestView/mpd";
import type { Failure } from "../components/EmptyState/EmptyState";

/** Segments calculés lus d'une Representation. */
export interface ComputedPages {
  value: Computed | null;
  error: Failure | null;
  /** Page demandée, pas encore reçue : la session suivante, ou la vue remontée, la redemande. */
  asked: boolean;
}

export interface MpdViewState {
  /** Manifeste (`manifestSession`). */
  owner: SessionId;
  /** La vue est à l'écran. */
  shown: boolean;
  /** Numéros des lignes repliées. */
  folded: ReadonlySet<number>;
  /** Bloc des segments calculés déroulé. */
  blockOpen: boolean;
  /** « Afficher les segments calculés ». */
  showComputed: boolean;
  active: { row: MpdRow; index: number } | null;
  /** « Afficher la suite » actionné : la première ligne de la page lue en prendra la place. */
  resume: { rep: string; index: number; from: number } | null;
  /** Pages lues, par Representation (`playlistKey`). */
  pages: ReadonlyMap<string, ComputedPages>;
  /** Dernière demande honorée (`ManifestTarget.nonce`, croissant) ; 0 : aucune. */
  served: number;
  /** Première ligne visible quand la vue a été quittée. */
  place: MpdPlace | null;
}

export interface HlsViewState {
  /** Session. */
  owner: SessionId;
  /** « Afficher les lignes reconstituées ». */
  showRecon: boolean;
  /** Playlist dont l'original est montré (`playlistKey`). */
  original: string | null;
  /** Blocs repliés d'une playlist. */
  collapsed: { key: string; blocks: ReadonlySet<number> } | null;
  /** Ligne active d'une playlist : rang affiché et nom (`rowName`). */
  active: { key: string; row: number; name: string } | null;
  served: number;
  /** Première ligne visible d'une playlist, et part cachée au-dessus (de 0 à 1). */
  place: { key: string; name: string; part: number } | null;
}

export const freshMpdView = (owner: SessionId): MpdViewState => ({
  owner,
  shown: false,
  folded: new Set(),
  blockOpen: true,
  showComputed: true,
  active: null,
  resume: null,
  pages: new Map(),
  served: 0,
  place: null,
});

export const freshHlsView = (owner: SessionId): HlsViewState => ({
  owner,
  showRecon: true,
  original: null,
  collapsed: null,
  active: null,
  served: 0,
  place: null,
});
