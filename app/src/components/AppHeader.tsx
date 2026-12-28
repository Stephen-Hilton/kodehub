// The application's own header (UI improvements 2.1, 2.3, 2.4, 3.x): the logo and name, which
// lead to all projects; whether live updates are connected; and the signed-in person's menu.
// Nothing about any one project is here. "What is Kodehub?" (D-189) is about none, so it is here.
import { useEffect, useRef, useState } from "react";
import { api, session, type Json } from "../lib/api";
import { setTimeZone, timeZone, validTimeZone } from "../lib/health";
import { Logo } from "./icons";
import { useToast } from "./Toasts";
import { DELAY_STOPS, effectiveDelay, Hint, LbTitle, Modal, usePrefs } from "./ui";

export function AppHeader({ me, connected, story, onStory, onAllProjects }: { me: Json; connected: boolean; story: boolean; onStory: () => void; onAllProjects: () => void }) {
  return (
    <header className="banner" data-testid="app-header" data-tauri-drag-region>
      <a className="brand" href="#" onClick={(e) => { e.preventDefault(); onAllProjects(); }} data-testid="brand" title="All projects">
        <Logo />
        <div>
          Kodehub
          <small>mission control</small>
        </div>
      </a>
      <Hint testid="live-status" tip={connected
        ? "Live: this page is connected to the Kodehub service and receives changes the moment they happen (agents' work, test results, other people's edits)."
        : "Offline: the connection to the Kodehub service was lost. The page keeps trying to reconnect; until then what you see may be out of date."}>
        <span className="live" data-testid="live" data-connected={connected ? "true" : "false"}>
          <span className="dot pulse" style={{ background: connected ? "var(--pass)" : "var(--fail)" }} />
          {connected ? "Live" : "Offline"}
        </span>
      </Hint>
      <span className="spacer" />
      <Hint tip="How Kodehub works and why: the ideas behind it, how software is kept, and what people and agents each do.">
        <button className={`btn sm ghost-btn story-btn ${story ? "on" : ""}`} aria-pressed={story} onClick={onStory} data-testid="tab-story">What is Kodehub?</button></Hint>
      <UserMenu me={me} />
    </header>
  );
}

/** The signed-in person's menu (3.2): their settings, their security, and signing out last. */
function UserMenu({ me }: { me: Json }) {
  const [open, setOpen] = useState(false);
  const [dialog, setDialog] = useState<"settings" | "security" | null>(null);
  const [name, setName] = useState<string>(me?.user?.display_name ?? "");
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) setOpen(false); };
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") setOpen(false); };
    document.addEventListener("mousedown", away);
    window.addEventListener("keydown", key);
    return () => { document.removeEventListener("mousedown", away); window.removeEventListener("keydown", key); };
  }, [open]);
  const pick = (d: "settings" | "security") => { setOpen(false); setDialog(d); };
  return (
    <div className="user-menu" ref={ref}>
      <button className="btn ghost-btn user-menu-btn" data-testid="me" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <span className="user-avatar" aria-hidden="true">{(name || "?").slice(0, 1).toUpperCase()}</span>
        <span>{name}</span>
        <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
      </button>
      {open && (
        <div className="menu glass" role="menu" data-testid="user-menu">
          <div className="menu-head"><b>{name}</b><div className="faint">{me?.user?.username}{me?.principal?.is_admin ? " · system admin" : ""}</div></div>
          <button className="menu-item" role="menuitem" onClick={() => pick("settings")} data-testid="menu-settings">Settings</button>
          <button className="menu-item" role="menuitem" onClick={() => pick("security")} data-testid="menu-security">Security</button>
          <div className="menu-sep" />
          <button className="menu-item" role="menuitem" data-testid="sign-out"
            onClick={() => api.logout().finally(() => { session.set(null); session.setProject(null); window.location.reload(); })}>Sign out</button>
        </div>
      )}
      {dialog === "settings" && <SettingsDialog me={me} name={name} onName={setName} onClose={() => setDialog(null)} />}
      {dialog === "security" && <SecurityDialog onClose={() => setDialog(null)} />}
    </div>
  );
}

