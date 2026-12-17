// UI improvements, sections 5–6: choosing a project, and the graph-first project.
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn } from "./session";

type Cy = import("cytoscape").Core;
const projectNode = `projects/${project}`;
const onMap = (page: Page, id: string) => page.evaluate((id) => {
  const c = (window as unknown as { __kodehubCy?: Cy }).__kodehubCy;
  const n = c?.getElementById(id);
  return n && n.nonempty() ? { visible: n.visible(), y: n.position("y"), level: n.data("level") } : null;
}, id);

test.beforeEach(async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await page.evaluate(() => localStorage.removeItem("kodehub.screen"));
});

test("a project opens on its Design graph, with the project node above its contexts", async ({ page }) => {
  await page.getByTestId("brand").click();
  await page.getByTestId(`project-${project}`).click();
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("doc-screen")).toHaveCount(0);
  await expect.poll(() => onMap(page, projectNode)).toMatchObject({ visible: true, level: "project" });
  const ctxY = await page.evaluate(() => {
    const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
    return Math.min(...c.nodes("node.context").map((n) => n.boundingBox({}).y1));
  });
  expect((await onMap(page, projectNode))!.y).toBeLessThan(ctxY);
  // nothing on the canvas sits under the toolbar floating over it (1.3)
  const bar = (await page.locator(".map-toolbar").boundingBox())!;
  const nodeTop = await page.evaluate(() => {
    const c = (window as unknown as { __kodehubCy: Cy }).__kodehubCy;
    return (c.container() as HTMLElement).getBoundingClientRect().top + c.nodes(":visible").renderedBoundingBox({}).y1;
  });
  expect(nodeTop).toBeGreaterThan(bar.y + bar.height);
  await shot(page, "s5-landing.png");
});

test("the project node opens the project's lightbox: philosophy, document, releases, settings", async ({ page }) => {
  await page.getByTestId("tab-map").click();
  await expect.poll(() => onMap(page, projectNode)).not.toBeNull();
  await page.evaluate((id) => (window as unknown as { __kodehubCy: Cy }).__kodehubCy.getElementById(id).emit("tap"), projectNode);
  const box = page.getByTestId("project-lightbox");
  await expect(box).toBeVisible();
  await expect(box.getByTestId("project-philosophy")).toContainText("authentication");
  await expect(box.getByTestId("project-doc")).not.toContainText("Loading");
  await expect(box.getByTestId("page-releases")).toContainText("0.1.0");
  await expect(box.locator(".lb-section h3")).toHaveText(["Philosophy", "About the project", "Releases", "Settings"]);
  await shot(page, "s5-project-lightbox.png");
  // a setting opens on its node of the Configuration graph
  await box.getByTestId("project-goto-schedules").click();
  await expect(page.getByTestId("project-lightbox")).toHaveCount(0);
  await expect(page.getByTestId("configuration-screen")).toBeVisible();
  await expect(page.getByTestId("cfg-overlay-schedules")).toBeVisible();
});

test("the project icon opens the same lightbox; its highlight is the icon alone", async ({ page }) => {
  await page.getByTestId("tab-requirements").click();
  const icon = page.getByTestId("project-home");
  const b = (await icon.boundingBox())!;
  expect(b.width).toBeLessThanOrEqual(32);
  expect(b.height).toBeLessThanOrEqual(32);
  await icon.hover();
  await expect(page.getByTestId("project-home-text").or(page.locator(".hover-help"))).toContainText("philosophy, releases");
  await shot(page, "s5-project-icon.png");
  await icon.click();
  await expect(page.getByTestId("project-lightbox")).toBeVisible();
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("project-lightbox")).toHaveCount(0);
});

test("a reload keeps the project, the screen, and All projects", async ({ page }) => {
  await page.getByTestId("tab-requirements").click();
  await page.reload();
  await expect(page.getByTestId("tab-requirements")).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("project-switch")).toHaveValue(project);
  await page.getByTestId("project-switch").selectOption("__all");
  await expect(page.getByTestId("projects-screen")).toBeVisible();
  await page.reload();
  await expect(page.getByTestId("projects-screen")).toBeVisible();
  await expect(page.getByTestId("project-switch")).toHaveValue("__all");
  // choosing the project in the switch opens it again, on its graph
  await page.getByTestId("project-switch").selectOption(project);
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
});
