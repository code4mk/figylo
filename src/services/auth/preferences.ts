/**
 * What Figy Auth remembers about this machine.
 *
 * Not in the vault, and deliberately. Everything here is a fact about the
 * screen somebody is sitting at — whether codes are covered, how long the
 * clipboard keeps one — rather than about the accounts, and a laptop in an
 * office and a desktop at home have every right to answer differently. Keeping
 * them out of `figyauth.db` also means they are readable before the database
 * is open, which is what stops the first paint flashing every code at a room
 * before a preference loads.
 *
 * `localStorage` can throw, can be full, and can be switched off. Every read
 * here falls back to the default and every write is allowed to fail: losing a
 * preference is an annoyance, and refusing to open the window over one would
 * be the real fault.
 */

export interface AuthPreferences {
  /** Show every code without being asked. */
  alwaysReveal: boolean;
  /**
   * Seconds a revealed code or secret stays on screen. `0` means it stays
   * until it is hidden by hand.
   */
  revealSeconds: number;
  /**
   * Seconds a copied code stays in the clipboard. `0` means Figy Auth does
   * not clear it.
   */
  clipboardSeconds: number;
  /** The "this has never been backed up" notice has been waved off. */
  backupWaved: boolean;
  /** Whether the clock check may call out to the internet when asked. */
  driftAllowed: boolean;
}

export const DEFAULTS: AuthPreferences = {
  alwaysReveal: false,
  /*
    Ten seconds is long enough to read six digits twice and type them once,
    and short enough that a laptop turned away from for a coffee is not still
    showing a code when somebody walks past it.
  */
  revealSeconds: 10,
  /*
    Twenty seconds covers a paste that went into the wrong field and had to be
    done again. Past about a minute the clipboard is somewhere a code simply
    lives, which is the thing this is for.
  */
  clipboardSeconds: 20,
  backupWaved: false,
  driftAllowed: false,
};

/** The longest either timeout may be set to: five minutes. */
export const MAX_SECONDS = 300;

const KEYS: Record<keyof AuthPreferences, string> = {
  // The reveal key keeps the name it was written with in phase 5, so a
  // preference somebody already set does not quietly reset itself.
  alwaysReveal: "figy-term-auth-reveal",
  revealSeconds: "figy-term-auth-reveal-seconds",
  clipboardSeconds: "figy-term-auth-clipboard-seconds",
  backupWaved: "figy-term-auth-backup-waved",
  driftAllowed: "figy-term-auth-drift-allowed",
};

/**
 * A stored value made safe to use.
 *
 * Pure, and separately tested, because this is where a hand-edited
 * `localStorage` entry or a preference written by an older build turns into
 * either a working window or a timer that never fires.
 */
export function seconds(raw: string | null, fallback: number): number {
  if (raw === null) return fallback;
  // `Number("")` is 0, not NaN — so an empty entry, which is what a cleared
  // field and some storage implementations leave behind, would otherwise read
  // as a deliberate "never clear the clipboard".
  if (raw.trim() === "") return fallback;
  const value = Number(raw);
  if (!Number.isFinite(value)) return fallback;
  // Rounded, because `setTimeout` is given milliseconds and a fractional
  // second here is a timer that fires at a time nobody chose.
  return Math.min(MAX_SECONDS, Math.max(0, Math.round(value)));
}

function flag(raw: string | null, fallback: boolean): boolean {
  if (raw === null) return fallback;
  return raw === "1";
}

function stored(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function read(): AuthPreferences {
  return {
    alwaysReveal: flag(stored(KEYS.alwaysReveal), DEFAULTS.alwaysReveal),
    revealSeconds: seconds(stored(KEYS.revealSeconds), DEFAULTS.revealSeconds),
    clipboardSeconds: seconds(
      stored(KEYS.clipboardSeconds),
      DEFAULTS.clipboardSeconds
    ),
    backupWaved: flag(stored(KEYS.backupWaved), DEFAULTS.backupWaved),
    driftAllowed: flag(stored(KEYS.driftAllowed), DEFAULTS.driftAllowed),
  };
}

export function write(changed: Partial<AuthPreferences>): void {
  for (const [name, value] of Object.entries(changed)) {
    const key = KEYS[name as keyof AuthPreferences];
    if (!key || value === undefined) continue;
    try {
      localStorage.setItem(key, typeof value === "boolean" ? (value ? "1" : "0") : String(value));
    } catch {
      // Then it lasts for this session only, which is the right direction for
      // a preference to fail in.
    }
  }
}
