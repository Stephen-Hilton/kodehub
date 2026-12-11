// Build spec A11 and C6 in the UI (plan step S4, criteria 9 to 13): the project page is the
// front page and is fast, Markdown is rendered before any graph data loads and can never run
// a script, children open one at a time, releases are listed newest first, and every
// documentable node carries a documentation button that opens its document next to the node.
import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { sessionToken } from "./auth";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(__dirname, "../..");

interface Ctx { token: string; project: string; headers: Record<string, string> }

async function newProject(request: APIRequestContext, name: string): Promise<Ctx> {
  const token = await sessionToken(request);
  const headers: Record<string, string> = { authorization: `Bearer ${token}`, origin: "http://localhost:1431" };
  const created = await request.post("/api/projects", { headers, data: { name: `${name} ${Date.now()}` } });
  expect(created.ok(), await created.text()).toBeTruthy();
  const project: string = (await created.json()).id;
  headers["x-kodehub-project"] = project;
  const seeded = await request.post("/api/seed", { headers, data: { path: path.join(repo, "examples/auth-poc") } });
  expect(seeded.ok(), await seeded.text()).toBeTruthy();
  return { token, project, headers };
}

const signInTo = (page: Page, c: Ctx) =>
  page.addInitScript(([t, p]) => { localStorage.setItem("kodehub.session", t); localStorage.setItem("kodehub.project", p); }, [c.token, c.project]);

