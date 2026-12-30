// Chemin d'une copie (M8g, COPY.PATH.01) : la fin du nom du dossier (date, « -2 ») n'est jamais dans la
// partie qui se coupe, et un chemin coupé se lit au clavier. La mise en page réelle :
// `tests/bridge/download.spec.ts`.
import { fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { renderWithApp } from "../../test/render";
import { CopyPath } from "./CopyPath";

const NAME = `${"h".repeat(60)}-2026-12-30-2`;
const PATH = `/home/demo/copies/${NAME}`;

afterEach(() => vi.restoreAllMocks());

/** Largeurs simulées : le contenu de chaque élément demande `need` px, chacun en a 100. */
function widths(need: number): void {
  vi.spyOn(Element.prototype, "scrollWidth", "get").mockReturnValue(need);
  vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(100);
}

describe("path of a copy", () => {
  test("the end of a long folder name is kept out of what is cut", () => {
    covers("COPY.PATH.01");
    renderWithApp(<CopyPath path={PATH} />);
    const path = screen.getByTestId("copy-path");
    expect(path.textContent).toBe(PATH);
    const cuttable = [...path.querySelectorAll(".copy-path-cut")].map((e) => e.textContent);
    expect(cuttable).toEqual(["/home/demo/copies", `/${"h".repeat(59)}`]);
  });

  test("a cut path is reached with the keyboard and says itself in full", () => {
    covers("COPY.PATH.01");
    widths(300);
    renderWithApp(<CopyPath path={PATH} />);
    const path = screen.getByTestId("copy-path");
    expect(path).toHaveAttribute("tabindex", "0");
    fireEvent.focus(path);
    expect(screen.getByRole("tooltip")).toHaveTextContent(PATH);
  });

  test("a path shown in full is not a stop", () => {
    widths(100);
    renderWithApp(<CopyPath path={PATH} />);
    expect(screen.getByTestId("copy-path")).not.toHaveAttribute("tabindex");
  });
});
