// The user acceptance drive of the KodeHub project in the hub that is running (not a test
// hub: nothing is created or dropped). See docs/12-uat-kodehub-in-kodehub.md.
//
//   KODEHUB_URL=http://127.0.0.1:17878 KODEHUB_SESSION_FILE=../.kode/uat/session \
//   KODEHUB_PROJECT=<project id> npx playwright test -c uat/playwright.config.ts
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: ".",
  timeout: 600_000,
  expect: { timeout: 60_000 },
  workers: 1,
  reporter: [["list"]],
  use: { baseURL: process.env.KODEHUB_URL ?? "http://127.0.0.1:17878", viewport: { width: 1600, height: 960 } },
});
