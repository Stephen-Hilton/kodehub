// UI improvements 4.5 and 16.2: the terminal is a pod of its own per session, with Claude Code
// and the Kodehub MCP tools ready (D-177).
import { expect, test, type Page } from "@playwright/test";
import { shot, signIn } from "./session";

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
/** Type a command and wait until it has finished (a marker the command line itself does not
 *  contain: the shell computes it). */
async function run(page: Page, cmd: string) {
  n += 1;
  await page.evaluate((d) => (window as unknown as { __kodehubTermSend: (d: string) => void }).__kodehubTermSend(d), `${cmd}; echo DONE$((${n}+1000))\r`);
  await expect.poll(() => screen(page), { timeout: 60_000 }).toContain(`DONE${n + 1000}`);
}

test("the terminal is its own pod: the Kodehub MCP tools are registered with Claude Code, and the CLI acts as the person", async ({ page }) => {
  test.setTimeout(180_000);
  await signIn(page);
  await page.goto("/");
  await page.getByTestId("toggle-terminal").click();
  await expect(page.getByTestId("terminal")).toBeVisible();
  await expect.poll(() => screen(page), { timeout: 150_000 }).toContain("your own pod");
  await expect(page.getByTestId("terminal-where")).toContainText("Kodehub MCP tools");
  await expect(page.getByTestId("register-mcp")).toContainText("Kodehub MCP: ready");
  await expect.poll(() => screen(page)).toContain("The Kodehub MCP tools are registered");
  // Claude Code is installed and knows the Kodehub server
  await run(page, "claude --version && claude mcp list 2>&1 | grep -o '^kodehub'");
  expect(await screen(page)).toMatch(/Claude Code\)?\s*\nkodehub\s*\n/);
  // the CLI reaches the hub as the person, in the project they opened the terminal in
  await run(page, "kodehub requirements | grep -c '\"_key\": \"ui_test\\.'");
  expect(await screen(page)).toMatch(/\n[1-9]\d*\s*\nDONE/);
  // nothing of the hub's own is there: no service account, no hub storage credential
  await run(page, "ls /var/run/secrets/kubernetes.io 2>&1 | head -1; env | grep -c KODEHUB_STORAGE");
  expect(await screen(page)).toMatch(/No such file or directory\s*\n0\s*\nDONE/);
  await shot(page, "s16-terminal.png");
});
