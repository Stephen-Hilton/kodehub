// "What is Kodehub?" (D-189): slides, three levels of detail, a glossary; open with no project.
import { expect, test } from "@playwright/test";
import { signIn } from "./auth";
import { SLIDES } from "../src/lib/story";

test("the story is told in slides at three levels of detail, and is there before any project is", async ({ page, request }) => {
  await signIn(page, request);
  await page.setViewportSize({ width: 1400, height: 1000 });
  await page.goto("/");
  await page.getByTestId("tab-story").click();
  await expect(page).toHaveTitle(/What is Kodehub\?/);
  for (const [i, s] of SLIDES.entries()) {
    const slide = page.getByTestId(`story-${s.id}`);
    await expect(slide).toBeVisible();
    await expect(page.getByTestId("story-business")).toHaveCount(0);
    // nothing on a slide is wider than it, and no text of a drawing leaves the drawing
    expect(await slide.evaluate((e) => e.scrollWidth <= e.clientWidth + 1), s.id).toBe(true);
    const out = await slide.locator("svg text").evaluateAll((ts) => ts.filter((t) => { const a = t.getBoundingClientRect(), b = t.closest("svg")!.getBoundingClientRect(); return a.left < b.left || a.right > b.right || a.bottom > b.bottom; }).map((t) => t.textContent));
    expect(out, s.id).toEqual([]);
    await slide.screenshot({ path: `../.kode/e2e/shots/story-${i}.png` });
    if (i < SLIDES.length - 1) await page.keyboard.press("ArrowRight");
  }
  await page.getByTestId("story-go-why").click();
  await page.keyboard.press("ArrowDown"); await page.keyboard.press("ArrowDown");
  await expect(page.getByTestId("story-business")).toBeVisible();
  await expect(page.getByTestId("story-technical")).toContainText("Git sync");
  await page.getByTestId("story-glossary-toggle").click();
  await page.getByTestId("story-find").fill("hotfix");
  await expect(page.getByTestId("story-glossary").locator("dt")).toHaveText(["Hotfix"]);
  // the last tab and the level come back after a reload
  await page.reload();
  await expect(page.getByTestId("story-technical")).toBeVisible();
  await page.getByTestId("story-detail-1").click();
});
