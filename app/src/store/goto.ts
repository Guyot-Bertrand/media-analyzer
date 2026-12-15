// Image courante amenée à l'image `presIdx` de la piste `video` (UI.SYNC.01) : une autre piste est
// d'abord sélectionnée (son PID dans un TS). Partagé par la navigation et le rapport.
import type { AppState } from "./app";

export function goToFrame(s: AppState, presIdx: number, video: number): void {
  if (video !== s.current?.video) {
    const pid = s.session?.file?.root.type === "transport_stream" ? video : null;
    s.selectStream(pid, video);
  }
  s.setCurrent(presIdx, video);
}
