import { defineConfig } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { ARANGO_PASSWORD, ARANGO_URL, E2E_DB_PREFIX } from "./e2e/arango";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

// The e2e run uses its own database and KODEHUB_HOME with the recorded agent backend, so it is
// deterministic and needs no Claude credentials. Compiled dependencies and the Python venv are
// shared with the Rust integration tests.
const repo = path.resolve(__dirname, "..");
const home = path.join(repo, ".kode", "e2e");
fs.mkdirSync(home, { recursive: true });
// the doc 08 demo keeps a human approval of each plan (v0.1 default: agents proceed)
fs.writeFileSync(path.join(home, "config.toml"), '[agents]\nbackend = "recorded"\nhuman_approves_plans = true\n');
const db = process.env.KODEHUB_E2E_DB ?? `${E2E_DB_PREFIX}${Date.now()}`;
// never the hub's own database: the run creates users and projects and drops its database
if (!db.startsWith(E2E_DB_PREFIX)) throw new Error(`KODEHUB_E2E_DB must start with ${E2E_DB_PREFIX} (got ${db})`);
process.env.KODEHUB_E2E_DB = db;
// The hub runs as it is deployed (build spec A7): core-gateway is the entry point (7989),
// the orchestrator behind it (7988) serves only what came through the gateway, and objects go
// to a storage service (7990) that has an "object store in the cluster" next to it (7991; a
// second storage service stands in for SeaweedFS).
const SERVER_PORT = 7989;
const ORCHESTRATOR_PORT = 7988;
const STORAGE_PORT = 7990;
const CLUSTER_STORE_PORT = 7991;
const UI_PORT = 1431;
const GATEWAY_SECRET = "e2e-gateway-secret-0123456789";
// the orchestration agent's own token, shared by the hub and its gateway (build spec O-2)
const ORCHESTRATION_TOKEN = "e2e-orchestration-agent-token-0123456789";
const objects = path.join(home, `objects-${db}`);
process.env.KODEHUB_E2E_OBJECTS = objects;
const bin = (name: string) => path.join(repo, "target/debug", name);
const base = { PATH: process.env.PATH ?? "", HOME: process.env.HOME ?? "" };
// the same address the teardown drops the database at (e2e/arango.ts), always passed on
const arango = { KODEHUB_DB: db, KODEHUB_ARANGO_URL: ARANGO_URL, KODEHUB_ARANGO_PASSWORD: ARANGO_PASSWORD };

export default defineConfig({
  testDir: "./e2e",
  timeout: 300_000,
  expect: { timeout: 20_000 },
  fullyParallel: false,
  workers: 1,
  reporter: [["list"]],
  globalTeardown: "./e2e/teardown.ts",
  use: {
    baseURL: `http://localhost:${UI_PORT}`,
    viewport: { width: 1600, height: 960 },
    screenshot: "only-on-failure",
    trace: "retain-on-failure",
  },
  webServer: [
    {
      command: bin("kodehub-storage"),
      url: `http://127.0.0.1:${CLUSTER_STORE_PORT}/health`,
      reuseExistingServer: false,
      timeout: 60_000,
      env: { ...base, KODEHUB_STORAGE_BIND: `127.0.0.1:${CLUSTER_STORE_PORT}`, KODEHUB_STORAGE_DIR: path.join(objects, "cluster"), KODEHUB_STORAGE_TOKEN: "e2e-cluster-store" },
      stdout: "ignore",
      stderr: "pipe",
    },
    {
      command: bin("kodehub-storage"),
      url: `http://127.0.0.1:${STORAGE_PORT}/health`,
      reuseExistingServer: false,
      timeout: 60_000,
      env: {
        ...base,
        KODEHUB_STORAGE_BIND: `127.0.0.1:${STORAGE_PORT}`,
        KODEHUB_STORAGE_DIR: path.join(objects, "disk"),
        KODEHUB_STORAGE_TOKEN: "e2e-storage",
        KODEHUB_STORAGE_UPSTREAM_URL: `http://127.0.0.1:${CLUSTER_STORE_PORT}`,
        KODEHUB_STORAGE_UPSTREAM_BUCKET: "kodehub-objects",
        KODEHUB_STORAGE_UPSTREAM_AUTH: "bearer",
        KODEHUB_STORAGE_UPSTREAM_TOKEN: "e2e-cluster-store",
      },
      stdout: "ignore",
      stderr: "pipe",
    },
    {
      command: bin("kodehub-server"),
      url: `http://127.0.0.1:${ORCHESTRATOR_PORT}/health`,
      reuseExistingServer: false,
      timeout: 60_000,
      env: {
        ...base,
        ...arango,
        KODEHUB_BIND: `127.0.0.1:${ORCHESTRATOR_PORT}`,
        KODEHUB_GATEWAY_SECRET: GATEWAY_SECRET,
        KODEHUB_ORCHESTRATION_TOKEN: ORCHESTRATION_TOKEN,
        // the orchestration agent looks every second, so a changed setting takes effect at once
        KODEHUB_OPS_SECS: "1",
        // the import test reads a repository on this machine
        KODEHUB_FILE_REPOSITORIES: "1",
        KODEHUB_INTERNAL_URL: `http://127.0.0.1:${SERVER_PORT}`,
        KODEHUB_STORAGE_URL: `http://127.0.0.1:${STORAGE_PORT}`,
        KODEHUB_STORAGE_TOKEN: "e2e-storage",
        KODEHUB_HOME: home,
        KODEHUB_CARGO_TARGET: path.join(repo, ".kode/test/cargo-target"),
        KODEHUB_PYENV: path.join(repo, ".kode/test/pyenv"),
      },
      stdout: "ignore",
      stderr: "pipe",
    },
    {
      command: bin("core-gateway"),
      url: `http://127.0.0.1:${SERVER_PORT}/health`,
      reuseExistingServer: false,
      timeout: 60_000,
      env: {
        ...base,
        ...arango,
        KODEHUB_GATEWAY_BIND: `127.0.0.1:${SERVER_PORT}`,
        KODEHUB_GATEWAY_SECRET: GATEWAY_SECRET,
        KODEHUB_ORCHESTRATION_TOKEN: ORCHESTRATION_TOKEN,
        KODEHUB_ORCHESTRATOR_URL: `http://127.0.0.1:${ORCHESTRATOR_PORT}`,
        KODEHUB_HOME: home,
      },
      stdout: "ignore",
      stderr: "pipe",
    },
    {
      command: `npx vite --port ${UI_PORT} --strictPort`,
      url: `http://localhost:${UI_PORT}`,
      reuseExistingServer: false,
      timeout: 60_000,
      env: { KODEHUB_SERVER_URL: `http://127.0.0.1:${SERVER_PORT}`, KODEHUB_UI_PORT: String(UI_PORT), KODEHUB_HOME: home },
    },
  ],
});
