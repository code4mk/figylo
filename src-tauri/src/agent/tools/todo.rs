//! `todo_write(items)` — the plan, where both of us can see it.
//!
//! `TOOLS.md`: **this is not decoration.** On a twenty-turn task the list is
//! the only thing keeping the model's own intent in the prefix without
//! re-stating it in prose every turn. An agent four tool calls deep in step
//! three has, in its context, forty thousand tokens of file contents and no
//! sentence anywhere saying what it set out to do — which is how a run ends
//! having fixed the test it was looking at and forgotten the two it was
//! asked about.
//!
//! It is also the window's best status display, and the two uses are the
//! same object: the text goes to the model, the `detail` goes to the
//! window, and there is no third copy for either to disagree with.
//!
//! ## No state on this side
//!
//! The tool stores nothing. Each call carries the **whole** list, and the
//! last one wins — which is not laziness, it is the only version that
//! survives the thing this is for. A server-side list mutated by `add` and
//! `complete` would be a second source of truth that a compaction, a
//! resume, or a retried turn could silently desynchronise from the
//! conversation the model is actually reading.
//!
//! ## One thing at a time
//!
//! At most one item may be `running`. The rule is cheap to enforce and it
//! is the whole value of the list: a plan where four things are in progress
//! is a plan that has stopped being a sequence, and a model that is allowed
//! to say so will do it rather than choose.
//!
//! ## A broken rule repairs the call rather than losing it
//!
//! It used to refuse. Two items marked `running` — the commonest slip there
//! is, and usually the step just finished plus the one being started — threw
//! the **whole** payload away, including the item that had moved to `done`.
//! So the window kept showing a step as unfinished that the model had
//! already finished and already told us about, and the model, having read an
//! error about something else entirely, carried on without retrying. That is
//! the "the task is done and the to-do list did not update" bug, and the rule
//! was not the problem: refusing the payload to enforce it was.
//!
//! So the list is repaired to the nearest legal one, and one line of the
//! result says what moved. The model still reads the correction and still
//! learns the rule; the difference is that the plan on screen is now the one
//! it meant.
//!
//! What is **not** repaired: an item with no `text`, no `status`, or a status
//! nobody recognises. Those have no nearest legal version — anything this
//! did with them would be a guess about what a step's state is, and a plan
//! that quietly says the wrong thing is worse than one that fails loudly.
//! An empty list is refused for the same reason.

use serde_json::{json, Value};

use super::output::headline;
use super::{Class, Tool, ToolContext, ToolError, ToolOutput, ToolSpec};

/// More than this is not a plan, it is a backlog. The model can write the
/// next twenty when it has done these.
const MAX_ITEMS: usize = 20;

/// One line, not a paragraph. The list is re-sent on every later turn.
const MAX_CHARS: usize = 140;

pub struct TodoWrite;

