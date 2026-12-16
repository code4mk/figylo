/**
 * When to ask Rust for the next codes.
 *
 * A code changes twice a minute, so polling once a second would be sixty IPC
 * round trips to redraw a number that moved twice. Instead the vault says when
 * each code expires and this works out the next moment anything on screen will
 * have rolled over — one timer, however many cards.
 *
 * The countdown ring is a different thing and is drawn from the same
 * `expiresAt` by `remaining`, in the component, at animation rate. Nothing
 * crosses the boundary for that.
 *
 * Pure functions, tested under Node: everything here is arithmetic about time,
 * which is the part that goes wrong at a boundary nobody is watching.
 */

import type { AuthCode } from "../../types/auth";

/**
 * A redraw is scheduled this long *after* a code expires.
 *
 * Firing exactly on the boundary races the vault's own clock: Rust reads
 * `now_ms()` when the call lands, and a timer that arrives a millisecond early
 * asks for — and gets — the code that is about to stop being valid, leaving a
 * card showing a dead code until the next boundary. A quarter of a second is
 * imperceptible and is longer than the round trip.
 */
export const ROLLOVER_GRACE_MS = 250;

/**
 * Never wait longer than this, even when nothing is about to expire.
 *
 * The machine may have been asleep, the window hidden for an hour, or the
 * system clock may have jumped. A ceiling means the worst case is a stale
 * card for a few seconds rather than until something else happens to tick.
 */
export const MAX_WAIT_MS = 30_000;

/**
 * When the soonest code on screen expires.
 *
 * Counter-based entries have no `expiresAt` and are skipped: they change when
 * somebody presses the button, not when the clock moves.
 *
 * Returns `null` when nothing on screen expires — then there is nothing to
 * schedule, and the caller waits out the ceiling rather than spinning a timer
 * against nothing.
 */
export function nextRollover(codes: AuthCode[]): number | null {
  const times = codes
    .map((code) => code.expiresAt)
    .filter((at): at is number => typeof at === "number");
  if (times.length === 0) return null;
  return Math.min(...times);
}

/**
 * How long to wait before asking again.
 *
 * Clamped at both ends, and the lower clamp is the one that matters. A code
 * whose expiry is already in the past — the window was hidden, the laptop was
 * shut, the clock was set backwards — would give a negative delay and, with
 * `setTimeout` treating that as zero, a request storm for as long as it stayed
 * behind. The floor makes the worst case one call per grace period.
 */
export function waitFor(codes: AuthCode[], now: number): number {
  const soonest = nextRollover(codes);
  if (soonest === null) return MAX_WAIT_MS;
  const delay = soonest - now + ROLLOVER_GRACE_MS;
  return Math.min(MAX_WAIT_MS, Math.max(ROLLOVER_GRACE_MS, delay));
}

/**
 * Milliseconds left on a code, for the ring.
 *
 * Never negative and never more than the period: a clock jump must make the
 * ring full or empty, not a bar off the end of its track.
 */
export function remaining(
  code: AuthCode | undefined,
  period: number,
  now: number
): number {
  if (!code?.expiresAt) return 0;
  const left = code.expiresAt - now;
  return Math.min(period * 1000, Math.max(0, left));
}

/**
 * How much of the period is left, 0 to 1 — what the ring is drawn from.
 */
export function fraction(
  code: AuthCode | undefined,
  period: number,
  now: number
): number {
  if (period <= 0) return 0;
  return remaining(code, period, now) / (period * 1000);
}

/**
 * Whether a code is close enough to expiry that using it is a gamble.
 *
 * Five seconds: long enough to copy and paste, short enough that a form
 * submitted after it would be rejected. The card turns amber here and offers
 * the next code instead.
 */
export const URGENT_MS = 5_000;

export function urgent(
  code: AuthCode | undefined,
  period: number,
  now: number
): boolean {
  if (!code?.expiresAt) return false;
  return remaining(code, period, now) <= URGENT_MS;
}

/**
 * Whether something revealed at `at` is still on screen.
 *
 * The auto-hide is worked out from a timestamp rather than run from a timer,
 * so it needs no bookkeeping when a card is uncovered while another is
 * already counting down, and it cannot leave a timer behind when the window
 * closes. The card redraws twice a second for its countdown ring anyway,
 * which is what makes this free.
 *
 * `seconds` of 0 means the person turned the auto-hide off: revealed stays
 * revealed until they cover it or the view changes.
 */
export function revealed(
  at: number | undefined,
  now: number,
  seconds: number
): boolean {
  if (at === undefined) return false;
  if (seconds <= 0) return true;
  // A clock set backwards mid-reveal gives a negative age. Treating that as
  // "still showing" would leave a code on screen until the clock caught up,
  // so anything but a sensible age hides it.
  const age = now - at;
  return age >= 0 && age < seconds * 1000;
}
