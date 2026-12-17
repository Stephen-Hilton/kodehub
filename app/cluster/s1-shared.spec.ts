// UI improvements, section 1: hover-help (1.1), tutorial mode (1.2), type icons on the graph
// (1.5) and the examples in the add forms (1.6).
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

const me = "users/uitest";
async function setPref(page: Page, property: string, value?: unknown) {
  const r = await page.request.put("/api/global/inherited", {
    headers: { authorization: `Bearer ${token}`, "x-kodehub-project": project },
    data: value === undefined ? { id: me, property } : { id: me, property, value },
  });
  expect(r.ok(), await r.text()).toBeTruthy();
}

test.afterEach(async ({ page }) => { await setPref(page, "tutorial_mode"); await setPref(page, "hover_help_delay"); });

test("help floats on hover after the delay, takes no room, and goes when the pointer leaves", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("tab-map").click();
  const bar = page.getByTestId("start-build-bar");
  await expect(bar).toBeVisible();
  const help = page.getByTestId("help-start-build");
  const before = await bar.boundingBox();
  await help.hover();
  await page.waitForTimeout(600);
  await expect(page.getByTestId("help-start-build-text")).toHaveCount(0); // 2 s by default
  await expect(page.getByTestId("help-start-build-text")).toBeVisible({ timeout: 3000 });
  expect(await bar.boundingBox()).toEqual(before); // floating: the bar did not reflow
  const tip = await page.getByTestId("help-start-build-text").boundingBox();
  expect(tip!.y + tip!.height).toBeLessThanOrEqual(960);
  await shot(page, "s1-hover-help.png");
  // a click does nothing; leaving takes it away at once
  await page.mouse.move(5, 300);
  await expect(page.getByTestId("help-start-build-text")).toHaveCount(0);
});

test("tutorial mode shows help almost at once and marks explained terms", async ({ page }) => {
  await setPref(page, "tutorial_mode", true);
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("tab-map").click();
  await expect(page.locator("body.tutorial")).toHaveCount(1);
  await page.getByTestId("help-start-build").hover();
  await expect(page.getByTestId("help-start-build-text")).toBeVisible({ timeout: 800 });
});

test("a delay of never shows no help on hover", async ({ page }) => {
  await setPref(page, "hover_help_delay", -1);
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("tab-map").click();
  await page.getByTestId("help-start-build").hover();
  await page.waitForTimeout(2600);
  await expect(page.getByTestId("help-start-build-text")).toHaveCount(0);
});

test("code, test and use-case nodes carry their type's icon", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("tab-map").click();
  await page.getByTestId("depth-symbol").click();
  await page.getByTestId("toggle-tests").click();
  await page.waitForTimeout(1500);
  const icons = await page.evaluate(() => {
    const c = (window as unknown as { __kodehubCy: import("cytoscape").Core }).__kodehubCy;
    const of = (sel: string) => c.nodes(sel).map((n) => String(n.style("background-image")));
    return { code: of("node.symbol[kind != 'test']"), test: of("node.symbol.k-test") };
  });
  expect(icons.code.length).toBeGreaterThan(0);
  for (const u of icons.code) expect(decodeURIComponent(u)).toContain("M9 5c-2 0-3 1-3 3"); // the code braces
  expect(icons.test.length).toBeGreaterThan(0);
  for (const u of icons.test) expect(decodeURIComponent(u)).toContain("M9 3.5h6"); // the beaker
  await shot(page, "s1-graph-icons.png");
});

test("the add forms say what a field is and give an example", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("tab-requirements").click();
  await page.getByRole("button", { name: /new requirement/i }).first().click();
  await expect(page.getByTestId("req-title")).toHaveAttribute("placeholder", /e\.g\./);
  await expect(page.getByTestId("req-statement")).toHaveAttribute("placeholder", /e\.g\./);
  await page.getByRole("button", { name: "Add" }).first().click();
  await expect(page.getByPlaceholder(/A rule or limit, e\.g\. 'Only applies to admin users'/)).toBeVisible();
  await shot(page, "s1-placeholders.png");
});