impl Tool for TodoWrite {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "todo_write",
            description:
                "Write down the plan for a task with several steps, and keep it up to \
                 date as you go. Send the whole list every time: the last call replaces \
                 the one before it. Use it when a request needs more than two or three \
                 steps — it keeps the plan in front of both of us, and the person can \
                 see where you are. Mark exactly one item `running` while you work on \
                 it, and call this again the moment it is done.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "items": {
                        "type": "array",
                        "description":
                            "The whole plan, in order, replacing any earlier one.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "text": {
                                    "type": "string",
                                    "description":
                                        "The step, as one short line: what will be \
                                         true when it is done."
                                },
                                "status": {
                                    "type": "string",
                                    "enum": ["pending", "running", "done"],
                                    "description":
                                        "`running` for the one you are on — at most \
                                         one at a time."
                                }
                            },
                            "required": ["text", "status"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["items"],
                "additionalProperties": false
            }),
            // Nothing outside the conversation changes, so there is nobody
            // to ask. A permission prompt for writing down a plan would
            // teach people to approve without reading.
            class: Class::Read,
        }
    }

    fn call(&self, _ctx: &ToolContext, args: &Value) -> Result<ToolOutput, ToolError> {
        let Plan { items, notes } = parse(args)?;

        let done = items.iter().filter(|i| i.status == Status::Done).count();

        /*
          What the model reads back.

          Terse on purpose: this result is in the conversation for the rest
          of the session, and so is the next one, and the one after that. A
          twenty-turn task updating a six-item list is twenty copies of it —
          at one line each that is affordable and worth it, and at a
          paragraph each it is the most expensive thing in the session.
        */
        let mut lines: Vec<String> = items
            .iter()
            .map(|item| format!("{} {}", item.status.glyph(), item.text))
            .collect();
        /*
          What was repaired, under the list it was repaired into.

          One line, and only when something moved. This result is in the
          conversation for the rest of the session like every other, so a
          paragraph of explanation here is a paragraph re-sent on every
          remaining turn — and the correction is only worth reading once.
        */
        lines.extend(notes.iter().cloned());
        Ok(ToolOutput::new(
            headline("the plan", &format!("{} of {} done", done, items.len())),
            format!("{}\n", lines.join("\n")),
        )
        .with_detail(json!({
            "items": items
                .iter()
                .map(|item| json!({ "text": item.text, "status": item.status.as_str() }))
                .collect::<Vec<_>>(),
            "done": done,
        })))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Pending,
    Running,
    Done,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Running => "running",
            Status::Done => "done",
        }
    }

    /// For the model's copy. The window draws its own.
    fn glyph(self) -> char {
        match self {
            Status::Pending => '○',
            Status::Running => '▸',
            Status::Done => '✓',
        }
    }

    /*
      The spellings other agents use are accepted too.

      A model that has written `in_progress` ten thousand times will write
      it here, and refusing it buys nothing: the turn is spent, the plan is
      lost, and the model's next move is to guess again. Taking the synonym
      costs one match arm.
    */
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" | "todo" | "open" => Some(Status::Pending),
            "running" | "in_progress" | "in-progress" | "active" | "doing" => {
                Some(Status::Running)
            }
            "done" | "completed" | "complete" | "finished" => Some(Status::Done),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    text: String,
    status: Status,
}

/// The steps a plan still has open, read back out of what the model was
/// handed.
///
/// Here rather than in `session.rs` because the glyphs are written four
/// lines up: a reader and a writer of the same three characters, in one
/// file, cannot drift apart. The conversation is also the only copy there
/// is — the tool keeps no state, by design — so this is how anything
/// downstream finds out what the plan says, a resumed session included.
///
/// A repair note opens with an em dash and is skipped, like the headline.
pub fn open_steps(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let mut chars = line.trim().chars();
            let glyph = chars.next()?;
            if glyph != Status::Pending.glyph() && glyph != Status::Running.glyph() {
                return None;
            }
            let step = chars.as_str().trim();
            (!step.is_empty()).then(|| step.to_string())
        })
        .collect()
}

/// A legal plan, and what had to be changed to make it one.
struct Plan {
    items: Vec<Item>,
    /// One line per repair, for the model to read under its own list.
    /// Empty almost always, which is the point.
    notes: Vec<String>,
}

fn parse(args: &Value) -> Result<Plan, ToolError> {
    let raw = args
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "todo_write: `items` must be an array of steps.".to_string())?;

    if raw.is_empty() {
        return Err("todo_write: the list is empty. Send the steps, or do not call this \
                    tool."
            .into());
    }

    let mut notes = Vec::new();

    /*
      A backlog is cut down to a plan instead of being refused.

      The front of the list is the part that is being worked on; the
      tail is what the model can write again when these are done, which
      is what the note tells it.
    */
    let over = raw.len().saturating_sub(MAX_ITEMS);
    let raw = if over > 0 { &raw[..MAX_ITEMS] } else { &raw[..] };

    let mut items = Vec::with_capacity(raw.len());
    for (index, value) in raw.iter().enumerate() {
        let text = value
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("todo_write: item {} has no `text`.", index + 1))?;

        let status = value
            .get("status")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("todo_write: item {} has no `status`.", index + 1))?;
        let status = Status::parse(status).ok_or_else(|| {
            format!(
                "todo_write: item {} has status `{status}`. Use `pending`, `running` \
                 or `done`.",
                index + 1
            )
        })?;

        items.push(Item {
            text: clip(text),
            status,
        });
    }

    /*
      One `running`, kept rather than argued about.

      The first one wins because the list is a sequence and the earliest
      marked step is the one furthest along; the rest go back to
      `pending`, which is what they were a moment ago and what they will
      be again when this is read.
    */
    let mut keeping: Option<String> = None;
    let mut demoted = 0usize;
    for item in items.iter_mut() {
        if item.status != Status::Running {
            continue;
        }
        match keeping {
            None => keeping = Some(item.text.clone()),
            Some(_) => {
                item.status = Status::Pending;
                demoted += 1;
            }
        }
    }
    if let (Some(kept), true) = (keeping, demoted > 0) {
        notes.push(format!(
            "— one step runs at a time: kept `{kept}` running, the other \
             {demoted} are pending again."
        ));
    }

    if over > 0 {
        notes.push(format!(
            "— a plan is at most {MAX_ITEMS} steps: kept the first {MAX_ITEMS}, \
             dropped {over}. Write those down when these are done."
        ));
    }

    Ok(Plan { items, notes })
}

