// UI checks against a deployed hub (the khk8s cluster by default): signed in as a test account
// that is not the hub's admin, on a project of its own. Nothing else on the hub is touched.
//
//   KODEHUB_URL=http://192.168.1.82:7878 npx playwright test -c cluster/playwright.config.ts
//
// The account's session and project are read from ../.kode/cluster-ui/ (session, project),
// written when the account was made; never commit them.
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: ".",
  timeout: 120_000,
  expect: { timeout: 20_000 },
  workers: 1,
  reporter: [["list"]],
  outputDir: "../test-results/cluster",
  use: {
    baseURL: process.env.KODEHUB_URL ?? "http://192.168.1.82:7878",
    viewport: { width: 1600, height: 960 },
    screenshot: "only-on-failure",
    trace: "retain-on-failure",
  },
});
