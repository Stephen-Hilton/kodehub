// Screenshots of the screens as they are, for looking at (not assertions).
import { test } from "@playwright/test";
import { shot, signIn } from "./session";

test("baseline screenshots", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.waitForTimeout(3000);
  await shot(page, "00-landing.png");
  for (const t of ["map", "requirements", "work", "configuration"]) {
    await page.getByTestId(`tab-${t}`).click();
    await page.waitForTimeout(4000);
    await shot(page, `00-${t}.png`);
  }
  await page.getByTestId("project-switch").selectOption("__all");
  await page.waitForTimeout(1500);
  await shot(page, "00-projects.png");
  await page.getByTestId("me").click();
  await shot(page, "00-account.png");
});
