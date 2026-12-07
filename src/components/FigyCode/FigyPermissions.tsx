/**
 * The standing rules, as one editor used by both screens.
 *
 * `/permissions` shows the project's list and Settings shows the global one,
 * and they differ in exactly one boolean. Writing them twice would mean two
 * forms that validate differently, two empty states and two chances for one
 * of them to send a field the backend ignores — so there is one, and the
 * scope is a prop.
 *
 * ## It is built out of the settings dialog's own parts
 *
 * The first version of this invented its own: a bare list, three loose
 * controls in a row, and a sentence under them. It worked and it looked like
 * a different application — which is the whole of what "not professional"
 * means here, and is a real cost rather than a matter of taste. Somebody who
 * has learned that a label sits in the right-aligned rail, that the
 * explanation is behind an ⓘ, and that a list of configured things is a
 * `figy-table`, should not have to learn this screen separately.
 *
 * So: `figy-dialog-section` with a `data-setting` anchor so settings search
 * can land on it, `figy-field-row` for the one row of controls, `Hint` for
 * the long explanation, `figy-table` for the list, `figy-button` for the
 * action. The only new class is the chip that says which of the three a rule
 * is, because nothing here was already that.
 *
 * Every write goes to the backend and the list is redrawn from what comes
 * back, never from what was typed. A rule the store trimmed or replaced then
 * looks on screen the way it will behave, which is the reason
 * `agent_permission_add` answers with the list rather than with nothing.
 */

import { useCallback, useEffect, useState } from "react";
import { Plus, X } from "lucide-react";
import { Hint } from "./FigyDialog";
import {
  RULE_TOOLS,
  addRule,
  listRules,
  patternHint,
  patternProblem,
  removeRule,
  type Effect,
  type Rule,
  type RuleScope,
} from "../../services/figycode-permissions";

/** The three, in the order a list of them is usually read: strictest first. */
const EFFECTS: { value: Effect; label: string }[] = [
  { value: "deny", label: "Never" },
  { value: "ask", label: "Always ask" },
  { value: "allow", label: "Don't ask" },
];

