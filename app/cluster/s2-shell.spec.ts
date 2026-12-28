// UI improvements, sections 2–4: the application's header, the user menu, and the footer.
import { expect, test } from "@playwright/test";
import { password, project, shot, signIn, token } from "./session";

const H = { authorization: `Bearer ${token}`, "x-kodehub-project": project };

test("the logo and the name lead to all projects, where nothing belongs to one project", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("tab-map").click();
  await expect(page.getByTestId("mission-banner")).toBeVisible();
  await page.getByTestId("brand").click();
  await expect(page.getByTestId("projects-screen")).toBeVisible();
  await expect(page.getByTestId("project-switch")).toHaveValue("__all");
  // nothing project-specific: no philosophy, figures, tabs, environment, releases or history
  await expect(page.getByTestId("mission-banner")).toHaveCount(0);
  await expect(page.locator("[data-testid^=tab-]:not([data-testid=tab-admin]):not([data-testid=tab-story])")).toHaveCount(0);
  await expect(page.getByTestId("tab-admin")).toBeVisible(); // what belongs to no single project (D-187)
  await expect(page.getByTestId("env-select")).toHaveCount(0);
  await expect(page.getByTestId("open-releases")).toHaveCount(0);
  await expect(page.getByTestId("backend-status")).toHaveCount(0);
  await expect(page.getByTestId("time-slider")).toHaveCount(0);
  await expect(page.getByTestId("toggle-terminal")).toBeVisible();
  // it stays on All projects (it used to jump back to the first project)
  await page.waitForTimeout(1500);
  await expect(page.getByTestId("project-switch")).toHaveValue("__all");
  await shot(page, "s2-all-projects.png");
  // choosing a project from the list opens it and the switch follows
  await page.getByTestId(`project-${project}`).click();
  await expect(page.getByTestId("project-switch")).toHaveValue(project);
});

test("live status sits at the upper left with the application's name; the account at the far right", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  const live = await page.getByTestId("live").boundingBox();
  const brand = await page.getByTestId("brand").boundingBox();
  const me = await page.getByTestId("me").boundingBox();
  expect(live!.x).toBeLessThan(400);
  expect(live!.x).toBeGreaterThan(brand!.x + brand!.width - 1);
  expect(me!.x + me!.width).toBeGreaterThan(1500);
  // the account is in the application's header, not the project's
  await expect(page.getByTestId("app-header").getByTestId("me")).toBeVisible();
  await expect(page.getByTestId("topnav").getByTestId("me")).toHaveCount(0);
  await expect(page.getByTestId("app-header").getByTestId("mission-banner")).toHaveCount(0);
  await shot(page, "s2-headers.png");
});

test("the user menu: settings, security, and sign out last", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByTestId("sign-out")).toHaveCount(0); // no standalone button
  await page.getByTestId("me").click();
  const items = await page.getByTestId("user-menu").getByRole("menuitem").allTextContents();
  expect(items).toEqual(["Settings", "Security", "Sign out"]);
  await shot(page, "s2-user-menu.png");
});

test("settings: display name, tutorial mode and the hover-help delay are kept on the account", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("me").click();
  await page.getByTestId("menu-settings").click();
  const dlg = page.getByTestId("settings-dialog");
  await expect(dlg).toBeVisible();
  await dlg.getByTestId("me-display-name").fill("UI test renamed");
  await dlg.getByTestId("me-display-name-save").click();
  await expect(page.getByTestId("me")).toContainText("UI test renamed");
  await dlg.getByTestId("tutorial-mode").check();
  await expect(page.locator("body.tutorial")).toHaveCount(1);
  // tutorial mode makes the delay a quarter of a second; pick half a second on the slider
  await dlg.getByTestId("hover-delay").fill("2");
  await expect(dlg).toContainText("Hover help delay: 0.5s");
  await shot(page, "s2-settings.png");
  await expect.poll(async () => (await (await page.request.get("/api/me", { headers: H })).json()).ui.hover_help_delay.value).toBe(500);
  await page.reload();
  await expect(page.locator("body.tutorial")).toHaveCount(1);
  await expect(page.getByTestId("me")).toContainText("UI test renamed");
  // put everything back
  for (const property of ["tutorial_mode", "hover_help_delay"]) {
    await page.request.put("/api/global/inherited", { headers: H, data: { id: "users/uitest", property } });
  }
  await page.request.patch("/api/me", { headers: H, data: { display_name: "UI test" } });
});

test("security: a wrong current password is refused; a change works and is put back", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("me").click();
  await page.getByTestId("menu-security").click();
  const dlg = page.getByTestId("security-dialog");
  await dlg.getByTestId("pw-current").fill("not-the-password");
  await dlg.getByTestId("pw-new").fill("another-password-1");
  await dlg.getByTestId("pw-again").fill("another-password-1");
  await dlg.getByTestId("pw-save").click();
  await expect(dlg.getByTestId("pw-error")).toContainText("current password is wrong");
  await shot(page, "s2-security.png");
  await dlg.getByTestId("pw-current").fill(password);
  await dlg.getByTestId("pw-save").click();
  await expect(dlg).toHaveCount(0);
  // this session still works; put the password back
  const back = await page.request.post("/api/me/password", { headers: H, data: { current: "another-password-1", new: password } });
  expect(back.ok(), await back.text()).toBeTruthy();
});
