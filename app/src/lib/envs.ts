// Environments and groups of them, as the `environments` setting holds them (D-190; the rules
// are in kodehub-store/src/env_plan.rs, which also refuses what cannot work).
import type { Json } from "./api";

export interface Promotion { from: string; checks: string[]; requires_human_approval?: boolean }
export type Step = "before" | "deploy" | "after";
export interface Env {
  name: string; group?: boolean; in?: string; from: Promotion[]; max_releases?: number; requires_human_approval?: boolean;
  sequence?: "listed" | "rotate" | "together"; reach?: number; required?: number | string[];
  scripts?: Partial<Record<Step, string>>; run_on?: "container" | "own_machine";
}
export const CHECKS: { id: string; label: string; what: string }[] = [
  { id: "build", label: "builds", what: "The release builds for every target." },
  { id: "tests", label: "tests pass", what: "Every test passes, every requirement is met, and no code is without a requirement. Results of unchanged code are reused." },
  { id: "smoke", label: "tests run again", what: "Every test is run again, whatever ran before." },
];
export const STEPS: { id: Step; label: string; what: string }[] = [
  { id: "before", label: "Before", what: "for example: take it out of traffic, back up" },
  { id: "deploy", label: "Deploy", what: "puts the release there" },
  { id: "after", label: "After", what: "for example: check it answers, send traffic to it" },
];

/** The entries, from the API's rows or from the setting itself; an older list is one chain. */
export function envsOf(list: Json[]): Env[] {
  const rows = list.map((e) => e.setup ?? e);
  const old = !rows.some((e) => e.from || e.in || e.group);
  return rows.map((e, i) => {
    const from: Promotion[] = old ? (i ? [{ from: rows[i - 1].name, checks: [e.requires_human_approval ? "smoke" : i === 1 ? "build" : "tests"] }] : []) : e.from ?? [];
    const out: Json = { ...e, from };
    if (out.max_releases == null) delete out.max_releases;
    return out as Env;
  });
}
export const membersOf = (l: Env[], group?: string) => l.filter((e) => e.in === group);
/** Everything in a group, at any depth. */
export const insideOf = (l: Env[], group: string): Env[] => membersOf(l, group).flatMap((e) => [e, ...insideOf(l, e.name)]);
export const depthOf = (l: Env[], e: Env): number => { let d = 0; for (let p = e.in; p; p = l.find((x) => x.name === p)?.in) d++; return d; };
/** Groups before what is in them, in the owner's order. */
export const treeOf = (l: Env[], group?: string): Env[] => membersOf(l, group).flatMap((e) => [e, ...treeOf(l, e.name)]);
export const isEntry = (l: Env[], e: Env): boolean => { for (let x: Env | undefined = e; x; x = l.find((y) => y.name === x!.in)) if (x.from.length) return false; return true; };

/** Short lower-case names read as they always did (DEV); any other is shown as it was written. */
export const envName = (n: string) => (/^[a-z0-9]{1,8}$/.test(n) ? n.toUpperCase() : n);
/** The key of an environment, as the server makes it. */
export const envKey = (n: string) => (/^[A-Za-z0-9_-]*$/.test(n) ? n : n.toLowerCase().replace(/[^a-z0-9_-]/g, "-").split("-").filter(Boolean).join("-"));
export function nameError(l: Env[], n: string): string | null {
  if (!/^[A-Za-z0-9][A-Za-z0-9 _-]{0,39}$/.test(n)) return "Up to 40 letters, digits, spaces, - and _, starting with a letter or digit.";
  return l.some((e) => envKey(e.name).toLowerCase() === envKey(n).toLowerCase()) ? "That name is taken." : null;
}

/** Whether these neighbours are one line, each promoted from the one before. */
const isLine = (l: Env[]) => l.every((e, i) => (i ? e.from.length === 1 && e.from[0].from === l[i - 1].name : !e.from.length));

export function addEnv(l: Env[], name: string, group: boolean, into?: string): Env[] {
  const near = membersOf(l, into);
  const last = near[near.length - 1];
  // stages follow each other; what is in a group stands side by side, unless a line was made of it
  const next = last && isLine(near) && (!into || near.length > 1) ? [{ from: last.name, checks: ["tests"] }] : [];
  return [...l, { name, ...(group ? { group: true } : {}), ...(into ? { in: into } : {}), from: next }];
}
/** Take one out, with what is in it. What was promoted from it now comes from where it came from. */
export function removeEnv(l: Env[], name: string): Env[] {
  const gone = l.find((e) => e.name === name);
  const out = new Set([name, ...insideOf(l, name).map((e) => e.name)]);
  return l.filter((e) => !out.has(e.name)).map((e) => {
    const from = e.from.flatMap((p) => (p.from !== name ? [p] : (gone?.from ?? []).filter((g) => !e.from.some((x) => x.from === g.from)).map((g) => ({ ...p, from: g.from }))));
    const required = Array.isArray(e.required) ? e.required.filter((r) => !out.has(r)) : e.required;
    const c = { ...e, from, required };
    if (Array.isArray(required) && !required.length || required === undefined) delete c.required;
    return c;
  });
}
/** Move one earlier or later among its neighbours; a line of promotions follows the order. */
export function moveEnv(l: Env[], name: string, by: 1 | -1): Env[] {
  const me = l.find((e) => e.name === name)!;
  const near = membersOf(l, me.in);
  const line = isLine(near) && near.length > 1;
  const i = near.indexOf(me), other = near[i + by];
  if (!other) return l;
  let next = l.map((e) => (e === me ? other : e === other ? me : e));
  if (line) {
    const order = membersOf(next, me.in);
    next = next.map((e) => {
      const at = order.indexOf(e);
      if (at < 0) return e;
      return { ...e, from: at ? [{ ...(e.from[0] ?? { checks: ["tests"] }), from: order[at - 1].name }] : [] };
    });
  }
  return next;
}
/** Change one; `undefined` takes a rule off. */
export const patchEnv = (l: Env[], name: string, p: Partial<Env>): Env[] => l.map((e) => (e.name === name ? JSON.parse(JSON.stringify({ ...e, ...p })) : e));

/** The nearest entry, from here outwards, for which `f` gives something. */
export function inherited<T>(l: Env[], e: Env, f: (e: Env) => T | undefined): { value: T; by: string } | null {
  for (let x: Env | undefined = e; x; x = l.find((y) => y.name === x!.in)) { const v = f(x); if (v !== undefined && (v as unknown) !== "") return { value: v, by: x.name }; }
  return null;
}
export const orderText = (e: Env) => ({ listed: "in order", rotate: "taking turns", together: "all at once" })[e.sequence ?? "listed"];
export function requiredText(e: Env): string {
  if (Array.isArray(e.required)) return `${e.required.join(", ")} must succeed`;
  return e.required ? `${e.required} must succeed` : "all must succeed";
}