async function write(request: APIRequestContext, c: Ctx, node: string, body: string, headers = c.headers) {
  const r = await request.put("/api/documents", { headers, data: { node, body } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return r.json();
}

/** Paths of the API requests the page has made, in order. */
function apiLog(page: Page): string[] {
  const seen: string[] = [];
  page.on("request", (r) => { const u = new URL(r.url()); if (u.pathname.startsWith("/api/")) seen.push(u.pathname + u.search); });
  return seen;
}
const isDocRequest = (p: string) => p.startsWith("/api/documents") || /^\/api\/projects\/[^/]+\/document/.test(p);

// Things a document must never be able to do (C6.6), in one body with what it must be able to do.
const PROJECT_DOC = `# Sign-in service

The front door of the product.

| environment | address |
|---|---|
| dev | local |

\`\`\`mermaid
graph TD; Browser-->API; API-->Store;
\`\`\`

before <script>window.__pwned = "script"</script> after

<iframe src="https://evil.example/frame"></iframe>

<style>body { display: none !important }</style>

<img src="x" onerror="window.__pwned = 'onerror'">

[a link](javascript:window.__pwned='href')

::children
`;

test("the project page is the front page: fast, text before graphs, safe, children on demand", async ({ page, request }) => {
  const c = await newProject(request, "Docs page");
  await write(request, c, "project", PROJECT_DOC);
  await write(request, c, "components/credential-verification", "Checks a **username** and password.");
  await write(request, c, "containers/auth-service", "The service that answers sign-in requests.\n\n::children");
  // a second release, and the first one frozen: the page lists both, newest first
  const next = await request.post("/api/releases", { headers: c.headers, data: { name: "Next" } });
  expect(next.ok(), await next.text()).toBeTruthy();
  const frozen = await request.post("/api/releases/0.1.0/freeze", { headers: c.headers, data: { reason: "e2e" } });
  expect(frozen.ok(), await frozen.text()).toBeTruthy();

  await signInTo(page, c);
  const dialogs: string[] = [];
  page.on("dialog", (d) => { dialogs.push(d.message()); void d.dismiss(); });

  // -- 1. opening the project lands on its page; the text is there before any graph data --
  // The graph's data is held back by 1.5 s here: the page must not wait for it.
  let mapFinished = false;
  await page.route("**/api/map*", async (route) => {
    await new Promise((r) => setTimeout(r, 1500));
    await route.continue();
  });
  page.on("requestfinished", (r) => { if (new URL(r.url()).pathname === "/api/map") mapFinished = true; });
  let seen = apiLog(page);
  await page.goto("/");
  const doc = page.getByTestId("project-doc");
  await expect(doc.locator("h1")).toHaveText("Sign-in service");
  expect(mapFinished, "the Markdown is on the page before the graph data has loaded").toBe(false);
  await expect(page.getByTestId("project-page")).toBeVisible();
  await expect(page.getByTestId("page-open-design")).toBeVisible();
  await expect(page.getByTestId("page-open-configuration")).toBeVisible();
  // in the browser's own timeline: nothing but sign-in, the project list and the document was
  // asked for before the text was rendered
  const before = await page.evaluate(() => {
    const mark = performance.getEntriesByName("kodehub:project-page-rendered")[0].startTime;
    return performance.getEntriesByType("resource").filter((e) => new URL(e.name).pathname.startsWith("/api/") && e.startTime < mark)
      .map((e) => new URL(e.name).pathname);
  });
  // (a development build runs effects twice, so a path can repeat; the document is asked for once, below)
  expect([...new Set(before)].sort()).toEqual(["/api/me", "/api/projects", `/api/projects/${c.project}/document`].sort());
  // the initial load asks for one document: the project's (no child, no release document)
  await expect(page.getByTestId("page-releases").locator(".doc-acc")).toHaveCount(2);
  await page.waitForLoadState("networkidle");
  expect(seen.filter(isDocRequest)).toEqual([`/api/projects/${c.project}/document`]);
  await page.unroute("**/api/map*");

  // -- 2. speed (C6.4): usable in under a second, measured from the start of navigation --
  const samples: number[] = [];
  for (let i = 0; i < 5; i++) {
    await page.goto("/");
    await expect(page.getByTestId("project-doc").locator("h1")).toHaveText("Sign-in service");
    await expect(page.getByTestId("page-open-design")).toBeEnabled();
    samples.push(await page.evaluate(() => Math.round(performance.getEntriesByName("kodehub:project-page-rendered")[0].startTime)));
  }
  const sorted = [...samples].sort((a, b) => a - b);
  const median = sorted[2];
  const out = path.join(repo, ".kode", "e2e", "project-page-ms.json");
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, JSON.stringify({ measured_at: new Date().toISOString(), samples_ms: samples, median_ms: median, slowest_ms: sorted[4] }, null, 2));
  console.log(`project page rendered (ms from navigation start): ${samples.join(", ")}; median ${median}`);
  expect(sorted[4], `slowest of five loads: ${samples.join(", ")} ms`).toBeLessThan(1000);

  // -- 3. safety (C6.6): Markdown is rendered, and nothing in it runs or restyles the app --
  await expect(doc.locator("table td").first()).toHaveText("dev");
  await expect(doc.getByTestId("doc-diagram").locator("svg")).toBeVisible();
  await expect(doc.getByTestId("doc-diagram")).toContainText("Browser");
  await expect(doc.getByText("before after")).toBeVisible();
  const unsafe = await doc.evaluate((el) => ({
    scripts: el.querySelectorAll("script").length,
    iframes: document.querySelectorAll("iframe").length,
    styles: el.querySelectorAll("style:not([id^='doc-mermaid']):not(svg style)").length,
    handlers: [...el.querySelectorAll("*")].filter((e) => !e.closest("svg") && [...e.attributes].some((a) => a.name.startsWith("on"))).length,
    scriptLinks: [...el.querySelectorAll("a")].filter((a) => /^\s*javascript:/i.test(a.getAttribute("href") ?? "")).length,
    pwned: (window as unknown as { __pwned?: string }).__pwned ?? null,
    bodyShown: getComputedStyle(document.body).display !== "none",
  }));
  expect(unsafe).toEqual({ scripts: 0, iframes: 0, styles: 0, handlers: 0, scriptLinks: 0, pwned: null, bodyShown: true });
  expect(dialogs).toEqual([]);

  // -- 4. children one at a time (C6.7, DOC-16): each opening is exactly one request --
  seen = apiLog(page);
  const docRequests = () => seen.filter(isDocRequest);
  await expect(page.locator('[data-testid^="doc-acc-contexts/"]')).toHaveCount(0);
  await page.getByTestId("explore-code").click();
  const context = page.getByTestId("doc-acc-contexts/authentication");
  await expect(context).toBeVisible();
  await expect(context).toContainText("no document yet");
  expect(docRequests()).toEqual([`/api/documents/children?node=${encodeURIComponent(`projects/${c.project}`)}`]);
  // contexts are listed; containers and components are not asked for yet
  await expect(page.locator('[data-testid^="doc-acc-containers/"]')).toHaveCount(0);

  await page.getByTestId("doc-acc-toggle-contexts/authentication").click();
  const container = page.getByTestId("doc-acc-containers/auth-service");
  await expect(container).toBeVisible();
  expect(docRequests().length).toBe(2);
  expect(docRequests()[1]).toBe(`/api/documents?node=${encodeURIComponent(`contexts/${c.project}.authentication`)}`);
  await expect(page.getByTestId("doc-acc-body-contexts/authentication").getByTestId("doc-empty").first()).toBeVisible();
  await expect(page.locator('[data-testid^="doc-acc-components/"]')).toHaveCount(0);

  await page.getByTestId("doc-acc-toggle-containers/auth-service").click();
  await expect(page.getByTestId("doc-acc-body-containers/auth-service")).toContainText("The service that answers sign-in requests.");
  expect(docRequests().length).toBe(3);
  // the container's children stand where its text placed them, from the graph
  const component = page.getByTestId("doc-acc-components/credential-verification");
  await expect(component).toBeVisible();
  await expect(page.getByTestId("doc-acc-components/password-hashing")).toContainText("no document yet");
  await page.getByTestId("doc-acc-toggle-components/credential-verification").click();
  await expect(page.getByTestId("doc-acc-body-components/credential-verification").locator("strong")).toHaveText("username");
  expect(docRequests().length).toBe(4);
  // closing and opening again asks for nothing more
  await page.getByTestId("doc-acc-toggle-components/credential-verification").click();
  await page.getByTestId("doc-acc-toggle-components/credential-verification").click();
  await expect(page.getByTestId("doc-acc-body-components/credential-verification")).toBeVisible();
  expect(docRequests().length).toBe(4);

  // -- 5. a child opens as its own page, and the way back --
  await page.getByTestId("doc-open-page-components/credential-verification").click();
  const own = page.getByTestId("doc-page");
  await expect(own).toContainText("Checks a username and password.");
  await expect(own.locator(".doc-title")).toHaveText("credential-verification");
  expect(new URL(page.url()).hash).toContain("#/doc/components/");
  await expect(page.getByTestId("project-doc")).toHaveCount(0);
  // the address is the page: loading it again shows the same document
  await page.reload();
  await expect(page.getByTestId("doc-page")).toContainText("Checks a username and password.");
  await page.getByTestId("page-back").click();
  await expect(page.getByTestId("project-doc").locator("h1")).toHaveText("Sign-in service");

  // -- 6. releases, newest first; frozen shows its frozen document, open is not final --
  const rels = page.getByTestId("page-releases");
  await expect(rels.locator(":scope > .doc-acc > .doc-acc-head b")).toHaveText(["0.1.1 · Next", "0.1.0"]);
  await expect(rels.getByTestId("page-release-state-0.1.1")).toHaveText("open · not final");
  await expect(rels.getByTestId("page-release-state-0.1.0")).toHaveText("frozen");
  const relAccs = rels.locator(":scope > .doc-acc");
  await relAccs.nth(1).locator(".doc-acc-toggle").click();
  await expect(relAccs.nth(1).getByTestId("doc-final")).toBeVisible();
  await expect(relAccs.nth(1).getByTestId("doc-html").locator("h1")).toContainText("0.1.0");
  await expect(relAccs.nth(1).getByTestId("doc-edit")).toHaveCount(0);
  await relAccs.nth(0).locator(".doc-acc-toggle").click();
  await expect(relAccs.nth(0).getByTestId("doc-not-final")).toBeVisible();
  await expect(relAccs.nth(0).getByTestId("doc-html").locator("h1")).toContainText("0.1.1");
  // a release's children are the contexts it contains
  await expect(relAccs.nth(1).getByTestId("doc-acc-contexts/authentication")).toBeVisible();

  // -- 7. from the page to the graphs, and back by the home button --
  await page.getByTestId("page-open-design").click();
  await expect(page.locator(".map-wrap, [data-testid='system-map']").first()).toBeVisible();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __kodehubCy?: { nodes(): { length: number } } }).__kodehubCy?.nodes().length ?? 0)).toBeGreaterThan(10);
  await page.getByTestId("project-home").click();
  await expect(page.getByTestId("project-doc").locator("h1")).toHaveText("Sign-in service");
  await page.getByTestId("page-open-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
});

