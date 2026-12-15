// Rendu WebGL simulé pour les tests qui affichent l'écran principal entier : jsdom n'a pas de
// canvas, et `getContext` y écrit « Not implemented » sur la console d'erreur. Remplace
// `video/gl` seul (les autres `console.error` restent visibles) :
//
//   vi.mock("../../video/gl", () => import("../../test/fakeGl"));
//
// Les vues vidéo et vignettes ont leurs propres tests de rendu (rendu injecté, `video/gl.test.ts`).
import type { ContextEvents, FrameRenderer, SharedRenderer } from "../video/gl";

export type { ContextEvents, FrameRenderer, SharedRenderer };

/** Rendu qui ne dessine rien. */
export function createGlRenderer(): FrameRenderer {
  return { draw: () => undefined, dispose: () => undefined };
}

/** Rendu partagé des vignettes : rien n'est recopié (vignette laissée en chargement). */
export function createSharedRenderer(): SharedRenderer {
  return { drawInto: () => false, dispose: () => undefined };
}
