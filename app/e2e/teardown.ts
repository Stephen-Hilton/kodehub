// Drop the throwaway e2e database, and check that it is gone.
import fs from "node:fs";
import { ARANGO_URL, E2E_DB_PREFIX, dropDatabase, listDatabases } from "./arango";

export default async function teardown() {
  const db = process.env.KODEHUB_E2E_DB;
  if (!db || !db.startsWith(E2E_DB_PREFIX)) return;
  // KODEHUB_E2E_KEEP=1 leaves the database and objects in place, to look at after a failure
  if (process.env.KODEHUB_E2E_KEEP === "1") return;
  await dropDatabase(db);
  // and the objects its storage services wrote
  const objects = process.env.KODEHUB_E2E_OBJECTS;
  if (objects && objects.includes(`objects-${E2E_DB_PREFIX}`)) fs.rmSync(objects, { recursive: true, force: true });
  // the run leaves nothing behind: asked of the database server itself (plan S10, criterion 4)
  const left = (await listDatabases()).filter((d) => d === db);
  if (left.length) throw new Error(`the end-to-end database ${db} is still at ${ARANGO_URL} after the run`);
}
