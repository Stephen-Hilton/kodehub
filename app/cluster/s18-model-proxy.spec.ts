// D-180: with an API key (and no subscription), Claude Code in the terminal pod reaches the
// model through Kodehub's model proxy: the pod holds only its terminal session, never the key.
// The key stored here is a dummy, so the provider's answer is "invalid x-api-key": proof the
// request went through the proxy and reached the provider with the key put in on the way out.
import { expect, test, type Page } from "@playwright/test";
import { project, shot, signIn, token } from "./session";

const auth = { authorization: `Bearer ${token}`, "x-kodehub-project": project };
const DUMMY = "sk-ant-api03-kodehub-proxy-check-not-a-real-key";

type Term = { buffer: { active: { length: number; getLine(i: number): { translateToString(trim: boolean): string } | undefined } } };
const screen = (page: Page) => page.evaluate(() => {
  const t = (window as unknown as { __kodehubTerm?: Term }).__kodehubTerm;
  if (!t) return "";
  const b = t.buffer.active;
  const lines: string[] = [];
  for (let i = 0; i < b.length; i++) lines.push(b.getLine(i)?.translateToString(true) ?? "");
  return lines.join("\n");
});
let n = 0;
async function run(page: Page, cmd: string) {
  n += 1;
  await page.evaluate((d) => (window as unknown as { __kodehubTermSend: (d: string) => void }).__kodehubTermSend(d), `${cmd}; echo DONE$((${n}+2000))\r`);
  await expect.poll(() => screen(page), { timeout: 90_000 }).toContain(`DONE${n + 2000}`);
}

/** One HTTP request from the pod's shell (the image has Python, not curl): prints the status
 *  and the start of the answer. */
const http = (method: string, url: string, authz: string, body: string) =>
  `python3 -c 'import sys,urllib.request as u
r=u.Request(sys.argv[2],method=sys.argv[1],data=sys.argv[4].encode() or None,headers={"authorization":sys.argv[3],"x-kodehub-project":"ui_test","anthropic-version":"2023-06-01","content-type":"application/json"})
try:
  x=u.urlopen(r); print(x.status, x.read(300).decode())
except u.HTTPError as e:
  print(e.code, e.read(300).decode())' ${method} "${url}" "${authz}" '${body}'`;

let scope = "";
test.beforeAll(async ({ request }) => {
  const me = await (await request.get("/api/me", { headers: auth })).json();
  scope = `user:${me.user?._key ?? me.principal?.user}`;
  const r = await request.post("/api/credentials", { headers: auth, data: { scope, kind: "api_key", secret: DUMMY, label: "proxy check" } });
  expect(r.ok(), await r.text()).toBe(true);
});
test.afterAll(async ({ request }) => {
  const r = await request.get(`/api/credentials?scope=${encodeURIComponent(scope)}`, { headers: auth });
  const list = await r.json();
  for (const c of (Array.isArray(list) ? list : list.credentials ?? []) as { _key?: string; id?: string; label?: string }[]) {
    if (c.label === "proxy check") {
      const d = await request.delete(`/api/credentials/${encodeURIComponent(c.id ?? c._key ?? "")}`, { headers: auth });
      expect(d.ok(), await d.text()).toBe(true);
    }
  }
});

test("with an API key, Claude Code goes through the model proxy; the key never enters the pod", async ({ page }) => {
  test.setTimeout(240_000);
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("toggle-terminal").click();
  await expect.poll(() => screen(page), { timeout: 150_000 }).toContain("your own pod");
  await expect.poll(() => screen(page)).toContain("the key stays outside this pod");
  // Claude Code is pointed at the proxy and signs with the session; the key is nowhere here
  await run(page, `echo "base=$ANTHROPIC_BASE_URL"; env | grep -c 'kodehub-proxy-check'; [ "$ANTHROPIC_AUTH_TOKEN" = "$KODEHUB_TOKEN" ] && echo same-session`);
  const s1 = await screen(page);
  expect(s1).toMatch(/base=http:\/\/hosted-model-proxy\.kodehub\.svc:8790\/p\/ui_test/);
  expect(s1).toMatch(/\n0\s*\nsame-session/);
  // the pod cannot fetch the key itself: the hub wants the proxy's own secret too
  await run(page, `${http("GET", "$KODEHUB_SERVER_URL/api/terminal/model-key", "Bearer $KODEHUB_TOKEN", "")} | sed 's/^/hub=/'`);
  expect(await screen(page)).toMatch(/hub=403/);
  // through the proxy to the provider, with the (dummy) key put in on the way out
  await run(page, http("POST", "$ANTHROPIC_BASE_URL/v1/messages", "Bearer $ANTHROPIC_AUTH_TOKEN", '{"model":"claude-haiku-5-5","max_tokens":5,"messages":[{"role":"user","content":"hi"}]}'));
  expect(await screen(page)).toMatch(/invalid x-api-key|authentication_error/);
  // a request signed with anything but a live terminal session goes nowhere
  await run(page, http("POST", "$ANTHROPIC_BASE_URL/v1/messages", "Bearer ses_not_a_session", "{}"));
  expect(await screen(page)).toMatch(/401 [^\n]*(invalid or expired token|only a terminal session uses the model proxy)[^\n]*authentication_error|401 [^\n]*authentication_error[^\n]*(invalid or expired token|only a terminal session)/);
  // and Claude Code itself takes that route
  // (with the dummy key the provider refuses, which Claude Code reports as not signed in; a
  // fake provider answering in its place showed Claude Code signs with the session and prints
  // the answer)
  await run(page, `echo CLAUDE-SAYS; timeout 90 claude -p 'say hi' 2>&1 | head -5`);
  const said = (await screen(page)).split("CLAUDE-SAYS").pop() ?? "";
  expect(said).toMatch(/Not logged in|[Ii]nvalid (x-api-key|API key)|authentication_error/);
  await shot(page, "s18-model-proxy.png");
});
