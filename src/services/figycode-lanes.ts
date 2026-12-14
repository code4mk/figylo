/**
 * What the harness has open, and which of it you are looking at.
 *
 * `figycode-projects.ts` is the folders the window *knows* — a list you
 * add to by browsing and subtract from by forgetting, and it outlives
 * every session. This is the shorter list beside it: the bench, the
 * projects open right now, each with a conversation of its own running
 * in the backend. A project can be known without being open, which is
 * what the picker is for, and open without being looked at, which is the
 * point of the whole feature.
 *
 * The identity of an open project is its **slot** — a number minted when
 * it is opened and kept until it is closed. Not the path, for the
 * reverse of the reason `figycode-projects.ts` gives: there the path
 * *is* the project, and here the slot is the conversation. Closing a
 * project and opening it again is a new conversation on the same folder,
 * and a key built from the path could not tell those apart.
 *
 * The slot is also the wire. `agent/lane.rs` reads `window/3` and files
 * that conversation's session, root, turn in flight and event stream
 * under it, which is what lets two projects run at the same time.
 */

import type { Lane } from "./figycode-agent";
import { normalizeDir } from "./recent-dirs";

const STORAGE_KEY = "figycode-lanes";

/**
 * How many projects may be open at once.
 *
 * Not a product opinion about focus. Every open lane holds a session, a
 * file index and a subscription, and building the index is a walk of the
 * whole tree — so the ceiling is about what the machine is being asked
 * to carry, and eight is already more than the column shows without
 * scrolling.
 */
export const MAX_LANES = 8;

export interface OpenLane {
  /** Minted on open, kept until close. Also the wire — see the header. */
  slot: number;
  /** Absolute and normalised, as `figycode-projects.ts` stores it. */
  root: string;
}

/**
 * The bench, whole: what is open, what is on screen, and what has been
 * handed out.
 *
 * `minted` is the part that is not derivable from `lanes`, and it is why
 * this is one value rather than three pieces of component state. A slot
 * freed by closing a project must never come back: the backend still has
 * that conversation's session filed under `window/2` until it is told
 * otherwise, so a second project opened into the same slot would quietly
 * inherit the first one's history.
 */
export interface Bench {
  lanes: OpenLane[];
  /** The slot on screen. `null` only when nothing is open. */
  active: number | null;
  /** The highest slot ever handed out in this window. */
  minted: number;
}

export const EMPTY_BENCH: Bench = { lanes: [], active: null, minted: 0 };

/** How the backend is addressed about this project. */
export function laneOf(slot: number): Lane {
  return `window/${slot}`;
}

/** The slot a folder is open in, if it is open at all. */
export function slotOf(bench: Bench, root: string): number | null {
  const normalized = normalizeDir(root.trim());
  return bench.lanes.find((lane) => lane.root === normalized)?.slot ?? null;
}

export function laneAt(bench: Bench, slot: number | null): OpenLane | null {
  return bench.lanes.find((lane) => lane.slot === slot) ?? null;
}

/**
 * Whether opening this folder would work.
 *
 * A folder already on the bench always can — that is a switch, not a
 * second conversation — so a full bench does not block going back to
 * something already in it. Asked before `openOn` so the window can say
 * what is wrong instead of appearing to ignore the click.
 */
export function canOpen(bench: Bench, root: string): boolean {
  return slotOf(bench, root) !== null || bench.lanes.length < MAX_LANES;
}

/**
 * Puts a folder on the bench and brings it forward, or finds it already
 * there and just brings it forward.
 *
 * Opening a folder that is open is a switch rather than a second
 * conversation. That is the one judgement here worth arguing with — two
 * conversations on one repository is a real thing to want — but it is
 * what clicking a project in the picker means, and a window that quietly
 * made a second lane each time would fill the column with rows nothing
 * tells apart.
 */
export function openOn(bench: Bench, root: string): Bench {
  const normalized = normalizeDir(root.trim());
  if (!normalized) return bench;

  const existing = slotOf(bench, normalized);
  if (existing !== null) return { ...bench, active: existing };
  if (bench.lanes.length >= MAX_LANES) return bench;

  const slot = bench.minted + 1;
  return {
    lanes: [...bench.lanes, { slot, root: normalized }],
    active: slot,
    minted: slot,
  };
}

