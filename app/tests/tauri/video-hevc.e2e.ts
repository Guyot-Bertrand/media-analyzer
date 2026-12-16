// Vue Vidéo dans la fenêtre en HEVC (`hevc_720p_main10` : Main 10, 1280×720, 250 images, GOP 50
// avec B-frames) : l'image affichée est l'image demandée, vérifiée sur les pixels du canvas (numéro
// incrusté) après 5 sauts répartis, 20 pas avant et 20 pas arrière. Parcours H.264 : `video.e2e.ts`.
import { covers } from "../../src/test/covers";
import { goTo, guardConsole, session, steps, waitFrame, waitOpened } from "./harness";

/** Sauts répartis ; le dernier laisse 20 pas avant puis 20 pas arrière dans le fichier. */
const JUMPS = [143, 27, 249, 88, 201];

describe("video hevc", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("video-hevc.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
    await waitFrame(0);
  });

  it("five hevc jumps across the file show each frame on the canvas", async () => {
    covers("NAV.ORACLE.01");
    for (const to of JUMPS) await goTo(to);
  });

  it("twenty hevc steps forward then backward show each frame on the canvas", async () => {
    covers("NAV.ORACLE.01");
    const from = JUMPS[JUMPS.length - 1] ?? 0;
    await steps("ArrowRight", from, 20);
    await steps("ArrowLeft", from + 20, 20);
  });
});
