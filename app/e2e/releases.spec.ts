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

/** Texts of the release nodes drawn on the Configuration graph, sorted. */
const releaseNodes = (page: Page) => page.evaluate(() => {
  const c = (window as unknown as { __kodehubConfigCy?: import("cytoscape").Core }).__kodehubConfigCy;
  return c ? c.nodes(".k-release").map((n) => String(n.data("text"))).sort() : [];
});

const openCfg = async (page: Page, label: string) => {
  await page.locator(".config-index button", { hasText: new RegExp(`^${label.replace(/[.+]/g, "\\$&")}$`) }).first().focus();
  await page.keyboard.press("Enter");
};

const noRetiredWords = async (page: Page, where: string) => {
  const text = await page.locator("body").innerText();
  const hit = text.match(RETIRED);
  expect(hit, `${where} shows "${hit?.[0]}"`).toBeNull();
  // tooltips and placeholders are visible text too
  const attrs = await page.evaluate(() => Array.from(document.querySelectorAll("[title], [placeholder], [aria-label]"))
    .flatMap((e) => [e.getAttribute("title"), e.getAttribute("placeholder"), e.getAttribute("aria-label")]).filter(Boolean).join("\n"));
  expect(attrs.match(RETIRED), `${where} has a tooltip or placeholder with a retired word`).toBeNull();
};

test("releases are labelled, ordered and shown on the Configuration graph", async ({ page, request }) => {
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
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();

  // the project's first release is a node on the graph, shown by its label
  await expect.poll(() => releaseNodes(page)).toEqual(["0.1.0\nopen · current"]);
  await expect(page.locator(".config-index button", { hasText: /^0\.1\.0$/ })).toHaveCount(1);
  await noRetiredWords(page, "the Configuration graph");

  // the Releases node: the list, and the label the next release will get
  await openCfg(page, "Releases");
  const drawer = page.getByTestId("releases-drawer");
  await expect(drawer.getByTestId("release-state-0.1.0")).toHaveText("open");
  const next = page.getByTestId("next-release-label");
  await expect(next).toHaveText("0.1.1");
  // typing numbers changes the preview: a new minor starts its patch at 0
  await page.getByTestId("release-minor").fill("3");
  await expect(next).toHaveText("0.3.0");
  await page.getByTestId("release-major").fill("2");
  await page.getByTestId("release-minor").fill("");
  await expect(next).toHaveText("2.0.0");
  await page.getByTestId("release-major").fill("");
  await expect(next).toHaveText("0.1.1");
  await noRetiredWords(page, "the Releases overlay");

  // create it with a human name: the server fills and saves 0.1.1
  await page.getByTestId("release-name").fill("Spring");
  await page.getByTestId("cut-release").click();
  await expect(page.locator(".toast", { hasText: "Opened release 0.1.1" })).toBeVisible();
  await expect(drawer.getByTestId("release-state-0.1.1")).toHaveText("open");
  await expect(drawer.getByTestId("release-name-0.1.1")).toHaveText("Spring");
  await expect(next).toHaveText("0.1.2");
  // one stream: opening 0.1.1 froze 0.1.0, so there is one open release
  await expect(drawer.getByTestId("release-state-0.1.0")).toHaveText("frozen");
  await expect.poll(() => releaseNodes(page)).toEqual(["0.1.0\nfrozen", "0.1.1\nSpring · open · current"]);

  // explicit numbers, out of order: 1.2.10 then 1.2.9 — listed by semantic-versioning order
  for (const patch of ["10", "9"]) {
    await page.getByTestId("release-major").fill("1");
    await page.getByTestId("release-minor").fill("2");
    await page.getByTestId("release-patch").fill(patch);
    await expect(next).toHaveText(`1.2.${patch}`);
    await page.getByTestId("cut-release").click();
    await expect(drawer.getByTestId(`release-state-1.2.${patch}`)).toHaveText("open");
  }
  await expect(drawer.locator('[data-testid^="release-state-"]', { hasText: /^open$/ })).toHaveCount(1);
  const listed = await drawer.locator('[data-testid^="release-state-"]').evaluateAll((els) => els.map((e) => e.getAttribute("data-testid")!.replace("release-state-", "")));
  expect(listed).toEqual(["1.2.10", "1.2.9", "0.1.1", "0.1.0"]);
  // a label is used once: the form says so and will not send it
  await page.getByTestId("release-major").fill("1");
  await page.getByTestId("release-minor").fill("2");
  await page.getByTestId("release-patch").fill("9");
  await expect(page.getByTestId("cut-release")).toBeDisabled();
  await expect(drawer).toContainText("already used");
  await page.getByTestId("release-patch").fill("");
  await expect(next).toHaveText("1.2.11");
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await releaseNodes(page)).map((t) => t.split("\n")[0]))
    .toEqual(["0.1.0", "0.1.1", "1.2.10", "1.2.9"]);

  // one release: the seed's tests have not run, so the current open release is the candidate
  await openCfg(page, "1.2.9");
  const body = page.getByTestId("release-1.2.9");
  await expect(page.getByTestId("release-candidate-1.2.9")).toHaveText("candidate");
  await expect(body.getByTestId("release-status")).toContainText("9 of 9 tests have not passed");
  await expect(body.getByTestId("release-status")).toContainText("not complete");
  await expect(body.getByTestId("release-root-hash")).toHaveText(/^[0-9a-f]{16}…$/);
  expect(await body.getByTestId("release-root-hash").getAttribute("title")).toMatch(/^[0-9a-f]{64}$/);
  await noRetiredWords(page, "a release overlay");
  // anyone can recompute the root hash from the release's content
  await page.getByTestId("verify-1.2.9").click();
  await expect(page.locator(".toast", { hasText: "Root hash of 1.2.9 verified" })).toBeVisible();
  // frozen by hand: the state changes, edits are over, a hotfix is the next patch on its line
  await page.getByTestId("freeze-1.2.9").click();
  await expect(page.getByTestId("release-state-1.2.9")).toHaveText("frozen");
  await expect(page.getByTestId("release-candidate-1.2.9")).toHaveCount(0);
  // freezing the current release opened the next one (1.2.11) so work carries on
  await expect.poll(async () => (await releaseNodes(page)).map((t) => t.split("\n")[0]))
    .toEqual(["0.1.0", "0.1.1", "1.2.10", "1.2.11", "1.2.9"]);
  await page.getByTestId("hotfix-1.2.9").click();
  await expect(page.locator(".toast", { hasText: "Opened hotfix 1.2.12 from 1.2.9" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await releaseNodes(page)).map((t) => t.split("\n")[0]))
    .toEqual(["0.1.0", "0.1.1", "1.2.10", "1.2.11", "1.2.12", "1.2.9"]);
  const frozenNode = await page.evaluate(() => {
    const c = (window as unknown as { __kodehubConfigCy: import("cytoscape").Core }).__kodehubConfigCy;
    return c.nodes(".k-release.frozen").map((n) => String(n.data("text")).split("\n")[0]);
  });
  // every release behind the head of the stream is frozen; the head (1.2.11) and the hotfix are open
  expect([...frozenNode].sort()).toEqual(["0.1.0", "0.1.1", "1.2.10", "1.2.9"]);

  // the other screens use the same words
  for (const tab of ["requirements", "work", "map"]) {
    await page.getByTestId(`tab-${tab}`).click();
    await page.waitForTimeout(300);
    await noRetiredWords(page, `the ${tab} screen`);
  }
  // the time slider names releases by label
  await expect(page.getByTestId("time-slider")).toContainText("1.2.9");
});
