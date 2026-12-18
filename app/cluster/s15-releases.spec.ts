// UI improvements, section 15: the Releases tab, and a guided release with a promotion rule.
import { expect, test, type Locator, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

const auth = { authorization: `Bearer ${token}`, "x-kodehub-project": project };

async function apart(a: Locator, b: Locator) {
  const x = (await a.boundingBox())!, y = (await b.boundingBox())!;
  const overlap = x.x < y.x + y.width - 1 && y.x < x.x + x.width - 1 && x.y < y.y + y.height - 1 && y.y < x.y + x.height - 1;
  expect(overlap).toBe(false);
}

async function toReleases(page: Page) {
  await signIn(page);
  await page.goto("/");
  await page.evaluate(() => localStorage.setItem("kodehub.screen", "map"));
  await page.reload();
  await page.getByTestId("open-releases").click();
  await expect(page.getByTestId("releases-screen")).toBeVisible();
}

test("the footer's Releases button opens the Releases tab: environments, filters, every release", async ({ page }) => {
  await toReleases(page);
  await expect(page.getByTestId("tab-releases")).toHaveClass(/on/);
  await expect(page).toHaveTitle(/Releases · Kodehub/);
  for (const e of ["dev", "test", "qa", "preprod", "prod"]) await expect(page.getByTestId(`releases-env-${e}`)).toBeVisible();
  const rows = page.locator("[data-testid^=releases-row-]");
  const all = await rows.count();
  expect(all).toBeGreaterThan(0);
  await page.getByTestId("releases-filter-upcoming").click();
  await expect(rows).toHaveCount(1); // one open release at a time
  await page.getByTestId("releases-filter-frozen").click();
  expect(await rows.count()).toBe(all - 1);
  await page.getByTestId("releases-filter-all").click();
  await expect(rows).toHaveCount(all);
  await shot(page, "s15-releases.png");
});

test("a new release: the kind decides the number, a promotion rule, and the stage as a pill at the right", async ({ page }) => {
  await toReleases(page);
  const before = await (await page.request.get("/api/releases", { headers: auth })).json() as { label: string; major: number; minor: number; patch: number; state: string }[];
  const top = before.reduce((m, r) => (r.major * 1e6 + r.minor * 1e3 + r.patch > m.major * 1e6 + m.minor * 1e3 + m.patch ? r : m));
  await page.getByTestId("release-new").click();
  const box = page.getByTestId("release-create");
  await expect(box).toBeVisible();
  await expect(page.getByTestId("release-bump-major")).toContainText(`${top.major + 1}.0.0`);
  await expect(page.getByTestId("release-bump-minor")).toContainText(`${top.major}.${top.minor + 1}.0`);
  const next = `${top.major}.${top.minor}.${top.patch + 1}`;
  await page.getByTestId("release-bump-patch").click();
  await expect(page.getByTestId("release-create-label")).toHaveText(next);
  await page.getByTestId("release-create-name").fill("UI check");
  await page.getByTestId("release-create-runs").fill("2");
  await expect(page.getByTestId("release-flow")).toContainText("2 passing runs");
  await shot(page, "s15-create.png");
  await page.getByTestId("release-create-go").click();
  const lb = page.getByTestId("release-lightbox");
  await expect(lb).toBeVisible();
  await expect(lb.locator(".lb-name")).toContainText(next);
  const stage = page.getByTestId("release-stage");
  await expect(stage).toHaveText("open");
  // the pill sits at the right of the title and on nothing
  const name = lb.locator(".lb-name");
  expect((await stage.boundingBox())!.x).toBeGreaterThan((await name.boundingBox())!.x + (await name.boundingBox())!.width);
  await apart(stage, name);
  await expect(page.getByTestId("release-progress")).toContainText("of 2 passing runs");
  await expect(page.getByTestId("release-approve")).toHaveCount(0);
  await shot(page, "s15-release.png");
  // an open release is not approved before its rule is met
  const key = (await (await page.request.get("/api/releases", { headers: auth })).json() as { label: string; _key: string }[]).find((r) => r.label === next)!._key;
  const res = await page.request.post(`/api/releases/${key}/approve`, { headers: auth, data: {} });
  expect(res.status()).toBe(400);
  expect(await res.text()).toContain("not a release candidate");
  // the release before it is frozen now
  await page.keyboard.press("Escape");
  await page.getByTestId("releases-filter-upcoming").click();
  await expect(page.getByTestId(`releases-row-${next}`)).toBeVisible();
  await expect(page.getByTestId(`releases-row-${top.label}`)).toHaveCount(0);
});
