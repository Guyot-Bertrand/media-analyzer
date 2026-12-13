// Champ « Aller à » (Thumbnails.dc.html, NAV.GOTO.01) : index de présentation, validé par Entrée.
// Le moteur dit si l'image existe (`goto_frame`) ; une valeur non numérique, au-delà de la dernière
// image ou pas encore indexée est refusée avec un message, l'image courante ne change pas. Hors
// saisie, le champ montre l'image courante ; Échap rend cette valeur.
import type { SessionId } from "@contract";
import { useEffect, useRef, useState, type JSX, type KeyboardEvent, type RefObject } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { formatInt } from "../../i18n/format";
import { useClient } from "../../store/context";
import { useFailureText } from "../EmptyState/EmptyState";
import { Tooltip } from "../Tooltip/Tooltip";
import { parseGoto } from "./goto";

export function GotoField({
  inputRef,
  session,
  video,
  presIdx,
  onGo,
  onNotice,
}: {
  inputRef: RefObject<HTMLInputElement | null>;
  session: SessionId | null;
  video: number | null;
  presIdx: number | null;
  /** Image trouvée : la rendre courante. */
  onGo: (presIdx: number) => void;
  /** Message du refus (`null` : effacé). */
  onNotice: (text: string | null) => void;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const client = useClient();
  const failureText = useFailureText();
  const [draft, setDraft] = useState<string | null>(null);
  const shown = draft ?? (presIdx === null ? "" : String(presIdx));

  // Session et flux courants, relus à l'arrivée de la réponse de `goto_frame`.
  const live = useRef({ session, video });
  useEffect(() => {
    live.current = { session, video };
  }, [session, video]);

  const submit = (raw: string): void => {
    if (session === null || video === null) return;
    const parsed = parseGoto(raw);
    if (!parsed.ok) {
      onNotice(t("goto-not-a-number", { value: raw.trim() }));
      return;
    }
    const n = formatInt(parsed.presIdx, locale === "en" ? "en" : "fr");
    const asked = { session, video };
    // Réponse arrivée après un changement de session ou de flux : elle ne vaut plus rien.
    const stale = (): boolean => live.current.session !== asked.session || live.current.video !== asked.video;
    client.answer("goto_frame", { session, video, pres_idx: parsed.presIdx }).then(
      (g) => {
        if (stale()) return;
        if (g.target.type === "frame") {
          setDraft(null);
          onNotice(null);
          onGo(g.target.pres_idx);
        } else {
          onNotice(t(g.target.type === "none" ? "goto-beyond-end" : "goto-not-indexed", { n }));
        }
      },
      (e: unknown) => {
        if (stale()) return;
        const f = e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
        onNotice(failureText(f).message);
      },
    );
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>): void => {
    if (e.key === "Enter") {
      e.preventDefault();
      submit(e.currentTarget.value);
    } else if (e.key === "Escape") {
      e.preventDefault();
      setDraft(null);
      onNotice(null);
    }
  };

  return (
    <label className="goto">
      <span>{t("goto")}</span>
      <Tooltip content={t("goto-tip")} shortcut="Ctrl+G">
        <input
          ref={inputRef}
          type="text"
          inputMode="numeric"
          className="goto-input mono"
          data-testid="goto-input"
          aria-label={t("goto-aria")}
          value={shown}
          aria-disabled={session === null || video === null || undefined}
          readOnly={session === null || video === null}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={onKeyDown}
          onBlur={() => setDraft(null)}
        />
      </Tooltip>
    </label>
  );
}
