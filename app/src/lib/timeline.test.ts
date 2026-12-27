import { describe, expect, it } from "vitest";
import { isTime, offered, posOf, releaseWeight, span, step, ticks, timeOf, type Moment } from "./timeline";

const T0 = Date.parse("2026-01-01T00:00:00Z");
const iso = (ms: number) => new Date(T0 + ms).toISOString();
const m = (ms: number, note: string, more: Partial<Moment> = {}): Moment => ({ id: note, at: iso(ms), note, kind: "change", ...more });

describe("timeline", () => {
  it("tells a time from a release", () => {
    expect(isTime(iso(0))).toBe(true);
    expect(isTime("releases/shop.r1")).toBe(false);
    expect(isTime(null)).toBe(false);
  });
  it("turns a time into a place and back", () => {
    const s = span(iso(0), T0 + 100_000, "all");
    expect(posOf(T0 + 25_000, s)).toBe(25);
    expect(timeOf(25, s)).toBe(T0 + 25_000);
    expect(timeOf(140, s)).toBe(T0 + 100_000);
  });
  it("shows a shorter stretch, never from before the start", () => {
    const now = T0 + 2 * 86400_000;
    expect(span(iso(0), now, "24h").from).toBe(now - 86400_000);
    expect(span(iso(0), now, "30d").from).toBe(T0);
    expect(offered(iso(0), now).map((r) => r.id)).toEqual(["all", "24h", "1h", "10m"]);
    expect(offered(iso(0), T0 + 5000).map((r) => r.id)).toEqual(["all"]);
  });
  it("joins changes too close to tell apart, and leaves out what an event stands for", () => {
    const s = span(iso(0), T0 + 1_000_000, "all");
    const t = ticks([m(1000, "a"), m(2000, "b"), m(500_000, "c"), m(600_000, "d", { work_item: "w1" })], [{ kind: "accept", key: "w1" }], s);
    expect(t.map((x) => [x.count, x.at])).toEqual([[2, iso(2000)], [1, iso(500_000)]]);
    expect(t[0].notes).toEqual(["a", "b"]);
  });
  it("steps from change to change", () => {
    const ms = [m(1000, "a"), m(3000, "b")];
    const ev = [{ at: iso(2000) }];
    expect(step(T0 + 2500, -1, ms, ev)).toBe(iso(2000));
    expect(step(T0 + 2000, 1, ms, ev)).toBe(iso(3000));
    expect(step(T0 + 1000, -1, ms, ev)).toBeNull();
  });
  it("weighs a release by its label", () => {
    expect([releaseWeight("2.0.0"), releaseWeight("1.2.0"), releaseWeight("1.2.3"), releaseWeight("1.3.0-beta.1")]).toEqual(["major", "minor", "patch", "minor"]);
  });
});
