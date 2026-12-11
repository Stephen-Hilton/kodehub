// Build spec A10 in the UI (plan step S2, criterion 11; N-22): the ontology view shows each of
// the six hubs as two things, the plural hub node and the singular type of its members, joined
// by has_member marked 1:M, and it reads them from the ontology stored in the graph.
import { expect, test } from "@playwright/test";
import { sessionToken } from "./auth";

const PAIRS: [hub: string, member: string, collection: string][] = [
  ["orgs", "org", "orgs"],
  ["users", "user", "users"],
  ["remote_agents", "remote_agent", "remote_agents"],
  ["projects", "project", "projects"],
  ["work_queue", "work_item", "work_items"],
  ["audit_logs", "audit_log", "audit_log"],
];

test("the ontology view draws each hub as a plural hub and a singular member type", async ({ page, request }) => {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `Ontology ${Date.now()}` } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const project: string = (await created.json()).id;
  await page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [token, project]);

  // what the API says the six pairs are: the view must show exactly these
  const api = await (await request.get("/api/ontology", { headers })).json();
  expect(api.hubs.map((h: { hub: string; member_type: string }) => [h.hub, h.member_type]).sort())
    .toEqual(PAIRS.map(([h, m]) => [h, m]).sort());

  await page.goto("/");
  await expect(page.getByTestId("topnav")).toBeVisible();
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("configuration-screen")).toBeVisible();
  // the existing Configuration graph is still drawn
  await expect(page.getByTestId("config-graph").locator("canvas").first()).toBeVisible();

  await page.getByTestId("open-ontology").click();
  const view = page.getByTestId("ontology-view");
  await expect(view).toBeVisible();
  await expect(view.getByTestId("onto-cluster")).toHaveText("cluster");
  await expect(view.locator("[data-testid^='onto-hubrow-']")).toHaveCount(6);

  for (const [hub, member, collection] of PAIRS) {
    const row = view.getByTestId(`onto-hubrow-${hub}`);
    // two different things …
    const hubBox = row.getByTestId(`onto-hub-${hub}`);
    const memberBox = row.getByTestId(`onto-member-${member}`);
    await expect(hubBox.locator("b")).toHaveText(hub);
    await expect(hubBox).toContainText("hub");
    await expect(memberBox.locator("b")).toHaveText(member);
    await expect(memberBox).toContainText(`in ${collection}`);
    // … joined by has_member, marked 1:M, with the hub on the left of the member
    await expect(row.getByTestId(`onto-edge-${hub}`)).toContainText("has_member");
    await expect(row.getByTestId(`onto-card-${hub}`)).toHaveText("1:M");
    const [a, e, b] = await Promise.all([hubBox.boundingBox(), row.getByTestId(`onto-edge-${hub}`).boundingBox(), memberBox.boundingBox()]);
    expect(a!.x + a!.width).toBeLessThanOrEqual(e!.x + 1);
    expect(e!.x + e!.width).toBeLessThanOrEqual(b!.x + 1);
  }
  // the member counts are the hubs' maintained counters: this project is one of the projects
  await expect(view.getByTestId("onto-hub-projects")).toContainText(/\d+ members?/);

  // a member type opens its properties: singular type, plural collection, rules
  await view.getByTestId("onto-member-user").click();
  const detail = view.getByTestId("onto-detail");
  await expect(detail.locator("h3")).toContainText("user");
  await expect(detail.getByTestId("onto-detail-collection")).toHaveText("users");
  await expect(detail.getByTestId("onto-prop-time_zone")).toContainText("inh");
  await expect(detail.getByTestId("onto-prop-username")).toContainText("req");

  // project-scoped types hang from the project, and edges show their cardinality
  await expect(view.getByTestId("onto-project-pattern")).toContainText("project --1:M-->");
  await expect(view.getByTestId("onto-type-code_version")).toBeVisible();
  await expect(view.getByTestId("onto-type-requirement")).toBeVisible();
  await expect(view.getByTestId("onto-edgetype-has_member")).toContainText("1:M");
  await view.getByTestId("onto-edgetype-has_member").click();
  await expect(view.getByTestId("onto-detail")).toContainText("hub → work_item");

  // closing it leaves the Configuration graph as it was
  await view.getByTestId("ontology-close").click();
  await expect(view).toBeHidden();
  await expect(page.getByTestId("config-graph").locator("canvas").first()).toBeVisible();
});
