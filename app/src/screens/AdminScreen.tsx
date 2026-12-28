// The Admin tab (D-187): what belongs to no single project. Defaults: what every project of a
// person, an organization or this hub starts from. People: accounts (a system admin only).
// Organizations: who is in each and as what.
import { useCallback, useEffect, useState } from "react";
import { ConfigurationScreen } from "./ConfigurationScreen";
import { Help } from "../components/Help";
import { When } from "../components/When";
import { useToast } from "../components/Toasts";
import { api, type Json } from "../lib/api";

type Section = "defaults" | "people" | "orgs";
type Account = { key: string; display_name: string; is_admin: boolean; disabled: boolean; created_at: string };
const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function AdminScreen({ me }: { me: Json }) {
  const admin = !!me?.principal?.is_admin;
  const user: string = me?.user?.key ?? "";
  const [section, setSection] = useState<Section>("defaults");
  const [orgs, setOrgs] = useState<Json[]>([]);
  const [scope, setScope] = useState(`user:${user}`);
  const load = useCallback(() => api.orgs().then(setOrgs).catch(() => {}), []);
  useEffect(() => { load(); }, [load]);
  const scopes = [
    { scope: `user:${user}`, name: "My projects", tip: "Projects you own yourself." },
    ...orgs.map((o) => ({ scope: `org:${o._key}`, name: String(o.name), tip: `Every project owned by ${o.name}.${o.role === "admin" ? "" : " Only an admin of the organization changes these."}` })),
    ...(admin ? [{ scope: "app", name: "This hub", tip: "Every project here, unless its owner's defaults or the project say otherwise." }] : []),
  ];
  const on = scopes.find((x) => x.scope === scope) ?? scopes[0];
  const tabs: [Section, string][] = [["defaults", "Defaults"], ...(admin ? [["people", "People"] as [Section, string]] : []), ["orgs", "Organizations"]];
  return (
    <div className="screen admin-screen" data-testid="admin-screen">
      <div className="screen-head">
        <h2>Admin</h2>
        <div className="seg" role="tablist">
          {tabs.map(([id, label]) => <button key={id} role="tab" aria-selected={section === id} className={section === id ? "on" : ""} onClick={() => setSection(id)} data-testid={`admin-${id}`}>{label}</button>)}
        </div>
      </div>
      {section === "defaults" && (
        <>
          <div className="row wrap" data-testid="defaults-scopes">
            <span className="faint">Defaults for</span>
            {scopes.map((x) => <button key={x.scope} type="button" className={`chip ${on.scope === x.scope ? "on" : ""}`} title={x.tip} onClick={() => setScope(x.scope)} data-testid={`defaults-${x.scope}`}>{x.name}</button>)}
            <Help testid="help-defaults"><span className="help-p">A project starts from these and follows them when they change, until it sets a value of its own. A project of an organization uses the organization's defaults; your own projects use yours; both fall back to this hub's.</span></Help>
          </div>
          <ConfigurationScreen key={on.scope} project="" me={me} versions={[]} environments={[]} defaults={{ scope: on.scope, name: on.name }} />
        </>
      )}
      {section === "people" && admin && <People user={user} />}
      {section === "orgs" && <Orgs orgs={orgs} user={user} onChanged={load} />}
    </div>
  );
}

