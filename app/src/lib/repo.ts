// The layout proposed for a repository, as the person changes it before the project is made
// (D-191). The rules are the server's (routes/repositories.rs), which checks them again.
export interface Part { key: string; name: string; description: string; files: string[] }
export interface Box { key: string; name: string; description: string; context: string; components: Part[] }
export interface RepoLayout { name: string; description: string; files: { file: string; code: number; tests: number; language: string }[]; containers: (Omit<Box, "key" | "components"> & { components: Omit<Part, "key">[] })[] }

const slug = (s: string) => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");

export const boxesOf = (l: RepoLayout): Box[] =>
  l.containers.map((c, i) => ({ ...c, key: `c${i}`, components: c.components.map((k, j) => ({ ...k, key: `c${i}-${j}` })) }));

export const patchBox = (l: Box[], key: string, p: Partial<Box>) => l.map((b) => (b.key === key ? { ...b, ...p } : b));
export const patchPart = (l: Box[], key: string, p: Partial<Part>) =>
  l.map((b) => ({ ...b, components: b.components.map((k) => (k.key === key ? { ...k, ...p } : k)) }));

const find = (l: Box[], key: string) => l.flatMap((b) => b.components).find((k) => k.key === key)!;
const without = (l: Box[], key: string) => l.map((b) => ({ ...b, components: b.components.filter((k) => k.key !== key) }));
/** A container that has lost its last component goes: there would be nothing in it. */
const tidy = (l: Box[]) => l.filter((b) => b.components.length);

/** Put a component in another container, or in a new one of its own (`to` null). */
export function movePart(l: Box[], key: string, to: string | null): Box[] {
  const part = find(l, key), from = l.find((b) => b.components.some((k) => k.key === key))!;
  if (to === from.key) return l;
  const rest = without(l, key);
  return tidy(to ? rest.map((b) => (b.key === to ? { ...b, components: [...b.components, part] } : b))
    : [...rest, { key: `n-${key}-${l.length}`, name: `${part.name} container`, description: "", context: from.context, components: [part] }]);
}
/** Join a component into another: its files go there, its own name is dropped. */
export function mergePart(l: Box[], key: string, into: string): Box[] {
  const part = find(l, key);
  return tidy(without(l, key).map((b) => ({ ...b, components: b.components.map((k) => (k.key === into ? { ...k, description: k.description || part.description, files: [...k.files, ...part.files] } : k)) })));
}
/** What stops this layout, by the key of the row it is about. */
export function problems(l: Box[]): Record<string, string> {
  const out: Record<string, string> = {};
  const check = (rows: { key: string; name: string }[], what: string) => {
    const seen = new Set<string>();
    for (const r of rows) {
      const s = slug(r.name);
      if (!s) out[r.key] = `A ${what} needs a name.`;
      else if (seen.has(s)) out[r.key] = `Another ${what} has this name.`;
      seen.add(s);
    }
  };
  check(l, "container");
  check(l.flatMap((b) => b.components), "component");
  for (const b of l) if (!slug(b.context) && !out[b.key]) out[b.key] = "A container needs a context.";
  return out;
}
export const contextsOf = (l: Box[]) => [...new Map(l.map((b) => [slug(b.context), b.context])).values()].filter(Boolean);
