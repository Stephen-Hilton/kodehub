// Creating on the Design graph with as few clicks as possible (UI review 3.1). Right-click,
// control-click or a two-finger click on a node opens a menu of what can be done to it: add a
// child, a test, a requirement or a use case, or connect it to another node. On the empty
// background the menu adds a context. Each choice opens a small form next to the node.
import type { Core, EventObject, NodeSingular } from "cytoscape";
import { useEffect, useRef, useState } from "react";
import { api, localKey, type BuildTargets, type Inherited, type Json, type MapNode } from "../lib/api";
import { Help } from "./Help";
import { HealthPill, Hint, LbTitle } from "./ui";
import { DESIGN_LABEL } from "../lib/labels";
import { Popover } from "./NodeOverlays";
import { TestScheduleSection } from "./TestSchedule";
import { useToast } from "./Toasts";

export type DesignAction = "add_child" | "add_context" | "add_test" | "add_code" | "add_requirement" | "add_use_case" | "connect" | "open_use_case" | "change_parent" | "add_from_template";

/** The level's name as a title says it (9.1). */
const LEVEL_NAME: Record<string, string> = { context: "Context", container: "Container", component: "Component", symbol: "Code", use_case: "Use case" };
const CHILD_TIP: Record<string, string> = {
  context: "A deployable part of this context: a service, a library or an app. It holds components.",
  container: "A part of this container with one job. It holds the code.",
};

const CHILD: Record<string, { level: string; label: string } | undefined> = {
  context: { level: "container", label: "Add a container" },
  container: { level: "component", label: "Add a component" },
};

/** Design-level relationships a person may remove (code edges change only through proposals). */
const REMOVABLE = new Set(["interacts_with", "exercises"]);

interface Menu { x: number; y: number; node: MapNode | null; edge?: { kind: string; source: string; target: string } }
/** `x`, `y`: where the form opens. For a form about a node that is just right of the node, and
 *  `nodeLeft` is the node's left edge, so the form never covers it (C2.5). */
export interface FormState { action: DesignAction; node: MapNode | null; x: number; y: number; nodeLeft?: number }

