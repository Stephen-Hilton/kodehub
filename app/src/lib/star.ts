// The Star layout (D-192): one thing in the middle, the rest around it, for any graph. Sizes in,
// centres out, with the middle at 0,0; the same input always gives the same picture.

export interface Size { w: number; h: number }
export interface At { x: number; y: number }
export interface Star { at: At[]; w: number; h: number; /** how large it is drawn in a canvas `aspect` wide and 1 high */ zoom: number }

const RING = 8;
const ASPECTS = [0.5, 0.75, 1, 1.4, 2, 2.8, 4];

const apart = (a: At, s: Size, b: At, t: Size, gap: number) =>
  Math.abs(a.x - b.x) >= (s.w + t.w) / 2 + gap - 0.01 || Math.abs(a.y - b.y) >= (s.h + t.h) / 2 + gap - 0.01;

/** Does the line from the middle to `to` run under the box at `p`? */
function under(to: At, p: At, s: Size): boolean {
  let t0 = 0, t1 = 1;
  for (const [d, lo, hi] of [[to.x, p.x - s.w / 2, p.x + s.w / 2], [to.y, p.y - s.h / 2, p.y + s.h / 2]]) {
    if (Math.abs(d) < 1e-9) { if (lo > 0 || hi < 0) return false; continue; }
    t0 = Math.max(t0, Math.min(lo / d, hi / d)); t1 = Math.min(t1, Math.max(lo / d, hi / d));
  }
  return t0 < t1;
}

/** How far out along `u` a box of size `s` is clear of the one at `p`. */
function exit(u: At, s: Size, p: At, t: Size, gap: number): number {
  let from = -Infinity, to = Infinity;
  for (const [d, c, half] of [[u.x, p.x, (s.w + t.w) / 2 + gap], [u.y, p.y, (s.h + t.h) / 2 + gap]]) {
    if (Math.abs(d) < 1e-9) { if (Math.abs(c) >= half) return 0; continue; }
    from = Math.max(from, Math.min((c - half) / d, (c + half) / d)); to = Math.min(to, Math.max((c - half) / d, (c + half) / d));
  }
  return from < to ? Math.max(0, to) : 0;
}

/**
 * Places `items` around `centre`, in their order, clockwise from about the top. Up to eight make one
 * ring; more make further rings, each with room for eight more than the one inside it. Several
 * ovals and starting angles are tried: the one drawn largest wins, and a line from the middle
 * that would run under another box counts against it.
 */
export function star(centre: Size, items: Size[], aspect = 1.6, gap = 60): Star {
  const rings: number[][] = [];
  for (let i = 0, k = 1; i < items.length; k++) {
    // no last ring of one or two: they join the ring before
    const n = items.length - i - RING * k <= 2 ? items.length - i : RING * k;
    rings.push(Array.from({ length: n }, (_, j) => i + j));
    i += n;
  }
  const one = rings.length <= 1;
  // a single thing goes below the middle one, or to the right of it: read as belonging to it
  const start = items.length === 1 ? 0 : -Math.PI / 2, turns = items.length === 1 ? 3 : one ? 8 : 1;
  let best: (Star & { score: number }) | null = null;
  for (const a of ASPECTS) for (const bySize of one ? [false, true] : [false]) for (let turn = 0; turn < turns; turn++) {
    const at: At[] = [];
    rings.forEach((ring, k) => {
      // an equal share of the circle each, or a share by size
      const share = ring.map((i) => (bySize ? Math.hypot(items[i].w / a, items[i].h) : 1));
      const total = share.reduce((x, y) => x + y, 0);
      let sum = 0;
      const u = ring.map((_, j) => {
        const t = start + 2 * Math.PI * ((sum + (share[j] - share[0]) / 2) / total + (turn / 8 + (k % 2) / 2) / ring.length);
        sum += share[j];
        return { x: a * Math.cos(t), y: Math.sin(t) };
      });
      let r = 0;
      ring.forEach((i, j) => {
        r = Math.max(r, exit(u[j], items[i], { x: 0, y: 0 }, centre, gap));
        for (let p = 0; p < ring[0]; p++) r = Math.max(r, exit(u[j], items[i], at[p], items[p], gap));
        for (let q = 0; q < j; q++) {
          const s = items[i], t = items[ring[q]];
          r = Math.max(r, Math.min(((s.w + t.w) / 2 + gap) / Math.max(1e-9, Math.abs(u[j].x - u[q].x)), ((s.h + t.h) / 2 + gap) / Math.max(1e-9, Math.abs(u[j].y - u[q].y))));
        }
      });
      ring.forEach((i, j) => { at[i] = { x: u[j].x * r, y: u[j].y * r }; });
    });
    const blocked = (i: number) => items.reduce((n, s, j) => n + (j !== i && (under(at[i], at[j], s) || under(at[j], at[i], items[i])) ? 1 : 0), 0);
    // one ring is as wide as its tightest pair needs: the others come in as far as they can
    if (one) for (let pass = 0; pass < 2; pass++) items.forEach((s, i) => {
      const far = at[i], was = blocked(i);
      for (let f = 0.1; f < 1; f += 0.05) {
        at[i] = { x: far.x * f, y: far.y * f };
        if (apart(at[i], s, { x: 0, y: 0 }, centre, gap) && items.every((t, j) => j === i || apart(at[i], s, at[j], t, gap)) && blocked(i) <= was) return;
      }
      at[i] = far;
    });
    // measured from the middle, so the middle is in the middle; one or two things have no around
    const right = Math.max(centre.w / 2, ...items.map((s, i) => at[i].x + s.w / 2)), left = Math.max(centre.w / 2, ...items.map((s, i) => s.w / 2 - at[i].x));
    const down = Math.max(centre.h / 2, ...items.map((s, i) => at[i].y + s.h / 2)), up = Math.max(centre.h / 2, ...items.map((s, i) => s.h / 2 - at[i].y));
    const w = items.length < 3 ? right + left : 2 * Math.max(right, left), h = items.length < 3 ? up + down : 2 * Math.max(up, down);
    const zoom = Math.min(aspect / w, 1 / h);
    const score = zoom / (1 + (one ? 0.25 * items.reduce((n, _, i) => n + blocked(i), 0) / 2 : 0));
    if (!best || score > best.score * 1.001) best = { at, w, h, zoom, score };
  }
  return best!;
}