function People({ user }: { user: string }) {
  const toast = useToast();
  const [rows, setRows] = useState<Account[] | null>(null);
  const [open, setOpen] = useState<boolean | null>(null);
  const [f, setF] = useState({ username: "", display_name: "", password: "" });
  const load = () => {
    api.allUsers().then(setRows).catch((e) => toast("error", msg(e)));
    api.scopeSettings("app").then((s) => setOpen(s.resolved?.open_registration?.value === true)).catch(() => {});
  };
  useEffect(() => { load(); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const act = (p: Promise<unknown>, done: string) => p.then(() => { toast("success", done); load(); }).catch((e) => toast("error", msg(e)));
  const ok = /^[a-z][a-z0-9._-]{1,39}$/.test(f.username) && f.password.length >= 8;
  return (
    <>
      <div className="card">
        <label className="toggle"><input type="checkbox" checked={open === true} disabled={open === null} data-testid="open-registration"
          onChange={(e) => act(api.setSetting("app", "open_registration", e.target.checked), e.target.checked ? "Anyone who can reach this hub can sign up" : "Sign-up is closed")} />
          <span><b>Anyone who can reach this hub can sign up</b></span></label>
        <p className="faint" style={{ margin: "4px 0 0" }}>Off: only a system admin adds accounts, below.</p>
      </div>
      <table className="releases-table" data-testid="people-table">
        <thead><tr><th>Sign-in name</th><th>Name</th><th>Role on this hub</th><th>Added</th><th /></tr></thead>
        <tbody>
          {rows?.map((u) => (
            <tr key={u.key} data-testid={`account-${u.key}`}>
              <td className="mono">{u.key}</td>
              <td>{u.display_name}{u.key === user && <span className="faint"> · you</span>}{u.disabled && <span className="badge fail" style={{ marginLeft: 8 }}>blocked</span>}</td>
              <td>
                <select className="input" style={{ width: "auto" }} value={u.is_admin ? "admin" : "member"} disabled={u.disabled} aria-label={`Role of ${u.display_name}`} data-testid={`account-role-${u.key}`}
                  onChange={(e) => {
                    const up = e.target.value === "admin";
                    if (window.confirm(up ? `Make ${u.display_name} a system admin? They can then manage every account and this hub's defaults.` : `${u.key === user ? "Stop being" : `Take away ${u.display_name}'s role as`} a system admin?`)) act(api.setUserAdmin(u.key, up), "Saved");
                  }}>
                  <option value="member">member</option><option value="admin">system admin</option>
                </select>
              </td>
              <td><When at={u.created_at} /></td>
              <td>{u.key !== user && <button className="btn sm ghost-btn" data-testid={`account-block-${u.key}`}
                onClick={() => (u.disabled || window.confirm(`Block ${u.display_name}? They are signed out at once, and so are their agents. Nothing they made is removed.`)) && act(api.setUserDisabled(u.key, !u.disabled), u.disabled ? "Let in again" : "Blocked")}>{u.disabled ? "Unblock" : "Block"}</button>}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <form className="card form" autoComplete="off" data-testid="account-add" onSubmit={(e) => { e.preventDefault(); if (ok) act(api.addUser(f).then(() => setF({ username: "", display_name: "", password: "" })), `Added ${f.username}`); }}>
        <b>Add a person</b>
        <div className="row wrap">
          <input className="input" style={{ width: 190 }} placeholder="Sign-in name, e.g. ann" value={f.username} onChange={(e) => setF({ ...f, username: e.target.value.toLowerCase() })} name="kh-new-user" autoComplete="off" data-testid="account-username" />
          <input className="input" style={{ width: 190 }} placeholder="Name" value={f.display_name} onChange={(e) => setF({ ...f, display_name: e.target.value })} name="kh-new-name" autoComplete="off" data-testid="account-name" />
          <input className="input" style={{ width: 230 }} type="password" placeholder="First password (8 or more)" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} name="kh-new-pass" autoComplete="new-password" data-testid="account-password" />
          <button className="btn primary" disabled={!ok} data-testid="account-add-go">Add</button>
        </div>
        <span className="faint">Give them the password yourself; they change it under their name, Security. What they may do in a project is set on that project's Users box.</span>
      </form>
    </>
  );
}

function Orgs({ orgs, user, onChanged }: { orgs: Json[]; user: string; onChanged: () => void }) {
  const toast = useToast();
  const [name, setName] = useState("");
  return (
    <>
      {!orgs.length && <p className="faint" data-testid="orgs-empty">You are in no organization. Make one to own projects together and to share defaults between them.</p>}
      {orgs.map((o) => <Org key={o._key} o={o} user={user} onChanged={onChanged} />)}
      <form className="row" autoComplete="off" onSubmit={(e) => { e.preventDefault(); if (name.trim()) api.createOrg(name.trim()).then(() => { toast("success", `Created ${name.trim()}`); setName(""); onChanged(); }).catch((x) => toast("error", msg(x))); }}>
        <input className="input" style={{ width: 280 }} placeholder="New organization name" value={name} onChange={(e) => setName(e.target.value)} name="kh-admin-org" autoComplete="off" data-testid="org-name" />
        <button className="btn" disabled={!name.trim()} data-testid="org-create">Create organization</button>
      </form>
    </>
  );
}

function Org({ o, user, onChanged }: { o: Json; user: string; onChanged: () => void }) {
  const toast = useToast();
  const [members, setMembers] = useState<Json[]>([]);
  const [all, setAll] = useState<{ key: string; display_name: string }[]>([]);
  const [who, setWho] = useState("");
  const load = () => { api.orgMembers(o._key).then(setMembers).catch(() => {}); api.users().then(setAll).catch(() => {}); };
  useEffect(() => { load(); }, [o._key]); // eslint-disable-line react-hooks/exhaustive-deps
  const admin = o.role === "admin";
  const act = (p: Promise<unknown>, done: string) => p.then(() => { toast("success", done); load(); onChanged(); }).catch((e) => toast("error", msg(e)));
  const free = all.filter((u) => !members.some((m) => m.user === u.key));
  return (
    <div className="card" data-testid={`org-${o._key}`}>
      <div className="row"><b>{o.name}</b><span className="faint">members can edit its projects; admins also change their configuration, its defaults and its members</span></div>
      {members.map((m) => (
        <div key={m.user} className="row" style={{ marginTop: 6 }} data-testid={`org-member-${m.user}`}>
          <span>{m.display_name}{m.user === user && <span className="faint"> · you</span>}</span><span className="spacer" />
          <select className="input" style={{ width: "auto" }} value={m.role} disabled={!admin} aria-label={`Role of ${m.display_name}`} onChange={(e) => act(api.setOrgMember(o._key, m.user, e.target.value), "Saved")}>
            <option value="member">member</option><option value="admin">admin</option>
          </select>
          {admin && <button className="btn sm ghost-btn" onClick={() => window.confirm(`Remove ${m.display_name} from ${o.name}?`) && act(api.removeOrgMember(o._key, m.user), "Removed")}>Remove</button>}
        </div>
      ))}
      {admin && free.length > 0 && (
        <div className="row" style={{ marginTop: 10 }}>
          <select className="input" style={{ width: 240 }} value={who} onChange={(e) => setWho(e.target.value)} aria-label="Who to add" data-testid={`org-add-${o._key}`}>
            <option value="">Add a person…</option>{free.map((u) => <option key={u.key} value={u.key}>{u.display_name}</option>)}
          </select>
          <button className="btn sm" disabled={!who} onClick={() => act(api.setOrgMember(o._key, who, "member"), "Added").then(() => setWho(""))}>Add</button>
        </div>
      )}
    </div>
  );
}