/** Everything about the person, not about a project (3.2, 3.3, 1.2). */
function SettingsDialog({ me, name, onName, onClose }: { me: Json; name: string; onName: (n: string) => void; onClose: () => void }) {
  const toast = useToast();
  const { prefs, setPrefs } = usePrefs();
  const id = me?.principal?.user ? `users/${me.principal.user}` : null;
  const [draftName, setDraftName] = useState(name);
  const [tz, setTz] = useState<Json>(me?.time_zone ?? null);
  const [tzDraft, setTzDraft] = useState(tz && !tz.inherited && typeof tz.value === "string" ? tz.value : "");
  setTimeZone(tz?.value);
  const own = !!tz && tz.value != null && !tz.inherited;
  const badTz = !!tzDraft.trim() && !validTimeZone(tzDraft.trim());
  const setProp = (property: string, value?: Json) => (id ? api.setAccountInherited(id, property, value) : Promise.reject(new Error("not a person")));
  const saveTz = (value?: string) => setProp("time_zone", value)
    .then((r) => { setTz(r); toast("success", value ? `Times are shown in ${value}` : "Your time zone is inherited again"); })
    .catch((e) => toast("error", (e as Error).message));
  const saveName = () => api.patchMe({ display_name: draftName.trim() })
    .then((u) => { onName(u.display_name); toast("success", "Your name is changed"); })
    .catch((e) => toast("error", (e as Error).message));
  const setTutorial = (on: boolean) => {
    setPrefs({ tutorial: on });
    setProp("tutorial_mode", on ? true : undefined).catch((e) => toast("error", (e as Error).message));
  };
  const delay = effectiveDelay(prefs);
  const stop = Math.max(0, DELAY_STOPS.findIndex((s) => s.ms === delay));
  const setDelay = (i: number) => {
    const ms = DELAY_STOPS[i].ms;
    setPrefs({ delay: ms });
    setProp("hover_help_delay", ms).catch((e) => toast("error", (e as Error).message));
  };
  return (
    <Modal onClose={onClose} testid="settings-dialog" width={520}
      title={<LbTitle name="Settings" sub="Yours alone: they apply in every project, and nobody else sees them." />}>
      <div className="field">
        <label className="field-label" htmlFor="kh-display-name">Display name</label>
        <form className="row" onSubmit={(e) => { e.preventDefault(); if (draftName.trim()) saveName(); }} autoComplete="off">
          <input id="kh-display-name" className="input" value={draftName} onChange={(e) => setDraftName(e.target.value)} data-testid="me-display-name" />
          <button className="btn sm primary" disabled={!draftName.trim() || draftName.trim() === name} data-testid="me-display-name-save">Save</button>
        </form>
        <span className="field-note">How others see you on work, proposals and decisions. Your sign-in name ({me?.user?.username}) does not change.</span>
      </div>
      <div className="field" data-testid="account-pop">
        <span className="field-label">Time zone</span>
        <span className="field-note" data-testid="me-time-zone-now">Exact times are shown in <span className="mono">{timeZone()}</span>{tz?.value == null ? " (this browser's; none is set)" : own ? " (set on your account)" : ` (inherited from ${tz.via === "cluster" ? "the installation" : `the hub ${String(tz.source ?? "").replace("hubs/", "")}`})`}.</span>
        <form className="row" autoComplete="off" onSubmit={(e) => { e.preventDefault(); if (!badTz && tzDraft.trim()) saveTz(tzDraft.trim()); }}>
          <input className={`input ${badTz ? "invalid" : ""}`} style={{ flex: 1 }} placeholder="A zone name, e.g. Europe/Paris or America/New_York" value={tzDraft} onChange={(e) => setTzDraft(e.target.value)} data-testid="me-time-zone" name="kh-time-zone" />
          <button className="btn sm primary" disabled={badTz || !tzDraft.trim()} data-testid="me-time-zone-save">Save</button>
          <button type="button" className="btn sm ghost-btn" disabled={!own} data-testid="me-time-zone-clear" title="Remove your own time zone and inherit it again" onClick={() => saveTz(undefined)}>Clear</button>
        </form>
      </div>
      <div className="field">
        <label className="toggle" data-testid="tutorial-toggle">
          <input type="checkbox" checked={prefs.tutorial} onChange={(e) => setTutorial(e.target.checked)} data-testid="tutorial-mode" />
          <span><b>Tutorial mode</b>: show me what everything means</span>
        </label>
        <span className="field-note">Explained terms are underlined, and their explanation appears a quarter of a second after you point at them (unless you choose another delay below).</span>
      </div>
      <div className="field">
        <span className="field-label">Hover help delay: {DELAY_STOPS[stop].label}</span>
        <div className="stops">
          <input type="range" min={0} max={DELAY_STOPS.length - 1} step={1} value={stop} onChange={(e) => setDelay(Number(e.target.value))}
            aria-label="Hover help delay" aria-valuetext={DELAY_STOPS[stop].label} data-testid="hover-delay" />
          <div className="stops-labels">{DELAY_STOPS.map((s, i) => <span key={s.ms} className={i === stop ? "on" : ""}>{s.label}</span>)}</div>
        </div>
        <span className="field-note">How long the pointer rests on something before its explanation appears. Never: no help on hover (it still appears when you move to it with the keyboard).</span>
      </div>
    </Modal>
  );
}

/** The person's security (3.2): for now, their password. */
function SecurityDialog({ onClose }: { onClose: () => void }) {
  const toast = useToast();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [again, setAgain] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mismatch = !!again && next !== again;
  const short = !!next && next.length < 8;
  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true); setError(null);
    try {
      await api.changePassword(current, next);
      toast("success", "Your password is changed. Your other sessions are signed out.");
      onClose();
    } catch (err) { setError((err as Error).message); } finally { setBusy(false); }
  };
  return (
    <Modal onClose={onClose} testid="security-dialog" width={440} title={<LbTitle name="Security" sub="Change your password. Every other session of yours is signed out; this one stays." />}>
      <form className="modal-body" onSubmit={submit}>
        <label className="field"><span className="field-label">Current password</span>
          <input className="input" type="password" autoComplete="current-password" value={current} onChange={(e) => setCurrent(e.target.value)} data-testid="pw-current" required /></label>
        <label className="field"><span className="field-label">New password</span>
          <input className={`input ${short ? "invalid" : ""}`} type="password" autoComplete="new-password" value={next} onChange={(e) => setNext(e.target.value)} data-testid="pw-new" required />
          <span className="field-note">At least 8 characters.</span></label>
        <label className="field"><span className="field-label">New password again</span>
          <input className={`input ${mismatch ? "invalid" : ""}`} type="password" autoComplete="new-password" value={again} onChange={(e) => setAgain(e.target.value)} data-testid="pw-again" required />
          {mismatch && <span className="field-error">The two new passwords differ.</span>}</label>
        {error && <div className="field-error" data-testid="pw-error">{error}</div>}
        <div className="modal-foot">
          <button type="button" className="btn ghost-btn" onClick={onClose}>Cancel</button>
          <button className="btn primary" disabled={busy || !current || short || mismatch || !next || next !== again} data-testid="pw-save">Change password</button>
        </div>
      </form>
    </Modal>
  );
}