/// One line, cut on a character boundary.
fn clip(text: &str) -> String {
    // Newlines would break the one-line-per-item shape the window and the
    // model both read.
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_CHARS {
        return flat;
    }
    let kept: String = flat.chars().take(MAX_CHARS - 1).collect();
    format!("{}…", kept.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::assert_headline;

    fn ctx() -> ToolContext {
        ToolContext::new(std::env::temp_dir())
    }

    fn call(args: Value) -> Result<ToolOutput, ToolError> {
        TodoWrite.call(&ctx(), &args)
    }

    #[test]
    fn the_list_comes_back_as_text_for_the_model_and_detail_for_the_window() {
        let out = call(json!({ "items": [
            { "text": "read the handler", "status": "done" },
            { "text": "add the timeout", "status": "running" },
            { "text": "test it", "status": "pending" },
        ] }))
        .unwrap();

        assert_headline(&out);
        assert_eq!(out.headline, "the plan — 1 of 3 done");
        assert!(out.text().contains("✓ read the handler"));
        assert!(out.text().contains("▸ add the timeout"));
        assert!(out.text().contains("○ test it"));

        let detail = out.detail.expect("the window needs the structured list");
        let items = detail["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[1]["status"], "running");
        assert_eq!(detail["done"], 1);
    }

    /// The whole value of a list is that it is a sequence — but losing the
    /// list is a worse way to say so than fixing it.
    #[test]
    fn two_things_at_once_keeps_the_first_rather_than_losing_the_plan() {
        let out = call(json!({ "items": [
            { "text": "read the handler", "status": "done" },
            { "text": "add the timeout", "status": "running" },
            { "text": "test it", "status": "running" },
        ] }))
        .unwrap();

        let detail = out.detail.clone().unwrap();
        assert_eq!(detail["items"][1]["status"], "running");
        assert_eq!(detail["items"][2]["status"], "pending");
        // The reason this matters: the step that had *finished* is still
        // recorded. Refusing the call used to throw it away with the rest.
        assert_eq!(detail["items"][0]["status"], "done");
        assert_eq!(detail["done"], 1);

        // And the model is told, in one line, so it learns the rule.
        let text = out.text();
        assert!(text.contains("one step runs at a time"), "{text}");
        assert!(text.contains("add the timeout"), "{text}");
        assert_eq!(
            text.lines().filter(|line| line.starts_with('—')).count(),
            1,
            "one line of correction, not a paragraph: {text}"
        );
    }

    /// Three marked running, one kept, two put back.
    #[test]
    fn however_many_are_marked_running_exactly_one_survives() {
        let out = call(json!({ "items": [
            { "text": "one", "status": "running" },
            { "text": "two", "status": "running" },
            { "text": "three", "status": "running" },
        ] }))
        .unwrap();
        let detail = out.detail.unwrap();
        let running = detail["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["status"] == "running")
            .count();
        assert_eq!(running, 1);
    }

    /// A list that was already legal says nothing extra, because there is
    /// nothing to say and every byte here is re-sent for the rest of the
    /// session.
    #[test]
    fn a_plan_that_breaks_no_rules_carries_no_correction() {
        let out = call(json!({ "items": [
            { "text": "one", "status": "running" },
            { "text": "two", "status": "pending" },
        ] }))
        .unwrap();
        // The headline has an em dash of its own; a correction is a line
        // that opens with one.
        let text = out.text();
        assert!(
            !text.lines().any(|line| line.starts_with('—')),
            "{text}"
        );
    }

    #[test]
    fn the_spellings_other_agents_use_are_taken_rather_than_argued_with() {
        let out = call(json!({ "items": [
            { "text": "one", "status": "completed" },
            { "text": "two", "status": "in_progress" },
            { "text": "three", "status": "todo" },
        ] }))
        .unwrap();
        let detail = out.detail.unwrap();
        assert_eq!(detail["items"][0]["status"], "done");
        assert_eq!(detail["items"][1]["status"], "running");
        assert_eq!(detail["items"][2]["status"], "pending");
    }

    #[test]
    fn a_status_nobody_recognises_says_what_the_three_are() {
        let error = call(json!({ "items": [{ "text": "one", "status": "maybe" }] })).unwrap_err();
        assert!(error.contains("`pending`, `running` or `done`"), "{error}");
    }

    #[test]
    fn an_empty_list_is_refused_rather_than_drawn_as_an_empty_card() {
        assert!(call(json!({ "items": [] })).is_err());
    }

    #[test]
    fn a_backlog_is_cut_to_a_plan_rather_than_refused() {
        let items: Vec<Value> = (0..MAX_ITEMS + 3)
            .map(|n| json!({ "text": format!("step {n}"), "status": "pending" }))
            .collect();
        let out = call(json!({ "items": items })).unwrap();

        let detail = out.detail.clone().unwrap();
        assert_eq!(detail["items"].as_array().unwrap().len(), MAX_ITEMS);
        // The front of the list, not the back: it is the part being worked on.
        assert_eq!(detail["items"][0]["text"], "step 0");

        let text = out.text();
        assert!(text.contains(&MAX_ITEMS.to_string()), "{text}");
        assert!(text.contains("dropped 3"), "{text}");
    }

    #[test]
    fn an_item_is_one_line_however_it_arrives() {
        let out = call(json!({ "items": [
            { "text": "  fix the\n  wrapping   bug  ", "status": "pending" },
        ] }))
        .unwrap();
        assert!(out.text().contains("○ fix the wrapping bug"));
        assert_eq!(out.text().lines().count(), 2, "a header and one item");
    }

    #[test]
    fn what_is_still_open_is_read_back_out_of_the_plan_the_model_was_handed() {
        let out = call(json!({ "items": [
            { "text": "read the handler", "status": "done" },
            { "text": "add the timeout", "status": "running" },
            { "text": "test it", "status": "pending" },
        ] }))
        .unwrap();
        assert_eq!(
            open_steps(&out.text()),
            vec!["add the timeout".to_string(), "test it".to_string()]
        );
    }

    #[test]
    fn a_finished_plan_has_nothing_open() {
        let out = call(json!({ "items": [
            { "text": "one", "status": "done" },
            { "text": "two", "status": "done" },
        ] }))
        .unwrap();
        assert!(open_steps(&out.text()).is_empty());
    }

    /// Neither the headline nor a repair note is a step.
    #[test]
    fn only_the_steps_are_read_as_steps() {
        let out = call(json!({ "items": [
            { "text": "one", "status": "running" },
            { "text": "two", "status": "running" },
        ] }))
        .unwrap();
        let open = open_steps(&out.text());
        assert_eq!(open, vec!["one".to_string(), "two".to_string()]);
    }

    /// A step written in Bengali is cut on a character, not a byte.
    #[test]
    fn a_long_item_in_a_non_latin_script_is_clipped_without_panicking() {
        let long = "প্রতিটি ".repeat(60);
        let out = call(json!({ "items": [{ "text": long, "status": "pending" }] })).unwrap();
        let item = out.detail.unwrap()["items"][0]["text"].as_str().unwrap().to_string();
        assert!(item.chars().count() <= MAX_CHARS);
        assert!(item.ends_with('…'));
    }
}