test("every documentable node has a documentation button that opens its document beside it", async ({ page, request }) => {
  const c = await newProject(request, "Docs nodes");
  const q = (id: string) => { const [coll, key] = id.split("/"); return `${coll}/${c.project}.${key}`; };
  await write(request, c, "components/credential-verification", "Checks a username and password.");
  await write(request, c, "containers/auth-service", "The service that answers sign-in requests.\n\n::children");
  // the container changes after its document was written: a component is added to it
  const added = await request.post("/api/design/nodes", { headers: c.headers, data: { level: "component", name: "Session Store", parent: q("containers/auth-service") } });
  expect(added.ok(), await added.text()).toBeTruthy();
  const status = await (await request.get("/api/documents/status", { headers: c.headers })).json();
  expect(status[q("containers/auth-service")].state).toBe("stale");
  expect(status[q("components/credential-verification")].state).toBe("current");
  expect(status[q("contexts/authentication")].state).toBe("none");
  const short = (v: string) => v.split("/")[1].replace(/^[^.]*\./, "").slice(0, 10);

  await signInTo(page, c);
  await page.goto("/");
  await expect(page.getByTestId("project-page")).toBeVisible();
  // documents add no tab and no side panel (C6.9): the tabs are the four there were
  await expect(page.getByTestId("topnav").locator(".tab")).toHaveText(["Design", "Requirements", "Work", "Configuration"]);
  await page.getByTestId("page-open-design").click();

  // -- the Design graph: quiet when current, marked when stale, greyed when none --
  const current = page.getByTestId("badge-doc-components/credential-verification");
  const stale = page.getByTestId("badge-doc-containers/auth-service");
  const none = page.getByTestId("badge-doc-contexts/authentication");
  await expect(current).toHaveAttribute("data-doc-state", "current");
  await expect(stale).toHaveAttribute("data-doc-state", "stale");
  await expect(page.getByTestId("badge-doc-containers/auth-service-stale")).toBeVisible();
  await expect(page.getByTestId("badge-doc-components/credential-verification-stale")).toHaveCount(0);
  await expect(none).toHaveAttribute("data-doc-state", "none");
  expect(Number(await none.evaluate((e) => getComputedStyle(e).opacity))).toBeLessThan(0.6);
  expect(Number(await stale.evaluate((e) => getComputedStyle(e).opacity))).toBe(1);
  await expect(page.getByTestId("badge-doc-components/session-store")).toHaveAttribute("data-doc-state", "none");
  // code nodes are below the default depth: no button
  await expect(page.locator('[data-testid^="badge-doc-code/"]')).toHaveCount(0);

  // -- one click: the stale document, with the version it was written against and the current one --
  await stale.click();
  const overlay = page.getByTestId("overlay-doc");
  await expect(overlay).toBeVisible();
  await expect(overlay.getByTestId("doc-stale")).toBeVisible();
  await expect(overlay.getByTestId("doc-written-against")).toHaveText(short(status[q("containers/auth-service")].written_against));
  await expect(overlay.getByTestId("doc-current-version")).toHaveText(short(status[q("containers/auth-service")].current_version));
  expect(short(status[q("containers/auth-service")].written_against)).not.toBe(short(status[q("containers/auth-service")].current_version));
  await expect(overlay.getByTestId("doc-html")).toContainText("The service that answers sign-in requests.");
  // it is an overlay next to the node, not a panel: it sits beside the node's box
  const geometry = await page.evaluate((id) => {
    const cy = (window as unknown as { __kodehubCy: import("cytoscape").Core }).__kodehubCy;
    const box = (cy.container() as HTMLElement).getBoundingClientRect();
    const bb = cy.getElementById(id).renderedBoundingBox({});
    const o = document.querySelector('[data-testid="overlay-doc"]')!.getBoundingClientRect();
    return { nodeLeft: box.left + bb.x1, nodeRight: box.left + bb.x2, left: o.left, right: o.right, width: o.width, vw: window.innerWidth };
  }, q("containers/auth-service"));
  expect(geometry.width).toBeLessThan(geometry.vw / 2);
  expect(geometry.left >= geometry.nodeRight - 1 || geometry.right <= geometry.nodeLeft + 1 || geometry.left <= 8 || geometry.right >= geometry.vw - 9,
    `beside the node: ${JSON.stringify(geometry)}`).toBeTruthy();
  await page.keyboard.press("Escape");
  await expect(overlay).toHaveCount(0);

  // -- a node with no document: a plain empty state --
  await none.click();
  await expect(overlay.getByTestId("doc-empty")).toContainText("No document yet.");
  await expect(overlay.locator(".doc-title")).toHaveText("Authentication");
  await page.keyboard.press("Escape");

  // -- editing in place, Markdown with a preview (C6.5) --
  await current.click();
  await expect(overlay.getByTestId("doc-author")).toContainText("written by demo");
  await overlay.getByTestId("doc-edit").click();
  const text = overlay.getByTestId("doc-editor-text");
  await expect(text).toHaveValue("Checks a username and password.");
  await text.fill("## Edited by a person\n\nNow with **emphasis**. <script>window.__pwned = 1</script>");
  await overlay.getByTestId("doc-preview-toggle").click();
  await expect(overlay.getByTestId("doc-preview").locator("h2")).toHaveText("Edited by a person");
  await expect(overlay.getByTestId("doc-preview").locator("strong")).toHaveText("emphasis");
  await overlay.getByTestId("doc-preview-toggle").click();
  await overlay.getByTestId("doc-save").click();
  await expect(overlay.getByTestId("doc-html").locator("h2")).toHaveText("Edited by a person");
  expect(await page.evaluate(() => (window as unknown as { __pwned?: number }).__pwned ?? null)).toBeNull();
  const revs = await (await request.get(`/api/documents/revisions?node=${encodeURIComponent("components/credential-verification")}`, { headers: c.headers })).json();
  expect(revs.length).toBe(2);
  expect(revs[0].current).toBe(true);
  expect(revs[0].human).toBe(true);
  expect(revs[0].written_by).toBe("users/demo");
  expect(revs[0].body).not.toContain("<script");
  await page.keyboard.press("Escape");

  // -- an agent's revision over a person's is a proposal the person decides on --
  const agent = await (await request.post("/api/agent-users", { headers: c.headers, data: { name: `docs-e2e-${Date.now()}` } })).json();
  const tok = await (await request.post("/api/tokens", { headers: c.headers, data: { agent: agent.key, name: "docs", permission: "write" } })).json();
  const asAgent = { authorization: `Bearer ${tok.token}`, "x-kodehub-project": c.project };
  const proposed = await write(request, c, "components/credential-verification", "An agent's rewrite of the text.", asAgent);
  expect(proposed.version, "the person's revision is still the document").toBe(revs[0].version);
  await current.click();
  await expect(overlay.getByTestId("doc-html").locator("h2")).toHaveText("Edited by a person");
  await expect(overlay.getByTestId("doc-proposal")).toContainText("An agent's rewrite of the text.");
  await overlay.getByTestId("doc-proposal-accept").click();
  await expect(overlay.getByTestId("doc-html")).toHaveText("An agent's rewrite of the text.");
  await expect(overlay.getByTestId("doc-proposal")).toHaveCount(0);
  // from the overlay, the same document as its own page
  await overlay.getByTestId("doc-edit").waitFor();
  await page.keyboard.press("Escape");

  // -- the documentation agent (recorded mode, no model credential): asked to catch up, it
  //    writes the missing and the stale documents, one node at a time; the buttons follow --
  const refresh = await request.post("/api/documents/refresh", { headers: c.headers });
  expect(refresh.ok(), await refresh.text()).toBeTruthy();
  const queued: { node: string }[] = (await refresh.json()).queued;
  expect(queued.map((x) => x.node).sort()).toEqual([q("components/password-hashing"), q("components/session-store"), q("containers/auth-service"), q("contexts/authentication")].sort());
  await expect(none).toHaveAttribute("data-doc-state", "current", { timeout: 120_000 });
  await expect(page.getByTestId("badge-doc-components/session-store")).toHaveAttribute("data-doc-state", "current", { timeout: 60_000 });
  // the container's document was written by a person, so the agent did not replace it: it is
  // still the (stale) document, with the agent's revision waiting as a proposal
  const containerDoc = async () => (await request.get(`/api/documents?node=${encodeURIComponent("containers/auth-service")}`, { headers: c.headers })).json();
  await expect.poll(async () => (await containerDoc()).proposals.length, { timeout: 60_000 }).toBe(1);
  expect((await containerDoc()).html).toContain("The service that answers sign-in requests.");
  await expect(stale).toHaveAttribute("data-doc-state", "stale");
  await stale.click();
  await expect(overlay.getByTestId("doc-html")).toContainText("The service that answers sign-in requests.");
  await expect(overlay.getByTestId("doc-proposal")).toContainText("the documentation agent");
  await overlay.getByTestId("doc-proposal-accept").click();
  await expect(overlay.getByTestId("doc-stale")).toHaveCount(0);
  await expect(overlay.getByTestId("doc-author")).toContainText("the documentation agent");
  await page.keyboard.press("Escape");
  await expect(stale).toHaveAttribute("data-doc-state", "current");
  await expect(page.getByTestId("badge-doc-containers/auth-service-stale")).toHaveCount(0);
  // the person's component document was left alone
  const after = await (await request.get(`/api/documents?node=${encodeURIComponent("components/credential-verification")}`, { headers: c.headers })).json();
  expect(after.html).toContain("An agent's rewrite of the text.");
  await none.click();
  await expect(overlay.getByTestId("doc-author")).toContainText("the documentation agent");
  await expect(overlay.getByTestId("doc-html")).toContainText("Authentication");
  await page.keyboard.press("Escape");

  // -- the Configuration graph: the project node and each release node --
  await page.getByTestId("tab-configuration").click();
  await expect(page.getByTestId("config-graph")).toBeVisible();
  const projectDoc = page.getByTestId("cfg-doc-project");
  await expect(projectDoc).toHaveAttribute("data-doc-state", "current");
  await expect(page.getByTestId("cfg-doc-0.1.0")).toHaveAttribute("data-doc-state", "current");
  await projectDoc.click();
  const cfgOverlay = page.getByTestId("cfg-overlay-doc");
  await expect(cfgOverlay.getByTestId("doc-html").locator("h1")).toBeVisible();
  await expect(cfgOverlay.getByTestId("doc-html")).toContainText("Philosophy");
  await page.keyboard.press("Escape");
  await page.getByTestId("cfg-doc-0.1.0").click();
  await expect(cfgOverlay.getByTestId("doc-not-final")).toBeVisible();
  await expect(cfgOverlay.getByTestId("doc-html").locator("h1")).toContainText("0.1.0");
  // from an overlay, the same document as its own page
  await cfgOverlay.locator('[data-testid^="doc-open-page-contexts/"]').first().click();
  await expect(page.getByTestId("doc-page")).toBeVisible();
  await expect(page.getByTestId("doc-page").locator(".doc-title")).toHaveText("Authentication");
});
