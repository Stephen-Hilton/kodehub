// Where the end-to-end run's ArangoDB is. One source for the servers the Playwright
// configuration starts and for the teardown that drops the run's database: the address the
// caller set, or the ArangoDB of the local Kind cluster (deploy/kind/cluster.yaml).
export const ARANGO_URL = process.env.KODEHUB_ARANGO_URL || "http://127.0.0.1:18529";
export const ARANGO_PASSWORD = process.env.KODEHUB_ARANGO_PASSWORD || "kodehub";
// Every end-to-end database carries this prefix, so the run can never be pointed at the
// hub's own database (`kodehub`) and the teardown drops nothing else.
export const E2E_DB_PREFIX = "kodehub_e2e_";

const auth = () => "Basic " + Buffer.from(`root:${ARANGO_PASSWORD}`).toString("base64");

/** The names of every database of the ArangoDB the run uses. */
export async function listDatabases(): Promise<string[]> {
  const r = await fetch(`${ARANGO_URL}/_db/_system/_api/database`, { headers: { authorization: auth() } });
  if (!r.ok) throw new Error(`listing databases at ${ARANGO_URL}: HTTP ${r.status}`);
  return ((await r.json()) as { result: string[] }).result;
}

export async function dropDatabase(name: string): Promise<void> {
  if (!name.startsWith(E2E_DB_PREFIX)) throw new Error(`refusing to drop \`${name}\`: not an end-to-end database`);
  const r = await fetch(`${ARANGO_URL}/_db/_system/_api/database/${name}`, { method: "DELETE", headers: { authorization: auth() } });
  if (!r.ok && r.status !== 404) throw new Error(`dropping ${name} at ${ARANGO_URL}: HTTP ${r.status}`);
}
