// The worker's last check for work is one record, shown in the status bar (D-193).
import { expect, test } from "@playwright/test";
import { api, signIn } from "./session";

test("the status bar says when the worker last checked for work, and it moves on", async ({ page }) => {
  await signIn(page);
  await page.goto("/");
  await expect(page.getByTestId("worker-checked")).toContainText(/Worker checked (just now|\d+[smhd] ago)/);
  const at = async () => String((await (await api(page, "/api/ops/status")).json()).worker_checked_at);
  const first = await at();
  await expect.poll(at, { timeout: 60_000 }).not.toBe(first);
  // asking is not an action: the log does not grow by it
  const log = await (await api(page, "/api/audit?limit=50")).json();
  expect((log as { action: string }[]).filter((a) => a.action === "POST /api/worker/claim")).toEqual([]);
});
