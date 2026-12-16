import { expect, test } from "@playwright/test";

test("app loads in a browser", async ({ page }) => {
  await page.goto("./");
  await expect(page.getByTestId("app-root")).toBeVisible();
});
