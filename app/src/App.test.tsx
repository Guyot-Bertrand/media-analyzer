import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { App } from "./App";

test("app renders its root", () => {
  render(<App />);
  expect(screen.getByTestId("app-root")).toBeInTheDocument();
});
