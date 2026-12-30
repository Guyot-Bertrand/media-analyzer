// Accueil sur le mock d'enregistrements (`ts_ref`) : sans session à la première relecture de l'état
// (appel `session` enregistré avant l'ouverture), ouverture par le chemin enregistré
// (`open {path: "ts_ref.ts"}`), puis fichier ajouté aux récents (taille rendue par le moteur ; le
// mock n'a pas de fichiers locaux, l'état du récent n'est pas affirmé ici). Les erreurs
// d'ouverture et le choix du format se vérifient sur le pont (`tests/bridge/open.spec.ts`). Fenêtre
// d'ouverture sur l'arborescence fixe du mock (`MOCK_TREE`) : dossier personnel, dossier `corpus`,
// ouverture d'un enregistrement par son chemin complet (UI.OPEN.01). L'accueil tient sur un écran de
// 1366 × 768 sans défiler, récents pleins compris, dans les deux langues et les deux thèmes : la
// langue enregistrée est remplacée dans la réponse `settings`, le thème suit celui du navigateur.
import { expect, test } from "@playwright/test";
import { covers } from "../../src/test/covers";

test("welcome screen opens a recorded file by path", async ({ page }) => {
  await page.goto("./?mock=ts_ref");
  const welcome = page.getByTestId("welcome");
  await expect(welcome).toBeVisible();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Ouvrir un fichier à analyser");
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "idle");
  await expect(page.getByText("Aucun fichier ouvert récemment.")).toBeVisible();
  // Pas de zone de dépôt en M6a (l'hôte ne sait pas déposer un fichier).
  await expect(page.getByText("Glissez un fichier ici")).toHaveCount(0);

  await page.getByTestId("welcome-open").click();
  const dialog = page.getByRole("dialog", { name: "Ouvrir un fichier" });
  await expect(dialog).toBeVisible();
  await expect(page.getByTestId("open-path")).toBeFocused();
  await page.getByTestId("open-path").fill("ts_ref.ts");
  await page.getByTestId("open-path").press("Enter");

  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
  await expect(page.getByTestId("session")).toHaveAttribute("data-session", "1");
  await expect(welcome).toHaveCount(0);
  await expect(page.getByTestId("shell")).toBeVisible();
  await expect(page.locator(".titlebar-file-name")).toHaveText("ts_ref.ts");

  // Rechargé : le mock repart de l'enregistrement (aucune session), le fichier est dans les récents.
  await page.reload();
  await expect(welcome).toBeVisible();
  const row = page.getByTestId("recent-row");
  await expect(row).toHaveCount(1);
  await expect(row.locator(".recent-name")).toHaveText("ts_ref.ts");
  await expect(row.getByTestId("recent-size")).toHaveText("1,42 Mo");
});

test("open window browses the mock tree from the home folder", async ({ page }) => {
  covers("UI.OPEN.01");
  await page.goto("./?mock=ts_ref");
  await expect(page.getByTestId("welcome")).toBeVisible();
  await page.getByTestId("welcome-open").click();
  const dialog = page.getByRole("dialog", { name: "Ouvrir un fichier" });
  const field = page.getByTestId("open-path");
  const entries = dialog.getByTestId("open-entry");
  // Aucun récent : le dossier personnel du mock, sans fichier non ouvrable ni caché.
  await expect(field).toHaveValue("/home/demo/");
  await expect(entries).toHaveCount(1);
  await expect(entries.first()).toHaveAttribute("data-name", "corpus");
  await entries.first().dblclick();
  await expect(field).toHaveValue("/home/demo/corpus/");
  // Tous ouvrables, MP4, fMP4, playlist HLS (revue finale de M8b) et MPD (M8d) compris.
  await expect(entries).toHaveCount(9);
  for (const name of ["fmp4_ref.mp4", "manifest.mpd", "master.m3u8", "mp4_h264_aac.mp4"]) {
    await expect(dialog.locator(`[data-testid="open-entry"][data-name="${name}"]`)).toHaveCount(1);
  }
  // Clavier : Retour arrière remonte, Entrée redescend dans le dossier quitté.
  const list = dialog.getByTestId("open-list");
  await list.focus();
  await page.keyboard.press("Backspace");
  await expect(field).toHaveValue("/home/demo/");
  await page.keyboard.press("Enter");
  await expect(field).toHaveValue("/home/demo/corpus/");
  await dialog.locator('[data-testid="open-entry"][data-name="ts_ref.ts"]').dblclick();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
  await expect(page.locator(".titlebar-file-name")).toHaveText("ts_ref.ts");
});

/** Nombre de récents gardés au plus (`MAX_RECENT`). */
const FULL_RECENTS = 10;

for (const lang of ["fr", "en"] as const) {
  for (const theme of ["dark", "light"] as const) {
    test(`welcome screen fits 1366 × 768 without scrolling, ${lang} ${theme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme });
      await page.route(/\/assets\/ts_ref-.*\.js$/, async (route) => {
        const response = await route.fetch();
        const body = (await response.text()).replace(/(language\W{1,4})fr/g, `$1${lang}`);
        await route.fulfill({ response, body });
      });
      await page.goto("./?mock=ts_ref");
      for (const count of [0, FULL_RECENTS]) {
        await page.evaluate((n) => {
          const recent = Array.from({ length: n }, (_, i) => ({
            path: `/data/captures/enregistrement_numero_${i}.ts`,
            size: 1_880_000,
            modifiedMs: 1_765_500_000_000,
            openedAt: 1_765_600_000_000 - i,
          }));
          localStorage.setItem("ma.prefs.v1", JSON.stringify({ themeFollowsSystem: true, recent }));
        }, count);
        await page.reload();
        await expect(page.locator("html")).toHaveAttribute("lang", lang);
        await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
        await expect(page.getByTestId("recent-row")).toHaveCount(count);
        await expect(page.locator(".welcome-module")).toHaveCount(4);
        await page.evaluate(() => document.fonts.ready);
        const over = await page.locator("main.welcome").evaluate((main) => {
          const box = main.getBoundingClientRect();
          return {
            down: main.scrollHeight - main.clientHeight,
            across: main.scrollWidth - main.clientWidth,
            // Rien d'autre que la liste des récents n'est coupé ni hors de la page.
            cut: [...main.querySelectorAll<HTMLElement>("h1, h2, p, button, dt, dd, .welcome-extensions, .recent-table")]
              .filter((el) => {
                const r = el.getBoundingClientRect();
                return r.bottom > box.bottom || r.right > box.right || el.scrollWidth > el.clientWidth + 1;
              })
              .map((el) => el.textContent?.slice(0, 40)),
          };
        });
        expect(over, `${count} récents`).toEqual({ down: 0, across: 0, cut: [] });
      }
      // Dix récents : la liste défile seule, et le clavier atteint le dernier.
      const list = page.getByTestId("recent-list");
      await list.focus();
      await page.keyboard.press("End");
      await expect(page.getByTestId("recent-row").last()).toBeInViewport({ ratio: 1 });
      expect(await page.locator("main.welcome").evaluate((main) => main.scrollTop)).toBe(0);
    });
  }
}
