// Panels of the Configuration graph's boxes that are new with D-187: users, environments, one
// credential.
import { useState } from "react";
import { api, type Json } from "../lib/api";
import { PERMISSION, SOURCE_KIND, type Person } from "../lib/configGraph";
import { Help } from "./Help";
import { When } from "./When";
import { useToast } from "./Toasts";

/** Who may use the project and what they may do. A project admin adds, changes and removes. */
export function PeopleBody({ project, people, all, orgs, editable, onChanged }: {
  project: string; people: Person[]; all: { key: string; display_name: string }[]; orgs: Json[]; editable: boolean; onChanged: () => void;
}) {
  const toast = useToast();
  const [who, setWho] = useState("");
  const [perm, setPerm] = useState("write");
  const save = (id: string, permission: string | null, name: string) => api.share(project, id, permission)
    .then(() => { toast("success", permission ? `${name}: ${PERMISSION[permission]}` : `${name} no longer has access`); onChanged(); })
    .catch((e) => toast("error", (e as Error).message));
  const free = [...all.map((u) => ({ id: `users/${u.key}`, name: u.display_name })), ...orgs.map((o) => ({ id: `orgs/${o._key}`, name: `${o.name} (organization)` }))]
    .filter((x) => !people.some((p) => p.id === x.id));
  return (
    <div className="pop-body" data-testid="people">
      <p className="faint" style={{ marginTop: 0 }}>Can view: read everything. Can edit: also change the design, requirements and code. Admin: also change this configuration and who has access.</p>
      {people.map((p) => (
        <div key={p.id} className="row" data-testid={`person-${p.id}`}>
          <b>{p.name}</b>{p.org && <span className="chip">organization</span>}
          <span className="spacer" />
          {p.via === "shared" && editable ? (
            <>
              <select className="input" style={{ width: "auto" }} value={p.permission} onChange={(e) => save(p.id, e.target.value, p.name)} aria-label={`What ${p.name} may do`} data-testid={`person-permission-${p.id}`}>
                {Object.entries(PERMISSION).map(([v, l]) => <option key={v} value={v}>{l}</option>)}
              </select>
              <button className="btn sm ghost-btn" onClick={() => save(p.id, null, p.name)} data-testid={`person-remove-${p.id}`}>Remove</button>
            </>
          ) : <span className="faint">{p.via === "owner" ? "owner" : p.via === "org" ? `${PERMISSION[p.permission]}, through the organization` : PERMISSION[p.permission]}</span>}
        </div>
      ))}
      {editable && (free.length ? (
        <form className="row" style={{ marginTop: 10 }} onSubmit={(e) => { e.preventDefault(); const x = free.find((f) => f.id === who); if (x) save(x.id, perm, x.name).then(() => setWho("")); }}>
          <select className="input" value={who} onChange={(e) => setWho(e.target.value)} aria-label="Who to add" data-testid="person-add-who">
            <option value="">Add a person or organization…</option>
            {free.map((f) => <option key={f.id} value={f.id}>{f.name}</option>)}
          </select>
          <select className="input" style={{ width: "auto" }} value={perm} onChange={(e) => setPerm(e.target.value)} aria-label="What they may do" data-testid="person-add-permission">
            {Object.entries(PERMISSION).map(([v, l]) => <option key={v} value={v}>{l}</option>)}
          </select>
          <button className="btn sm primary" disabled={!who} data-testid="person-add">Add</button>
        </form>
      ) : <p className="faint">Everyone with an account here already has access. A system admin adds accounts on the Admin tab.</p>)}
    </div>
  );
}