export function DesignMenu({ cy, nodes, disabled, onForm, onChanged, onConnectChange }: {
  cy: Core | null; nodes: MapNode[]; disabled?: boolean; onForm: (f: FormState) => void; onChanged: () => void;
  onConnectChange?: (connecting: boolean) => void;
}) {
  const toast = useToast();
  const [menu, setMenu] = useState<Menu | null>(null);
  const [connect, setConnect] = useState<{ from: MapNode; label: string } | null>(null);
  const byId = useRef(new Map<string, MapNode>());
  byId.current = new Map(nodes.map((n) => [n.id, n]));
  const connectRef = useRef(connect);
  connectRef.current = connect;
  useEffect(() => { onConnectChange?.(!!connect); }, [connect, onConnectChange]);
  const disabledRef = useRef(disabled);
  disabledRef.current = disabled;

  useEffect(() => {
    if (!cy) return;
    const box = () => (cy.container() as HTMLElement).getBoundingClientRect();
    const open = (e: EventObject) => {
      if (disabledRef.current) return;
      const t = e.target;
      const oe = e.originalEvent as MouseEvent | undefined;
      const b = box();
      const x = oe?.clientX ?? b.left + e.renderedPosition.x;
      const y = oe?.clientY ?? b.top + e.renderedPosition.y;
      if (t === cy) { setMenu({ x, y, node: null }); return; }
      if (t.isEdge?.()) {
        const kind = t.data("kind");
        if (REMOVABLE.has(kind)) setMenu({ x, y, node: null, edge: { kind, source: t.data("source"), target: t.data("target") } });
        return;
      }
      const n = byId.current.get(t.id());
      if (!n || n.ghost) return;
      setMenu({ x, y, node: n });
    };
    const tap = (e: EventObject) => {
      const oe = e.originalEvent as MouseEvent | undefined;
      const c = connectRef.current;
      if (c && e.target !== cy && e.target.isNode?.()) {
        const to = byId.current.get((e.target as NodeSingular).id());
        if (to && to.id !== c.from.id) {
          const coll = c.from.level === "use_case" ? "exercises" : "interacts_with";
          api.createEdge(coll, c.from.id, to.id, c.label.trim() ? { label: c.label.trim() } : {})
            .then(() => { toast("success", `${c.from.label} → ${to.label}`); onChanged(); })
            .catch((err) => toast("error", err.message));
        }
        setConnect(null);
        return;
      }
      // control-click on a Mac is a right-click
      if (oe?.ctrlKey) open(e);
    };
    cy.on("cxttap", open);
    cy.on("tap", tap);
    const el = cy.container() as HTMLElement;
    const noNative = (ev: Event) => ev.preventDefault();
    el.addEventListener("contextmenu", noNative);
    return () => { cy.off("cxttap", open); cy.off("tap", tap); el.removeEventListener("contextmenu", noNative); };
  }, [cy, toast, onChanged]);

  useEffect(() => {
    if (!menu && !connect) return;
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") { setMenu(null); setConnect(null); } };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [menu, connect]);

  const pick = (action: DesignAction) => {
    if (!menu) return;
    const { x, y, node } = menu;
    setMenu(null);
    if (action === "connect" && node) { setConnect({ from: node, label: "" }); return; }
    onForm({ action, node, x, y });
  };

  const n = menu?.node;
  const items: { action: DesignAction; label: string; hint?: string }[] = [];
  if (menu && !n && !menu.edge) items.push({ action: "add_context", label: "Add a context", hint: "a broad business area" });
  if (menu && !n && !menu.edge) items.push({ action: "add_from_template", label: "Add from template…", hint: "link or copy saved ones" });
  if (n && n.level === "use_case") {
    items.push({ action: "open_use_case", label: "Open the use case" });
    items.push({ action: "connect", label: "Connect to a node it exercises…" });
  } else if (n?.linked) {
    // linked from a template (D-184): read-only; only its root can be given a parent
    if (n.linked.root) items.push({ action: "change_parent", label: "Change parent…", hint: "then drag it into its new box" });
  } else if (n) {
    const child = CHILD[n.level];
    if (child) items.push({ action: "add_child", label: child.label });
    if (n.level === "component") items.push({ action: "add_code", label: "Add code", hint: "an agent writes it" });
    items.push({ action: "add_test", label: "Add a test", hint: "a test author agent writes it" });
    if (n.level !== "symbol" || n.kind !== "test") {
      items.push({ action: "add_requirement", label: "Add a requirement", hint: "business or technical" });
      items.push({ action: "add_use_case", label: "Add a use case" });
    }
    items.push({ action: "connect", label: "Connect to another node…" });
    // D-183: the next drag moves it between boxes (or out of every box)
    if (n.level !== "context" && n.level !== "project" && n.kind !== "test" && !n.ghost)
      items.push({ action: "change_parent", label: "Change parent…", hint: "then drag it into its new box" });
  }

  return (
    <>
      {menu && (
        <>
          <div className="ctx-backdrop" onMouseDown={() => setMenu(null)} onContextMenu={(e) => { e.preventDefault(); setMenu(null); }} />
          <div className="ctx-menu glass" style={{ left: Math.min(menu.x, window.innerWidth - 240), top: Math.min(menu.y, window.innerHeight - 40 - items.length * 34) }}
            role="menu" data-testid="design-menu">
            <div className="ctx-title">{n ? n.label : menu.edge ? "Relationship" : DESIGN_LABEL}</div>
            {items.map((it) => (
              <button key={it.action} role="menuitem" className="ctx-item" onClick={() => pick(it.action)} data-testid={`menu-${it.action}`}>
                <span>{it.label}</span>{it.hint && <span className="faint">{it.hint}</span>}
              </button>
            ))}
            {menu.edge && (
              <button role="menuitem" className="ctx-item danger" data-testid="menu-remove-edge" onClick={() => {
                const ed = menu.edge!;
                setMenu(null);
                api.deleteEdge(ed.kind, ed.source, ed.target).then(() => { toast("success", "Relationship removed"); onChanged(); }).catch((e) => toast("error", e.message));
              }}>Remove this relationship</button>
            )}
          </div>
        </>
      )}
      {connect && (
        <div className="connect-banner glass" data-testid="connect-banner">
          <span>Click the node to connect <b>{connect.from.label}</b> to</span>
          {connect.from.level !== "use_case" && (
            <input className="input" placeholder="label, e.g. reads orders from (optional)" value={connect.label} autoFocus
              onChange={(e) => setConnect({ ...connect, label: e.target.value })} data-testid="connect-label" name="kh-edge-label" autoComplete="off" />
          )}
          <button className="btn sm ghost-btn" onClick={() => setConnect(null)}>Cancel</button>
        </div>
      )}
    </>
  );
}

/** The small form for a menu choice, next to the node. */
export function DesignForm({ f, onClose, onDone, onOpenRequirement }: {
  f: FormState; onClose: () => void; onDone: () => void; onOpenRequirement: (key: string) => void;
}) {
  const toast = useToast();
  const [name, setName] = useState("");
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const n = f.node;
  const child = n ? CHILD[n.level] : undefined;
  const run = async (fn: () => Promise<void>) => {
    setBusy(true);
    try { await fn(); onDone(); onClose(); } catch (e) { toast("error", (e as Error).message); } finally { setBusy(false); }
  };
  if (f.action === "add_requirement" && n) return <AddRequirement node={n} x={f.x} y={f.y} nodeLeft={f.nodeLeft} onClose={onClose} onDone={onDone} onOpenRequirement={onOpenRequirement} />;
  const title = {
    add_context: "New context", add_child: child?.label ?? "Add", add_test: `A test for ${n?.label}`, add_code: `Code in ${n?.label}`,
    add_use_case: `A use case for ${n?.label}`, add_requirement: "", connect: "", open_use_case: "", change_parent: "", add_from_template: "",
  }[f.action];
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    if (f.action === "add_context" || f.action === "add_child") {
      const level = f.action === "add_context" ? "context" : child!.level;
      return run(async () => { await api.createDesignNode({ level, name, parent: n?.id ?? null, description: text }); toast("success", `Added ${name}`); });
    }
    if (f.action === "add_test") {
      return run(async () => {
        await api.createWorkItem({ agent_type: "test_author", kind: "write_test", target: n!.id, task: { description: text } });
        toast("success", "Queued for the test author agent");
      });
    }
    if (f.action === "add_code") {
      return run(async () => {
        await api.createWorkItem({ agent_type: "coding", kind: "add_code", target: n!.id, task: { description: text } });
        toast("success", "Queued for a coding agent");
      });
    }
    if (f.action === "add_use_case") {
      return run(async () => { await api.createUseCase({ name, description: text, nodes: [n!.id] }); toast("success", `Use case “${name}” added as a draft`); });
    }
  };
  const named = f.action === "add_context" || f.action === "add_child" || f.action === "add_use_case";
  return (
    <Popover x={f.x} y={f.y} nodeLeft={f.nodeLeft} width={360} onClose={onClose} testid={`form-${f.action}`}>
      <form onSubmit={submit} autoComplete="off">
        <div className="pop-head"><b>{title}</b></div>
        <div className="pop-body">
          {named && (
            <label className="form-field"><span className="label">{f.action === "add_use_case" ? "A user…" : "Name"}</span>
              <input className="input" autoFocus required value={name} onChange={(e) => setName(e.target.value)} data-testid="design-name" name="kh-design-name"
                placeholder={f.action === "add_use_case" ? "What a user does, e.g. 'checks out a full basket'" : f.action === "add_context" ? "A business area, e.g. 'Payments'" : f.action === "add_child" && child?.level === "container" ? "A deployable unit, e.g. 'checkout-service'" : f.action === "add_child" && child?.level === "component" ? "A part with one job, e.g. 'basket-pricing'" : "A short name"} /></label>
          )}
          <label className="form-field"><span className="label">{f.action === "add_use_case" ? "…and expects" : named ? "Description (optional)" : "What should it do or prove?"}</span>
            <textarea className="textarea" rows={3} autoFocus={!named} required={!named} value={text} onChange={(e) => setText(e.target.value)} data-testid="design-text" name="kh-design-text"
              placeholder={f.action === "add_test" ? "What the test proves, e.g. 'an empty basket cannot be checked out'" : f.action === "add_code" ? "What the code does, e.g. 'a function that totals the basket with tax'" : f.action === "add_use_case" ? "What the user sees, e.g. 'an order number and a receipt by e-mail'" : "What it is for, e.g. 'Takes payments and refunds; never stores card numbers'"} /></label>
          {(f.action === "add_test" || f.action === "add_code") && <div className="faint" style={{ fontSize: 12 }}>Agents write {f.action === "add_test" ? "tests" : "code"}; this queues the work with your description.</div>}
        </div>
        <div className="pop-foot"><span className="spacer" /><button className="btn sm ghost-btn" type="button" onClick={onClose}>Cancel</button>
          <button className="btn sm primary" disabled={busy} data-testid="design-submit">{f.action === "add_test" || f.action === "add_code" ? "Queue it" : "Add"}</button></div>
      </form>
    </Popover>
  );
}

/** Add a business or technical requirement to a node (from the menu or the requirement pill). */
export function AddRequirement({ node, x, y, nodeLeft, onClose, onDone, onOpenRequirement, inline }: {
  node: MapNode; x: number; y: number; nodeLeft?: number; onClose: () => void; onDone: () => void; onOpenRequirement: (key: string) => void; inline?: boolean;
}) {
  const toast = useToast();
  const [kind, setKind] = useState<"business" | "technical">("business");
  const [title, setTitle] = useState("");
  const [statement, setStatement] = useState("");
  const [busy, setBusy] = useState(false);
  const save = async (e: React.FormEvent, more: boolean) => {
    e.preventDefault();
    setBusy(true);
    try {
      const r = (await api.createRequirement({ title, statement, kind, applies_to: [node.id] })) as Json;
      toast("success", `Requirement added to ${node.label}`);
      onDone();
      if (more) onOpenRequirement(r._key); else onClose();
    } catch (err) { toast("error", (err as Error).message); } finally { setBusy(false); }
  };
  const body = (
    <form onSubmit={(e) => save(e, false)} autoComplete="off" data-testid="add-requirement">
      <div className="pop-head"><b>New requirement · {node.label}</b></div>
      <div className="pop-body">
        <div className="seg-inline" role="radiogroup" aria-label="Kind">
          {(["business", "technical"] as const).map((k) => (
            <button type="button" key={k} className={`chip ${kind === k ? "on" : ""}`} aria-pressed={kind === k} onClick={() => setKind(k)} data-testid={`req-kind-${k}`}>{k}</button>
          ))}
        </div>
        <label className="form-field"><span className="label">Title</span>
          <input className="input" autoFocus required value={title} onChange={(e) => setTitle(e.target.value)} data-testid="req-title" name="kh-req-title" placeholder="A short name, e.g. 'Orders are never lost'" /></label>
        <label className="form-field"><span className="label">Statement</span>
          <textarea className="textarea" rows={3} required value={statement} onChange={(e) => setStatement(e.target.value)} data-testid="req-statement" name="kh-req-statement"
            placeholder="What must be true, e.g. 'Once checkout confirms an order, it survives the loss of any one machine.'" /></label>
      </div>
      <div className="pop-foot"><span className="spacer" />
        <button className="btn sm ghost-btn" type="button" disabled={busy || !title || !statement} onClick={(e) => save(e, true)} title="Save, then add examples and edge cases">Save and add detail</button>
        <button className="btn sm primary" disabled={busy} data-testid="req-add">Add</button></div>
    </form>
  );
  if (inline) return body;
  return <Popover x={x} y={y} nodeLeft={nodeLeft} width={380} onClose={onClose} testid="form-add_requirement">{body}</Popover>;
}

const PLATFORMS = ["linux", "macos", "windows"] as const;

/** Where an inherited value comes from, in words. */
function fromWhere(node: MapNode, source: string | null | undefined, via: string | null | undefined): string {
  if (!source) return "not set anywhere";
  if (source === node.id || via === "self") return "set on this node";
  const [coll, key] = source.split("/");
  const kind = via === "cluster" ? "the installation" : via === "hub" ? `the hub ${key}` : `the ${coll.replace(/s$/, "")} ${localKey(key ?? source)}`;
  return `inherited from ${kind}`;
}

/** The inherited properties a person sets on a context, container or component (build spec
 *  N-5, H-28): its colour, and for a container or component the platforms it is built for.
 *  Each shows the value in force and where it comes from; clearing it inherits again. */
function NodeInherited({ node, onChanged }: { node: MapNode; onChanged: () => void }) {
  const toast = useToast();
  const [inh, setInh] = useState<Inherited | null>(null);
  const [bt, setBt] = useState<BuildTargets | null>(null);
  const [pick, setPick] = useState("#3b82f6");
  const [targets, setTargets] = useState<string[]>([]);
  const builds = node.level === "container" || node.level === "component";
  const load = () => {
    api.inherited(node.id).then((v) => { setInh(v); const c = v.properties?.color?.value; if (typeof c === "string" && /^#[0-9a-f]{6}$/i.test(c)) setPick(c); }).catch(() => setInh(null));
    if (builds) api.buildTargets(node.id).then((v) => { setBt(v); setTargets(v.build_targets ?? []); }).catch(() => setBt(null));
  };
  useEffect(load, [node.id]); // eslint-disable-line react-hooks/exhaustive-deps
  const act = (fn: () => Promise<unknown>, done: string) => fn().then(() => { toast("success", done); load(); onChanged(); }).catch((e) => toast("error", (e as Error).message));
  const color = inh?.properties?.color;
  const own = !!color && color.value != null && !color.inherited;
  const sameTargets = bt && [...targets].sort().join() === [...(bt.build_targets ?? [])].sort().join() && !bt.inherited;
  return (
    <div className="col" style={{ gap: 6 }} data-testid="node-inherited">
      <div className="node-inh" data-testid="node-color">
        <div className="setting-label">Colour <Help testid="help-node-color"><span className="help-p">Tints this node on the graph. A node with no colour of its own takes the colour of what contains it (a component its container's, a container its context's, a context the project's). Default: none, the standard look. Set one to tell areas apart at a glance; clear it to inherit again.</span></Help></div>
        <div className="row" style={{ gap: 6 }}>
          <span className="color-swatch" data-testid="node-color-swatch" data-color={typeof color?.value === "string" ? color.value : ""} style={{ background: typeof color?.value === "string" ? color.value : "transparent" }} />
          <span className="faint" data-testid="node-color-source">{typeof color?.value === "string" ? `${color.value} · ` : ""}{fromWhere(node, color?.source, color?.via)}</span>
        </div>
        <div className="row" style={{ gap: 6 }}>
          <input type="color" value={pick} onChange={(e) => setPick(e.target.value)} data-testid="node-color-input" name="kh-node-color" aria-label="Colour" />
          <button type="button" className="btn sm" data-testid="node-color-set" onClick={() => act(() => api.setInherited(node.id, "color", pick), `${node.label} is ${pick}`)}>Set</button>
          <button type="button" className="btn sm ghost-btn" disabled={!own} data-testid="node-color-clear" title="Remove this node's own colour, so it inherits again"
            onClick={() => act(() => api.setInherited(node.id, "color"), `${node.label} inherits its colour again`)}>Clear</button>
        </div>
      </div>
      {builds && (
        <div className="node-inh" data-testid="node-build-targets">
          <div className="setting-label">Build targets <Help testid="help-node-build-targets"><span className="help-p">The platforms this compiled {node.level} is built for. A release is complete only when the build and tests pass on every platform listed. A component with no list of its own takes its container's. Default: none, which builds for the worker's own platform only. Interpreted code (Python) is not built, so it has no targets.</span></Help></div>
          {bt?.source === "interpreted" ? <span className="faint" data-testid="node-build-targets-source">interpreted code: nothing to build</span> : (
            <>
              <div className="row" style={{ gap: 10 }}>
                {PLATFORMS.map((p) => (
                  <label key={p} className="row" style={{ gap: 4 }}>
                    <input type="checkbox" checked={targets.includes(p)} data-testid={`node-build-target-${p}`} name={`kh-build-target-${p}`}
                      onChange={(e) => setTargets(e.target.checked ? [...targets, p] : targets.filter((t) => t !== p))} />{p}
                  </label>
                ))}
              </div>
              <span className="faint" data-testid="node-build-targets-source">{bt?.build_targets?.length ? `${bt.build_targets.join(", ")} · ${fromWhere(node, bt.source, bt.inherited ? bt.via ?? "contains" : "self")}` : "none declared"}</span>
              <div className="row" style={{ gap: 6 }}>
                <button type="button" className="btn sm" disabled={!!sameTargets || targets.length === 0} data-testid="node-build-targets-save"
                  onClick={() => act(() => api.setBuildTargets(node.id, PLATFORMS.filter((p) => targets.includes(p))), `${node.label} builds for ${targets.join(", ")}`)}>Save</button>
                <button type="button" className="btn sm ghost-btn" disabled={!bt || bt.inherited || !(bt.build_targets?.length)} data-testid="node-build-targets-clear" title="Remove this node's own list, so it takes its container's"
                  onClick={() => act(() => api.setBuildTargets(node.id, null), `${node.label} inherits its build targets again`)}>Clear</button>
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}

/** A context, container or component, opened in an overlay next to it (build spec C2.5): its
 *  description is edited here, and the same actions as its right-click menu are one click away. */
export function DesignNodeBody({ node, onChanged, onAction }: { node: MapNode; onChanged: () => void; onAction: (a: DesignAction) => void }) {
  const toast = useToast();
  const [text, setText] = useState(node.description ?? "");
  const [busy, setBusy] = useState(false);
  useEffect(() => { setText(node.description ?? ""); }, [node.id, node.description]);
  const child = CHILD[node.level];
  const [collection, key] = node.id.split("/");
  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      await api.patchNode(collection, key, { description: text });
      toast("success", `${node.label} saved`);
      onChanged();
    } catch (err) { toast("error", (err as Error).message); } finally { setBusy(false); }
  };
  return (
    <form onSubmit={save} autoComplete="off" data-testid={`design-node-${node.level}`}>
      {/* "Context: Authentication": the type is in the title and its icon, not only a colour (9.1) */}
      <div className="pop-head">
        <LbTitle icon={node.level} type={LEVEL_NAME[node.level] ?? node.level} name={node.label} testid="design-node-title"
          pills={<HealthPill status={node.health} />} />
      </div>
      <div className="pop-body">
        <label className="form-field"><span className="label">Description</span>
          <textarea className="textarea" rows={3} value={text} onChange={(e) => setText(e.target.value)} data-testid="design-node-description" name="kh-design-description"
            placeholder="What this part is for. Agents read it when they plan and build what is inside." /></label>
        <NodeInherited node={node} onChanged={onChanged} />
        <div className="row wrap" style={{ gap: 6, flexWrap: "wrap" }}>
          {/* only what belongs at this level (9.11): a context holds containers, a container
              components and their integration tests, a component code and its tests */}
          {child && <Hint tip={CHILD_TIP[node.level]}><button type="button" className="btn sm" onClick={() => onAction("add_child")} data-testid="node-add_child">{child.label}</button></Hint>}
          {node.level === "component" && <Hint tip="A function, method or type inside this component. Describe what it must do; a coding agent writes it."><button type="button" className="btn sm" onClick={() => onAction("add_code")} data-testid="node-add_code">Add code</button></Hint>}
          {node.level !== "context" && (
            <Hint tip={node.level === "container" ? "A test of how this container's components work together." : "A test of this component's code. A test-writing agent writes it from what you describe."}>
              <button type="button" className="btn sm" onClick={() => onAction("add_test")} data-testid="node-add_test">{node.level === "container" ? "Add an integration test" : "Add a test"}</button>
            </Hint>
          )}
          <Hint tip={`A rule this ${LEVEL_NAME[node.level]?.toLowerCase() ?? "part"} and everything inside it must follow. Put it at the lowest level where it applies.`}>
            <button type="button" className="btn sm" onClick={() => onAction("add_requirement")} data-testid="node-add_requirement">Add a requirement</button>
          </Hint>
          <Hint tip="Something a person does with the system and the outcome they expect. Agents work to make use cases pass.">
            <button type="button" className="btn sm" onClick={() => onAction("add_use_case")} data-testid="node-add_use_case">Add a use case</button>
          </Hint>
        </div>
        <div className="faint" style={{ fontSize: 12 }}>Right-click the node for the same menu, and to connect it to another node. Double-click opens or folds what is inside.</div>
        <TestScheduleSection node={node.id} />
      </div>
      <div className="pop-foot"><span className="spacer" />
        <button className="btn sm primary" disabled={busy || text === (node.description ?? "")} data-testid="design-node-save">Save</button></div>
    </form>
  );
}

/** A use case on the Design graph, opened in an overlay (UI review 2.4). */
export function UseCaseBody({ ucKey, tests, onChanged }: { ucKey: string; tests: { id: string; label: string }[]; onChanged: () => void }) {
  const toast = useToast();
  const [uc, setUc] = useState<Json>(null);
  const [pick, setPick] = useState("");
  const load = () => api.useCase(ucKey).then(setUc).catch((e) => toast("error", e.message));
  useEffect(() => { load(); }, [ucKey]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!uc) return <div className="pop-body faint">Loading…</div>;
  const done = () => { load(); onChanged(); };
  const tone = uc.state === "live" ? "pass" : uc.state === "checking" ? "risk" : "";
  return (
    <div data-testid={`uc-${localKey(uc._key)}`}>
      <div className="pop-head"><b>{uc.name}</b><span className={`badge ${tone}`} data-testid={`uc-state-${localKey(uc._key)}`}>{uc.state}</span></div>
      <div className="pop-body">
        {uc.description && <div className="muted">…and expects {uc.description}</div>}
        {uc.check && !uc.check.ok && <div className="signin-error">Architect check: {uc.check.notes}</div>}
        <div className="faint" style={{ fontSize: 12 }}>
          Requirements: {uc.requirements?.map((r: Json) => r.title).join(", ") || "—"} · Expected-outcome tests: {uc.tests?.map((t: Json) => t.name).join(", ") || "none yet"}
        </div>
        <div className="row">
          <select className="input" value={pick} onChange={(e) => setPick(e.target.value)} data-testid={`uc-test-pick-${localKey(uc._key)}`} name="kh-uc-test">
            <option value="">Add an expected-outcome test…</option>
            {tests.map((t) => <option key={t.id} value={t.id}>{t.label}</option>)}
          </select>
          <button className="btn sm" disabled={!pick} data-testid={`uc-test-add-${localKey(uc._key)}`}
            onClick={() => api.linkUseCase(uc._key, "verified_by", pick).then(() => { setPick(""); done(); }).catch((e) => toast("error", e.message))}>Link</button>
        </div>
      </div>
      <div className="pop-foot">
        <span className="faint" style={{ fontSize: 12 }}>Agents work to satisfy use cases, not requirements in a vacuum.</span>
        <span className="spacer" />
        {uc.state === "draft" && (
          <button className="btn sm primary" data-testid={`uc-live-${localKey(uc._key)}`} disabled={!uc.tests?.length} title={uc.tests?.length ? "" : "Add an expected-outcome test first"}
            onClick={() => api.setUseCaseState(uc._key, "live").then(done).catch((e) => toast("error", e.message))}>Go live</button>
        )}
        {uc.state !== "draft" && (
          <button className="btn sm" onClick={() => api.setUseCaseState(uc._key, "draft").then(done).catch((e) => toast("error", e.message))}>Back to draft</button>
        )}
      </div>
    </div>
  );
}