export function RulesEditor({
  scope,
  where,
  anchor,
  heading,
}: {
  scope: RuleScope;
  /** One line saying which projects this list governs. */
  where: string;
  /** For settings search to scroll to. Absent in the dialog, which has none. */
  anchor?: string;
  /**
   * The small-capitals divider above it.
   *
   * Set in `/permissions`, where this is one of two lists and has to say
   * which; left out in Settings, where the page heading has already said it
   * and a second one would be the same words twice.
   */
  heading?: string;
}) {
  const [rules, setRules] = useState<Rule[] | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [tool, setTool] = useState<string>("read");
  const [pattern, setPattern] = useState("");
  const [effect, setEffect] = useState<Effect>("deny");
  const [busy, setBusy] = useState(false);

  const { global, surface } = scope;

  useEffect(() => {
    let alive = true;
    listRules({ global, surface })
      .then((found) => alive && setRules(found))
      .catch((error) => alive && setFailure(String(error)));
    return () => {
      alive = false;
    };
  }, [global, surface]);

  /* Both writes answer with the list, so both land the same way. */
  const apply = useCallback(async (write: () => Promise<Rule[]>) => {
    setBusy(true);
    setFailure(null);
    try {
      setRules(await write());
    } catch (error) {
      setFailure(String(error));
    } finally {
      setBusy(false);
    }
  }, []);

  const problem = patternProblem(pattern);
  const typed = pattern.trim().length > 0;

  const add = async () => {
    if (problem) return;
    await apply(() =>
      addRule({ global, surface }, { id: 0, tool, pattern: pattern.trim(), effect }),
    );
    setPattern("");
  };

  return (
    <div className="figy-dialog-section first" data-setting={anchor}>
      {heading && <div className="figy-dialog-section-head">{heading}</div>}
      <div className="figy-dialog-note">{where}</div>

      <table className="figy-table">
        {/* Fixed widths: `table-layout: auto` would let the longest
            pattern anybody pastes decide how wide the dialog is. */}
        <colgroup>
          <col style={{ width: "66px" }} />
          <col style={{ width: "96px" }} />
          <col />
          <col style={{ width: "30px" }} />
        </colgroup>
        <thead>
          <tr>
            <th scope="col">Rule</th>
            <th scope="col">Tool</th>
            <th scope="col">Pattern</th>
            <th className="act" scope="col">
              <span className="sr-only">Actions</span>
            </th>
          </tr>
        </thead>
        <tbody>
          {rules === null ? (
            <tr>
              <td colSpan={4} className="figy-table-empty">
                Reading rules…
              </td>
            </tr>
          ) : rules.length === 0 ? (
            <tr>
              <td colSpan={4} className="figy-table-empty">
                No rules yet. Credentials are refused whatever this list says.
              </td>
            </tr>
          ) : (
            rules.map((rule) => (
              <tr key={rule.id}>
                <td>
                  <span className={`figy-rule-chip ${rule.effect}`}>
                    {EFFECTS.find((e) => e.value === rule.effect)?.label ?? rule.effect}
                  </span>
                </td>
                <td>
                  <span className="figy-table-name" title={rule.tool}>
                    {rule.tool === "*" ? "every tool" : rule.tool}
                  </span>
                </td>
                <td>
                  <span className="figy-rule-pattern truncate" title={rule.pattern}>
                    {rule.pattern}
                  </span>
                  {rule.note && (
                    <span className="figy-table-sub truncate">{rule.note}</span>
                  )}
                </td>
                <td className="act">
                  <button
                    type="button"
                    className="figy-iconbtn"
                    disabled={busy}
                    onClick={() => void apply(() => removeRule({ global, surface }, rule.id))}
                    title="Remove this rule"
                    aria-label={`Remove rule: ${rule.effect} ${rule.tool} ${rule.pattern}`}
                  >
                    <X size={12} />
                  </button>
                </td>
              </tr>
            ))
          )}
        </tbody>
      </table>

      <div className="figy-form">
        <div className="figy-field-row">
          <span className="figy-field-label">
            <span className="truncate">Add a rule</span>
            <Hint>
              Checked before the permission mode is. <strong>Never</strong> refuses in every
              mode. <strong>Always ask</strong> puts a card up even for reading, which nothing
              normally asks about. <strong>Don&rsquo;t ask</strong> only stops the card — plan
              mode still changes nothing, because a key you are holding down beats a rule
              written weeks ago.
              <br />
              <br />
              A project&rsquo;s own rules win over the global ones, and both lose to the
              built-in list.
            </Hint>
          </span>

          <span className="figy-field-main">
            <span className="figy-field-group">
              <select
                className="figy-select"
                value={effect}
                onChange={(e) => setEffect(e.target.value as Effect)}
                aria-label="What this rule does"
              >
                {EFFECTS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>

              <select
                className="figy-select"
                value={tool}
                onChange={(e) => setTool(e.target.value)}
                aria-label="Which tool"
              >
                {RULE_TOOLS.map((name) => (
                  <option key={name} value={name}>
                    {name === "*" ? "every tool" : name}
                  </option>
                ))}
              </select>

              <input
                className="figy-input"
                value={pattern}
                placeholder={patternHint(tool)}
                spellCheck={false}
                onChange={(e) => setPattern(e.target.value)}
                onPaste={(e) => e.stopPropagation()}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.preventDefault();
                    void add();
                  }
                }}
                aria-label="Pattern"
              />

              <button
                type="button"
                className="figy-button"
                disabled={busy || problem !== null}
                onClick={() => void add()}
                title={problem ?? "Add this rule"}
              >
                <Plus size={12} />
                Add
              </button>
            </span>

            {/* The hint changes with the tool, because the one thing about
                these patterns that is not obvious is the one thing that
                differs between a path and a command line. */}
            <span className="figy-field-hint">
              {typed && problem ? (
                problem
              ) : tool === "bash" ? (
                <>
                  Matched against the whole command line, where <code>*</code> covers the rest
                  of it — so <code>git push*</code> catches every push.
                </>
              ) : (
                <>
                  Matched against the path, absolute or relative to the project. <code>*</code>{" "}
                  stays inside one folder and <code>**</code> goes all the way down — so{" "}
                  <code>**/*.pem</code>, not <code>*.pem</code>.
                </>
              )}
            </span>

            {failure && <span className="figy-field-hint warn">{failure}</span>}
          </span>
        </div>
      </div>

      <div className="figy-dialog-note muted">
        <code>.env</code>, private keys, certificates and <code>.figy/</code> are refused
        whatever is in this list. That one is in the code and cannot be switched off — but it
        knows a template from the real thing, so <code>.env.example</code> is read and written
        like any other file.
      </div>
    </div>
  );
}