/**
 * Takes one off the bench.
 *
 * Nothing on disk is touched and the folder stays in the project list,
 * which is what makes this different from forgetting it. What goes on
 * screen next is the lane after this one, falling back to the one before
 * — closing the project you are in should leave you somewhere, and
 * somewhere next to where you were.
 */
export function closeAt(bench: Bench, slot: number): Bench {
  const index = bench.lanes.findIndex((lane) => lane.slot === slot);
  if (index < 0) return bench;

  const lanes = bench.lanes.filter((lane) => lane.slot !== slot);
  const active =
    bench.active === slot
      ? (bench.lanes[index + 1] ?? bench.lanes[index - 1])?.slot ?? null
      : bench.active;
  return { ...bench, lanes, active };
}

/** Brings an open project forward. A slot that is not open is ignored. */
export function show(bench: Bench, slot: number): Bench {
  return bench.lanes.some((lane) => lane.slot === slot) ? { ...bench, active: slot } : bench;
}

/* ─── Storage ─────────────────────────────────────────────────────────────── */

/**
 * The bench as it was left, with anything unreadable dropped.
 *
 * `minted` is raised to the highest slot in the list whatever the stored
 * number says: a file edited by hand, or written by a version that did
 * not keep the counter, must not go on to hand out a slot that is in use.
 */
export function loadBench(): Bench {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return EMPTY_BENCH;
    const parsed = JSON.parse(raw) as Partial<Bench>;
    const lanes = (Array.isArray(parsed?.lanes) ? parsed.lanes : [])
      .filter(
        (lane): lane is OpenLane =>
          !!lane &&
          typeof lane.root === "string" &&
          lane.root.length > 0 &&
          typeof lane.slot === "number" &&
          Number.isInteger(lane.slot) &&
          lane.slot > 0
      )
      .slice(0, MAX_LANES);

    const highest = lanes.reduce((high, lane) => Math.max(high, lane.slot), 0);
    const minted = Math.max(typeof parsed?.minted === "number" ? parsed.minted : 0, highest);
    const wanted = typeof parsed?.active === "number" ? parsed.active : null;
    const active = lanes.some((lane) => lane.slot === wanted) ? wanted : lanes[0]?.slot ?? null;
    return { lanes, active, minted };
  } catch {
    // A corrupt entry is not worth a window that will not open.
    return EMPTY_BENCH;
  }
}

export function saveBench(bench: Bench): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(bench));
  } catch {
    // Private mode, a full quota: the bench is a convenience, not the work.
  }
}

/* ─── The column the bench is drawn in ────────────────────────────────────── */

/**
 * Narrower than the Claude window's, and for a reason rather than by
 * accident: a row there is a project with conversations hanging under
 * it, and a row here is a project. One line of names needs less width
 * than a tree of them, and what it gives back goes to the transcript.
 */
export const NAV_WIDTH = { default: 212, min: 168, max: 380 };

export interface NavChrome {
  open: boolean;
  width: number;
}

const NAV_KEY = "figycode-nav";
const DEFAULT_NAV: NavChrome = { open: true, width: NAV_WIDTH.default };

export function loadNav(): NavChrome {
  try {
    const raw = localStorage.getItem(NAV_KEY);
    if (!raw) return { ...DEFAULT_NAV };
    const parsed = JSON.parse(raw) as Partial<NavChrome>;
    return {
      // `!== false` rather than `=== true`: a key written before this
      // field existed is absent, and absent should mean the default.
      open: parsed.open !== false,
      width:
        typeof parsed.width === "number" && Number.isFinite(parsed.width)
          ? Math.min(NAV_WIDTH.max, Math.max(NAV_WIDTH.min, Math.round(parsed.width)))
          : NAV_WIDTH.default,
    };
  } catch {
    return { ...DEFAULT_NAV };
  }
}

export function saveNav(nav: NavChrome): void {
  try {
    localStorage.setItem(NAV_KEY, JSON.stringify(nav));
  } catch {
    // A full store costs the layout, not the work.
  }
}
