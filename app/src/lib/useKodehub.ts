// App data: loads every slice the UI shows and refreshes the right ones on server events.
import { useCallback, useEffect, useRef, useState } from "react";
import { api, type Json, type MapData, type Proposal, type Release, type Requirement, type TagCoverage } from "./api";
import { useEvents, type KodehubEvent } from "./events";
import type { History } from "./timeline";

type Listener = (e: KodehubEvent) => void;
const listeners = new Set<Listener>();
/** Subscribe to raw events (run output streaming etc.). */
export function onKodehubEvent(l: Listener): () => void {
  listeners.add(l);
  return () => listeners.delete(l);
}

export interface KodehubData {
  map: MapData | null;
  requirements: Requirement[];
  /** Coverage per requirement tag. */
  tags: TagCoverage[];
  summary: Record<string, number>;
  /** Work-item proposals (code changes in flight and done). */
  proposals: Proposal[];
  agents: Json;
  settings: Json;
  timeline: Json[];
  /** The timeline beside its events: where it starts, and every single change (D-186). */
  history: History;
  environments: Json[];
  /** Releases. */
  versions: Release[];
  connected: boolean;
  error: string | null;
  loading: boolean;
  /** The slices that have arrived at least once. Until a slice is here its value above is
   *  only the empty starting value, and nothing may present it as fact ("0 tests"). */
  loaded: Partial<Record<Slice, boolean>>;
}

const SLICES = ["map", "requirements", "proposals", "agents", "settings", "timeline", "environments", "versions"] as const;
export type Slice = (typeof SLICES)[number];

/** `enabled` false holds every load back (the project page renders its document first, C6.4). */
export function useKodehub(at: string | null, enabled = true) {
  const [d, setD] = useState<Omit<KodehubData, "connected">>({
    map: null, requirements: [], tags: [], summary: {}, proposals: [], agents: { agents: [] }, settings: null,
    timeline: [], history: { start: null, now: null, moments: [], skew: 0 }, environments: [], versions: [], error: null, loading: true, loaded: {},
  });
  const atRef = useRef(at);
  atRef.current = at;
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;

  const load = useCallback(async (which: readonly Slice[]) => {
    if (!enabledRef.current) return;
    const tasks: Promise<Partial<KodehubData>>[] = which.map(async (s): Promise<Partial<KodehubData>> => {
      switch (s) {
        case "map": {
          const asked = atRef.current;
          const map = await api.map(asked);
          // the reader moved on along the timeline while this was on its way
          return asked === atRef.current ? { map } : {};
        }
        case "requirements": {
          const r = await api.requirements();
          return { requirements: r.requirements, tags: r.tags, summary: r.summary };
        }
        case "proposals": return { proposals: await api.proposals() };
        case "agents": return { agents: await api.agents() };
        case "settings": return { settings: await api.settings() };
        case "timeline": {
          const t = await api.timeline();
          return { timeline: t.events, history: { start: t.start, now: t.now, moments: t.moments, skew: Date.parse(t.now) - Date.now() } };
        }
        case "environments": return { environments: await api.environments() };
        case "versions": return { versions: await api.releases() };
      }
    });
    const results = await Promise.allSettled(tasks);
    setD((prev) => {
      let next = { ...prev, loading: false };
      let error: string | null = null;
      const loaded = { ...prev.loaded };
      results.forEach((r, i) => {
        if (r.status === "fulfilled") { next = { ...next, ...r.value }; loaded[which[i]] = true; }
        else error = String(r.reason?.message ?? r.reason);
      });
      return { ...next, loaded, error };
    });
  }, []);

  useEffect(() => {
    if (enabled) load(SLICES);
  }, [load, enabled]);
  const lastAt = useRef(at);
  useEffect(() => {
    // another release is being viewed: only the map changes (the first load covers the rest)
    if (lastAt.current === at) return;
    lastAt.current = at;
    load(["map"]);
  }, [at, load]);

  // debounce refreshes per slice
  const pending = useRef(new Set<Slice>());
  const timer = useRef<number | undefined>(undefined);
  const schedule = useCallback(
    (slices: Slice[]) => {
      slices.forEach((s) => pending.current.add(s));
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => {
        const s = [...pending.current];
        pending.current.clear();
        load(s);
      }, 180);
    },
    [load],
  );

  const connected = useEvents((e) => {
    listeners.forEach((l) => l(e));
    switch (e.type) {
      case "node.changed":
        schedule(["map", "requirements", "timeline", "proposals"]);
        break;
      case "proposal.updated":
        // an accepted proposal moves the open release's root hash and its test status
        schedule(["proposals", "map", "requirements", "timeline", "versions"]);
        break;
      case "use_case.changed":
        schedule(["map"]);
        break;
      case "test.result":
        schedule(["map", "requirements"]);
        break;
      case "agent.activity":
        schedule(e.data?.settings ? ["agents", "settings"] : ["agents"]);
        break;
      case "env.deployed":
        schedule(["environments", "versions", "timeline", "map"]);
        break;
      case "release.changed":
        schedule(["versions", "timeline", "map"]);
        break;
      case "document.changed":
        // nothing here holds documents: whoever shows one listens through onKodehubEvent.
        // A node's document is part of the open release, so its root hash has moved.
        schedule(["versions"]);
        break;
    }
  });

  return { ...d, connected, refresh: (s: readonly Slice[] = SLICES) => load(s) };
}
