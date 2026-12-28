// Release labels in the UI (build spec H-17, B4.6, B4.7). The server owns the rules: it fills
// and saves the numbers, computes the label and orders the list (`kodehub_core::semver`,
// `kodehub_store::releases::fill_label`). This module only previews the label a new release
// will get, with the same rules, so the form can show it before the release is created.
import type { Release } from "./api";

export interface LabelNumbers { major?: number; minor?: number; patch?: number; prerelease?: string; build_metadata?: string }
type Label = { major: number; minor: number; patch: number; prerelease?: string | null };

const isNum = (s: string) => /^\d+$/.test(s);

function comparePrerelease(a: string, b: string): number {
  const x = a.split("."), y = b.split(".");
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    if (x[i] === undefined) return -1;
    if (y[i] === undefined) return 1;
    if (x[i] === y[i]) continue;
    const xn = isNum(x[i]), yn = isNum(y[i]);
    if (xn && yn) return Number(x[i]) - Number(y[i]);
    if (xn !== yn) return xn ? -1 : 1;
    return x[i] < y[i] ? -1 : 1;
  }
  return 0;
}

/** Semantic-versioning precedence: negative when `a` comes before `b`. Build metadata is ignored. */
export function compareReleases(a: Label, b: Label): number {
  const d = a.major - b.major || a.minor - b.minor || a.patch - b.patch;
  if (d) return d;
  if (!a.prerelease && !b.prerelease) return 0;
  if (!a.prerelease) return 1;
  if (!b.prerelease) return -1;
  return comparePrerelease(a.prerelease, b.prerelease);
}

/** The label a new release gets when only `given` is filled in (the server decides; this previews). */
export function nextLabel(existing: Label[], given: LabelNumbers = {}): string {
  const prev = existing.reduce<Label | null>((m, r) => (m && compareReleases(m, r) >= 0 ? m : r), null);
  const major = given.major ?? prev?.major ?? 0;
  const minor = given.minor ?? (prev ? (prev.major === major ? prev.minor : 0) : given.major !== undefined ? 0 : 1);
  const line = existing.filter((r) => r.major === major && r.minor === minor).map((r) => r.patch + 1);
  const patch = given.patch ?? (line.length ? Math.max(...line) : 0);
  const pre = given.prerelease?.trim();
  const build = given.build_metadata?.trim();
  return `${major}.${minor}.${patch}${pre ? `-${pre}` : ""}${build ? `+${build}` : ""}`;
}

/** How a release is shown: its label, and its human name when it has one. */
export const releaseTitle = (r: Pick<Release, "label" | "name">) => (r.name ? `${r.label} · ${r.name}` : r.label);

/** A whole label as typed: major.minor.patch, with an optional pre-release suffix and build. */
export function parseLabel(text: string): { major: number; minor: number; patch: number; prerelease?: string; build_metadata?: string } | null {
  const m = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/.exec(text.trim());
  return m && { major: +m[1], minor: +m[2], patch: +m[3], ...(m[4] ? { prerelease: m[4] } : {}), ...(m[5] ? { build_metadata: m[5] } : {}) };
}
