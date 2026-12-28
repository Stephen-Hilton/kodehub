// Build spec Part B in the UI (plan step S1, criterion 13): the Configuration graph shows
// release nodes by label, creating a release shows the next label, a release shows whether it
// is the candidate release and its root hash, and no visible text uses the retired words.
import { expect, test, type Page } from "@playwright/test";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { sessionToken } from "./auth";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(__dirname, "../..");

// assembled so that this file itself passes scripts/check-terms.sh
const RETIRED = new RegExp(["project", "[ _-]?", "version", "|", "change", "[ _-]?", "set"].join(""), "i");

/** The releases the table lists, top to bottom: "label state". */
const listed = (page: Page) => page.locator("[data-testid^=releases-row-]").evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")!.replace("releases-row-", "")));
const stateOf = async (request: import("@playwright/test").APIRequestContext, headers: Record<string, string>) =>
  Object.fromEntries((await (await request.get("/api/releases", { headers })).json()).map((r: { label: string; state: string }) => [r.label, r.state]));
/** Open a release with the number typed in full. */
async function create(page: Page, label: string, name?: string) {
  await page.getByTestId("release-new").click();
  await page.getByTestId("release-bump-other").click();
  await page.getByTestId("release-create-other").fill(label);
  if (name) await page.getByTestId("release-create-name").fill(name);
  await page.getByTestId("release-create-go").click();
  await expect(page.locator(".toast", { hasText: `Opened release ${label}` })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator("[data-testid=release-lightbox], [data-testid=release-create]")).toHaveCount(0);
}
const open = async (page: Page, label: string) => { await page.getByTestId(`releases-row-${label}`).click(); return page.getByTestId("release-lightbox"); };

const noRetiredWords = async (page: Page, where: string) => {
  const text = await page.locator("body").innerText();
  const hit = text.match(RETIRED);
  expect(hit, `${where} shows "${hit?.[0]}"`).toBeNull();
  // tooltips and placeholders are visible text too
  const attrs = await page.evaluate(() => Array.from(document.querySelectorAll("[title], [placeholder], [aria-label]"))
    .flatMap((e) => [e.getAttribute("title"), e.getAttribute("placeholder"), e.getAttribute("aria-label")]).filter(Boolean).join("\n"));
  expect(attrs.match(RETIRED), `${where} has a tooltip or placeholder with a retired word`).toBeNull();
};

test("releases are labelled, ordered and managed on the Releases tab", async ({ page, request }) => {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  // its own project, with the seed dataset (nine tests, none run yet)
  const created = await request.post("/api/projects", { headers, data: { name: `Releases ${Date.now()}` } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const project: string = (await created.json()).id;
  headers["x-kodehub-project"] = project;
  const seeded = await request.post("/api/seed", { headers, data: { path: path.join(repo, "examples/auth-poc") } });
  expect(seeded.ok(), await seeded.text()).toBeTruthy();
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [token, project]);

  await page.goto("/");
  await expect(page.getByTestId("topnav")).toBeVisible();
  await noRetiredWords(page, "the Design graph");
  // the Configuration graph is setup only: no release is a node on it (D-187)
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  await expect(page.locator(".config-index button", { hasText: /^DEV$/ })).toHaveCount(1);
  await expect(page.locator(".config-index button", { hasText: /^0\.1\.0$/ })).toHaveCount(0);
  await noRetiredWords(page, "the Configuration graph");

  await page.getByTestId("tab-releases").click();
  await expect.poll(() => listed(page)).toEqual(["0.1.0"]);
  await noRetiredWords(page, "the Releases tab");
  // one stream: opening 0.1.1 freezes 0.1.0
  await create(page, "0.1.1", "Spring");
  await expect.poll(() => stateOf(request, headers)).toEqual({ "0.1.0": "frozen", "0.1.1": "open" });
  await expect(page.getByTestId("releases-row-0.1.1")).toContainText("Spring");
  // out of order: listed by semantic-versioning order
  await create(page, "1.2.10");
  await create(page, "1.2.9");
  await expect.poll(() => listed(page)).toEqual(["1.2.10", "1.2.9", "0.1.1", "0.1.0"]);
  // a label is used once, and must be a label: the form says so and will not send it
  await page.getByTestId("release-new").click();
  await page.getByTestId("release-bump-other").click();
  for (const [text, says] of [["1.2.9", "already used"], ["1.2.3-beta 1", "major.minor.patch"]]) {
    await page.getByTestId("release-create-other").fill(text);
    await expect(page.getByTestId("release-other-error")).toContainText(says);
    await expect(page.getByTestId("release-create-go")).toBeDisabled();
  }
  await page.keyboard.press("Escape");

  // one release: the seed's tests have not run
  const body = await open(page, "1.2.9");
  await expect(body.getByTestId("release-status")).toContainText("9 of 9 tests have not passed");
  await expect(body.getByTestId("release-status")).toContainText("not complete");
  await expect(body.getByTestId("release-root-hash")).toHaveText(/^[0-9a-f]{16}…$/);
  expect(await body.getByTestId("release-root-hash").getAttribute("title")).toMatch(/^[0-9a-f]{64}$/);
  await noRetiredWords(page, "a release overlay");
  // its document is one click away
  await body.getByTestId("release-doc").click();
  await expect(body.getByTestId("doc-html").locator("h1")).toContainText("1.2.9");
  // anyone can recompute the root hash from the release's content
  await page.getByTestId("verify-1.2.9").click();
  await expect(page.locator(".toast", { hasText: "Root hash of 1.2.9 verified" })).toBeVisible();
  // frozen by hand: edits are over, the next release opens so work carries on, a fix is a hotfix
  await page.getByTestId("freeze-1.2.9").click();
  await expect(page.getByTestId("release-stage")).toHaveText("frozen");
  await expect(page.getByTestId("freeze-1.2.9")).toHaveCount(0);
  await expect.poll(() => stateOf(request, headers)).toMatchObject({ "1.2.9": "frozen", "1.2.11": "open" });
  await page.getByTestId("hotfix-1.2.9").click();
  await expect(page.locator(".toast", { hasText: "Opened hotfix 1.2.12 from 1.2.9" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect.poll(() => listed(page)).toEqual(["1.2.12", "1.2.11", "1.2.10", "1.2.9", "0.1.1", "0.1.0"]);

  // the other screens use the same words
  for (const tab of ["requirements", "work", "map"]) {
    await page.getByTestId(`tab-${tab}`).click();
    await page.waitForTimeout(300);
    await noRetiredWords(page, `the ${tab} screen`);
  }
  // the time slider names releases by label
  await expect(page.getByTestId("time-slider")).toContainText("1.2.9");
});
