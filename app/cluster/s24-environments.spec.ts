// UI improvements, section 20: groups of environments, with scripts run by the hub's own cluster.
import { expect, test } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

const auth = { authorization: `Bearer ${token}`, "x-kodehub-project": project };
type J = Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any

test("a group of environments: one deployment goes to each in turn, by a script in a throwaway container", async ({ page }) => {
  test.setTimeout(420_000);
  const url = `/api/scopes/project:${project}/settings/environments`;
  const get = async (u: string) => (await page.request.get(u, { headers: auth })).json();
  await signIn(page);
  await page.goto("/");
  const was = (await get(`/api/scopes/project:${project}/settings`)).resolved.environments as J;
  const own = was.source === `project:${project}`;
  // as the hub reads the list now, so an older one keeps its promotions
  const now = ((await get("/api/environments")) as J[]).map((e) => e.setup);
  const extra = [
    { name: "s24 rings", group: true, scripts: { deploy: 'echo "kodehub: place=$KODEHUB_ENVIRONMENT $KODEHUB_PART/$KODEHUB_PARTS"' } },
    { name: "s24 one", in: "s24 rings" }, { name: "s24 two", in: "s24 rings" },
  ];
  try {
    const put = await page.request.put(url, { headers: auth, data: { value: [...now, ...extra] } });
    expect(put.ok(), await put.text()).toBe(true);
    await page.reload();
    await page.getByTestId("tab-releases").click();
    await expect(page.getByTestId("releases-env-s24 rings").getByTestId("releases-env-s24 two")).toBeVisible();
    // it starts nowhere else, so the open release can go there and stays open
    const releases = (await get("/api/releases")) as J[];
    const release = releases.find((r) => r.state === "open") ?? releases[0];
    const r = await page.request.post("/api/deployments", { headers: auth, data: { release: release._id, environment: "s24 rings", reason: "promote" }, timeout: 360_000 });
    expect(r.ok(), await r.text()).toBe(true);
    await page.getByTestId("releases-env-open-s24 rings").click();
    const box = page.getByTestId("env-lightbox");
    await expect(box.getByTestId("deployment-s24 rings").first()).toHaveAttribute("data-state", "succeeded", { timeout: 60_000 });
    await box.getByTestId("deployment-s24 rings").first().getByRole("button").first().click();
    await box.getByTestId("deployment-s24 two").getByRole("button").first().click();
    await expect(box.getByTestId("deployment-s24 two").getByTestId("deployment-values")).toContainText("s24 two 2/2");
    await shot(page, "s24-rings.png");
    await page.keyboard.press("Escape");
    await page.getByTestId("tab-configuration").click();
    await expect(page.getByTestId("cfg-env:s24 one")).toBeAttached();
    await page.waitForTimeout(800);
    await shot(page, "s24-graph.png");
  } finally {
    if (own) await page.request.put(url, { headers: auth, data: { value: was.value } });
    else await page.request.delete(url, { headers: auth });
  }
});