/** Where an environment's releases go: this cluster, or an address the customer names. */
export function DeployerRow({ d, editable, onChanged }: { d: Json; editable: boolean; onChanged: () => void }) {
  const toast = useToast();
  const [kind, setKind] = useState<string>(d.kind ?? "k8s_namespace");
  const [address, setAddress] = useState<string>(d.address ?? "");
  const outside = kind === "customer_target";
  const same = kind === (d.kind ?? "k8s_namespace") && (!outside || address.trim() === (d.address ?? ""));
  return (
    <div className="cfg-field" data-testid={`deployer-${d.target}`}>
      <label className="cfg-label">Where it lives{d.target && d.target !== "default" ? ` (${d.target})` : ""} <Help testid="help-deployer"><span className="help-p">This cluster: a namespace of its own, made by Kodehub. Another address: a release is delivered to a target outside this cluster, as one archive.</span></Help></label>
      <div className="row">
        <select className="input" style={{ width: "auto" }} value={kind} disabled={!editable} onChange={(e) => setKind(e.target.value)} data-testid="deployer-kind">
          <option value="k8s_namespace">This cluster</option><option value="customer_target">Another address</option>
        </select>
        {outside ? <input className="input" placeholder="https://deploy.example.com" value={address} disabled={!editable} onChange={(e) => setAddress(e.target.value)} name="kh-deployer-address" autoComplete="off" data-testid="deployer-address" />
          : <span className="faint mono" style={{ fontSize: 11.5 }}>{d.namespace}</span>}
        {!same && <button className="btn sm primary" disabled={outside && !/^https?:\/\/[^/]/.test(address.trim())} data-testid="deployer-save"
          onClick={() => api.putDeployer(d._key, { kind, address: outside ? address.trim() : undefined }).then(() => { toast("success", "Saved"); onChanged(); }).catch((e) => toast("error", (e as Error).message))}>Save</button>}
      </div>
    </div>
  );
}

/** One stored credential: what it is, who uses it, and removing it. Never its value. */
export function CredentialBody({ c, agents, onRemoved }: { c: Json; agents: Json[]; onRemoved: () => void }) {
  const toast = useToast();
  const used = c.label ? agents.filter((a) => (a.runs_on?.credential?.value ?? a.credential) === c.label).map((a) => String(a.name).replace(/^custom:/, "")) : [];
  return (
    <div className="pop-body" data-testid="credential-body">
      <dl className="env-fields">
        <dt>Kind</dt><dd>{SOURCE_KIND[c.kind] ?? c.kind}</dd>
        <dt>Ends in</dt><dd className="mono">…{c.fingerprint}</dd>
        <dt>Kept on</dt><dd>{String(c.scope).startsWith("project:") ? "this project" : String(c.scope).startsWith("org:") ? "the organization" : "an account"}</dd>
        <dt>Used by</dt><dd>{c.kind === "git_token" ? "the Git sync" : c.kind === "deploy_key" ? `deployments (${String(c.provider).replace(/^deploy:/, "")})` : used.length ? used.join(", ") : "any agent that names no other"}</dd>
      </dl>
      {["api_key", "subscription_token"].includes(c.kind) && <p className="faint">To give an agent a login of its own, open the agent and choose it by name under Login.</p>}
      <div className="row"><span className="spacer" /><button className="btn sm ghost-btn" data-testid="credential-remove"
        onClick={() => window.confirm("Remove this credential? It cannot be shown again.") && api.deleteCredential(c.id).then(() => { toast("success", "Removed"); onRemoved(); }).catch((e) => toast("error", (e as Error).message))}>Remove</button></div>
    </div>
  );
}

/** An external agent's access token: what it opens, until when, and taking it back. */
export function TokenBody({ t, agent, onRevoked }: { t: Json; agent?: Json; onRevoked: () => void }) {
  const toast = useToast();
  return (
    <div className="pop-body" data-testid="token-body">
      <dl className="env-fields">
        <dt>Used by</dt><dd>{agent?.display_name ?? t.user}</dd>
        <dt>Starts with</dt><dd className="mono">{t.prefix}…</dd>
        <dt>Opens</dt><dd>{t.scope?.projects == null ? "every project of its owner" : t.scope.projects.length === 1 ? "this project" : `${t.scope.projects.length} projects`}, {PERMISSION[t.scope?.permission] ?? t.scope?.permission ?? "as its owner allows"}</dd>
        {t.expires_at && <><dt>Ends</dt><dd><When at={t.expires_at} /></dd></>}
      </dl>
      <div className="row"><span className="spacer" /><button className="btn sm ghost-btn" data-testid="token-revoke"
        onClick={() => window.confirm("Revoke this token? The agent is signed out at once.") && api.revokeToken(t.id).then(() => { toast("success", "Revoked"); onRevoked(); }).catch((e) => toast("error", (e as Error).message))}>Revoke</button></div>
    </div>
  );
}
