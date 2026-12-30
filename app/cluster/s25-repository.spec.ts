// New project → From a Git repository (D-191), on the deployed hub: a container of the cluster
// reads a real, public repository.
import { expect, test } from "@playwright/test";
import { shot, signIn, token } from "./session";

test("a public repository on GitHub becomes a project", async ({ page }) => {
  test.setTimeout(300_000);
  const auth = { authorization: `Bearer ${token}` };
  const name = `Import check ${Date.now()}`;
  const made = async () => ((await (await page.request.get("/api/projects", { headers: auth })).json()) as { id: string; name: string }[]).find((p) => p.name === name)?.id;
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("project-switch").selectOption("__all");
  await page.getByTestId("new-project").click();
  await page.getByTestId("new-from-git").click();
  await page.getByTestId("repo-url").fill("github.com/Stephen-Hilton/etchy");
  await page.getByTestId("repo-read").click();
  const review = page.getByTestId("repo-review");
  await expect(review).toBeVisible({ timeout: 180_000 });
  await expect(review.getByTestId("repo-component-engine")).toBeVisible();
  await shot(page, "s25-review.png");
  await review.getByTestId("repo-name").fill(name);
  try {
    await page.getByTestId("repo-create").click();
    // the form closes once the project is complete, and the page opens it
    await expect(review).toHaveCount(0, { timeout: 120_000 });
    const id = (await made())!;
    expect(id).toBeTruthy();
    // signIn puts the test project back at every load: this one, from here on
    await page.addInitScript((p) => localStorage.setItem("kodehub.project", p), id);
    await page.goto("/");
    await expect(page.getByTestId("project-switch").locator("option:checked")).toHaveText(name);
    const map = JSON.stringify(await (await page.request.get("/api/map", { headers: { ...auth, "x-kodehub-project": id } })).json());
    for (const n of ["engine", "catalog", "ptable"]) expect(map).toContain(`"${n}"`);
    expect(map).not.toContain("unmapped imported code");
    await page.waitForTimeout(2500);
    await shot(page, "s25-design.png");
  } finally {
    const id = await made();
    if (id) await page.request.delete(`/api/projects/${id}`, { headers: auth });
  }
});
