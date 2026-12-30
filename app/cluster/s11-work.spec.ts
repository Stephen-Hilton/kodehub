// UI improvements, sections 11 and 13: the Work queue, and the agents' settings.
import { expect, test, type Locator, type Page } from "@playwright/test";
import { shot, signIn, token } from "./session";

test.beforeEach(async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.evaluate(() => localStorage.setItem("kodehub.screen", "work"));
  await page.reload();
  await expect(page.getByTestId("work-screen")).toBeVisible();
});

/** No label sits on its control: each field's label ends above the control below it. */
async function fieldsClear(box: Locator) {
  const fields = box.locator(".cfg-field");
  const n = await fields.count();
  expect(n).toBeGreaterThan(2);
  for (let i = 0; i < n; i++) {
    const f = fields.nth(i);
    const label = await f.locator(".cfg-label").first().boundingBox();
    const ctl = await f.locator("input, select").first().boundingBox();
    if (!label || !ctl) continue;
    expect(ctl.y, `field ${i}`).toBeGreaterThanOrEqual(label.y + label.height - 1);
  }
}

const hover = async (page: Page, l: Locator) => { await l.hover(); await page.waitForTimeout(2300); };

test("the tab, its heading and the page title say Work queue; the empty state explains itself", async ({ page }) => {
  // a queue nothing has ever been in: the shared test project keeps settled overlaps of other tests
  const headers = { authorization: `Bearer ${token}` };
  const made = await page.request.post("/api/projects", { headers, data: { name: `Empty queue ${Date.now()}` } });
  expect(made.ok(), await made.text()).toBe(true);
  const id = (await made.json()).id as string;
  try {
    await page.addInitScript((p) => localStorage.setItem("kodehub.project", p), id);
    await page.reload();
    await expect(page.getByTestId("work-screen")).toBeVisible();
    await expect(page.getByTestId("tab-work")).toHaveText("Work queue");
    await expect(page.getByTestId("work-screen").locator("h2")).toHaveText("Work queue");
    await expect(page).toHaveTitle(/^Work queue · Kodehub/);
    await expect(page.getByTestId("live-agents-empty")).toContainText("kodehub agent start");
    await expect(page.getByTestId("work-login")).toBeVisible();
    // each tab of the agent team says what it holds
    await expect(page.getByTestId("tab-about")).toContainText("Changes the agents propose");
    await page.getByTestId("tab-decisions").click();
    await expect(page.getByTestId("tab-about")).toContainText("Choices agents and people made");
    await shot(page, "s11-work.png");
  } finally {
    expect((await page.request.delete(`/api/projects/${id}`, { headers })).ok()).toBe(true);
  }
});

test("an agent of the team opens its settings: backend, login, model, size beside how many, the built-in prompt", async ({ page }) => {
  await page.getByTestId("agent-coder").click();
  const box = page.getByTestId("agent-lightbox");
  await expect(box.getByTestId("agent-title")).toContainText("Agent type: coding");
  await expect(box.getByTestId("agent-compute-select")).toHaveValue("");
  await expect(box.getByTestId("agent-compute-select").locator("option:checked")).toHaveText(/Automatic · now medium/);
  await expect(box.getByTestId("agent-backend").locator("option:checked")).toHaveText(/^Agent default/);
  await expect(box.getByTestId("agent-login").locator("option:checked")).toHaveText("Agent default");
  // how many and how big sit side by side
  const cap = (await box.getByTestId("agent-cap-input").boundingBox())!;
  const size = (await box.getByTestId("agent-compute-select").boundingBox())!;
  expect(Math.abs(cap.y - size.y)).toBeLessThan(40);
  await fieldsClear(box);
  await expect(box.getByTestId("agent-builtin-prompt")).toContainText("Role:");
  // a paragraph is one line, so it wraps to the box
  expect(await box.getByTestId("agent-builtin-prompt").textContent()).toMatch(/^You write and change code versions .* make their tests pass\.$/m);
  await shot(page, "s13-agent.png");
  // a model on the type, then back to the default
  await box.getByTestId("agent-model-input").fill("claude-haiku-5-5");
  await box.getByTestId("agent-model-save").click();
  await expect(box.getByTestId("agent-model-save")).toBeDisabled();
  await box.getByTestId("agent-model-input").fill("");
  await box.getByTestId("agent-model-save").click();
  await expect(box.getByTestId("agent-model-save")).toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(box).toHaveCount(0);
});

test("All agents: caps per type and one cap on all of them together", async ({ page }) => {
  await page.getByTestId("agent-all").click();
  const box = page.getByTestId("agent-lightbox");
  await expect(box.getByTestId("all-agents")).toBeVisible();
  await expect(box.getByTestId("all-cap-coding").locator("input")).toHaveValue(/\d/);
  await fieldsClear(box);
  await box.getByTestId("all-agents-hard-input").fill("5");
  await box.getByTestId("all-agents-save").click();
  await expect(box.getByTestId("all-agents-save")).toBeDisabled();
  await shot(page, "s11-all-agents.png");
  await page.keyboard.press("Escape");
  await page.getByTestId("agent-all").click();
  await expect(box.getByTestId("all-agents-hard-input")).toHaveValue("5");
  await box.getByTestId("all-agents-hard-input").fill("");
  await box.getByTestId("all-agents-save").click();
  await expect(box.getByTestId("all-agents-save")).toBeDisabled();
});

test("a named subscription is the login the Work queue shows; the Configuration graph has the same agent settings", async ({ page }) => {
  await page.getByTestId("tab-configuration").click();
  await page.getByTestId("cfg-credentials").dispatchEvent("click");
  const cred = page.getByTestId("cfg-overlay-credentials");
  await cred.locator('select[name="kh-cred-kind"]').selectOption("subscription_token");
  await cred.getByTestId("credential-name").fill("Client A");
  // not a real token: removed again below, before any agent could use it
  await cred.getByTestId("credential-secret").fill("sk-ant-oat01-not-a-real-token-for-ui-test");
  await cred.getByRole("button", { name: "Store" }).click();
  await expect(cred.getByTestId("credential-Client A")).toBeVisible();
  await page.keyboard.press("Escape");
  try {
    await page.getByTestId("tab-work").click();
    await expect(page.getByTestId("work-login")).toContainText("Client A");
    await expect(page.getByTestId("work-limit").first()).toBeVisible();
    await shot(page, "s11-login.png");
    // the agent's Login list offers it by name
    await page.getByTestId("agent-reviewer").click();
    await expect(page.getByTestId("agent-login").locator("option", { hasText: "Client A" })).toHaveCount(1);
    await page.keyboard.press("Escape");
    // Configuration: an Agents node above the agent types, the same lightbox
    await page.getByTestId("tab-configuration").click();
    await page.getByTestId("cfg-agents").dispatchEvent("click");
    await expect(page.getByTestId("all-agents")).toBeVisible();
    await page.keyboard.press("Escape");
    await page.getByTestId("cfg-agent:coding").dispatchEvent("click");
    await expect(page.getByTestId("agent-title")).toContainText("Agent type: coding");
    await hover(page, page.getByTestId("help-agent-backend"));
    await expect(page.getByTestId("help-agent-backend-text")).toBeVisible();
    await shot(page, "s13-config-agent.png");
    await page.keyboard.press("Escape");
  } finally {
    await page.getByTestId("tab-configuration").click();
    await page.getByTestId("cfg-credentials").dispatchEvent("click");
    await page.getByTestId("credential-Client A").getByRole("button", { name: "Remove" }).click();
    await expect(page.getByTestId("credential-Client A")).toHaveCount(0);
  }
});
