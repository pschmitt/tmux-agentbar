//! Agent states and the mapping from agent hook events to them.
//!
//! Claude Code and Codex share the hook payload schema: a JSON object on
//! stdin with `hook_event_name` and event-specific fields. The state lives
//! in pane options (`@agb_state`, `@agb_since`, `@agb_prompt`), so it costs
//! nothing while nobody looks and survives sidebar restarts.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Waiting for the next prompt, already seen.
    Idle,
    /// Finished a turn while the user looked elsewhere.
    Done,
    /// Busy with a turn.
    Working,
    /// Blocked on the user: a permission prompt or a question.
    Waiting,
    /// The turn ended with an error.
    Error,
}

impl State {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "idle" => Some(Self::Idle),
            "done" => Some(Self::Done),
            "working" => Some(Self::Working),
            "waiting" => Some(Self::Waiting),
            "error" => Some(Self::Error),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Done => "done",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Error => "error",
        }
    }

    /// How loudly a window should report this state; a window with several
    /// agents shows its most urgent one.
    pub fn urgency(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::Working => 1,
            Self::Done => 2,
            Self::Error => 3,
            Self::Waiting => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Done => "done",
            Self::Working => "working",
            Self::Waiting => "needs you",
            Self::Error => "error",
        }
    }
}

/// A pane's state options as listed, from either writer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options<'a> {
    pub state: &'a str,
    pub since: &'a str,
    pub prompt: &'a str,
}

/// The state shown for a pane, and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub state: Option<State>,
    pub since: Option<u64>,
    pub prompt: String,
    /// Written by tmux-harnessd (`@harness_*`), not by `tmux-agentbar hook`.
    pub harness: bool,
}

/// tmux-harnessd's `@harness_*` options win when `@harness_state` holds a
/// state we know (the daemon writes the same five values the hook does);
/// otherwise the `@agb_*` options of `tmux-agentbar hook` apply: hosts
/// without the daemon, and zellij.
pub fn resolve(harness: Options, agb: Options) -> Resolved {
    if let Some(state) = State::parse(harness.state) {
        return Resolved {
            state: Some(state),
            since: harness.since.parse().ok(),
            prompt: harness.prompt.into(),
            harness: true,
        };
    }
    Resolved {
        state: State::parse(agb.state),
        since: agb.since.parse().ok(),
        prompt: agb.prompt.into(),
        harness: false,
    }
}

/// What a hook event does to the pane's state.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Set the state and restart the clock.
    Set(State),
    /// A new prompt: working, with the prompt as the summary.
    Prompt(String),
    /// A model call starts (agy has no prompt event): working with this
    /// prompt, unless already working (the clock and summary stay).
    Begin(String),
    /// Back to working unless already working (keeps the clock running
    /// through tool calls; ends a permission wait once the tool ran).
    Resume,
    /// The turn ended: `done`, or `idle` when the user is looking at it.
    Finished,
    /// The session ended: forget everything.
    Clear,
    Ignore,
}

pub fn action_for(event: &Value) -> Action {
    // Claude and Codex send snake_case keys, Antigravity (agy) camelCase ones
    let name = event
        .get("hook_event_name")
        .or_else(|| event.get("hookEventName"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let field = |k: &str| event.get(k).and_then(Value::as_str).unwrap_or_default();
    match name {
        "PreInvocation" => Action::Begin(summarize(field("lastUserInput"), 160)),
        "PostInvocation" => Action::Resume,
        // A compaction restarts the session in the middle of a turn
        "SessionStart" if field("source") == "compact" => Action::Ignore,
        "SessionStart" => Action::Set(State::Idle),
        "UserPromptSubmit" => Action::Prompt(summarize(field("prompt"), 160)),
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => Action::Resume,
        "PermissionRequest" => Action::Set(State::Waiting),
        "Notification" => match field("notification_type") {
            "permission_prompt" | "elicitation_dialog" => Action::Set(State::Waiting),
            "" if field("message").contains("permission") => Action::Set(State::Waiting),
            _ => Action::Ignore,
        },
        "Stop" => Action::Finished,
        "StopFailure" => Action::Set(State::Error),
        "SessionEnd" => Action::Clear,
        _ => Action::Ignore,
    }
}

/// One line of at most `max` characters: whitespace collapsed, control
/// characters dropped, and safe to pass to tmux as a single argument (tmux
/// splits commands at arguments that end with `;`).
pub fn summarize(text: &str, max: usize) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        let word: String = word.chars().filter(|c| !c.is_control()).collect();
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word);
        if out.chars().count() > max {
            break;
        }
    }
    if out.chars().count() > max {
        out = out.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
    }
    while out.ends_with(';') {
        out.pop();
    }
    if out == "{" || out == "}" {
        out.clear();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn maps_claude_events() {
        assert_eq!(
            action_for(&json!({"hook_event_name": "UserPromptSubmit", "prompt": "fix\n the  bug"})),
            Action::Prompt("fix the bug".into())
        );
        assert_eq!(
            action_for(&json!({"hook_event_name": "Notification", "notification_type": "permission_prompt"})),
            Action::Set(State::Waiting)
        );
        assert_eq!(
            action_for(&json!({"hook_event_name": "Notification", "notification_type": "idle_prompt"})),
            Action::Ignore
        );
        assert_eq!(action_for(&json!({"hook_event_name": "PostToolUse"})), Action::Resume);
        assert_eq!(action_for(&json!({"hook_event_name": "Stop"})), Action::Finished);
        assert_eq!(
            action_for(&json!({"hook_event_name": "SessionStart", "source": "compact"})),
            Action::Ignore
        );
        assert_eq!(action_for(&json!({"hook_event_name": "SessionEnd"})), Action::Clear);
        assert_eq!(action_for(&json!({})), Action::Ignore);
        assert_eq!(
            action_for(&json!({"hookEventName": "PreInvocation", "lastUserInput": "fix\n it"})),
            Action::Begin("fix it".into())
        );
        assert_eq!(action_for(&json!({"hookEventName": "Stop"})), Action::Finished);
    }

    #[test]
    fn summarize_is_tmux_safe() {
        assert_eq!(summarize("a;", 10), "a");
        assert_eq!(summarize("{", 10), "");
        assert_eq!(summarize("one two three", 7), "one tw…");
        assert_eq!(summarize("x\u{7}y", 10), "xy");
    }

    #[test]
    fn harness_options_win_over_agb() {
        let h = Options {
            state: "waiting",
            since: "10",
            prompt: "from harness",
        };
        let a = Options {
            state: "working",
            since: "5",
            prompt: "from hook",
        };
        let r = resolve(h, a);
        assert_eq!(r.state, Some(State::Waiting));
        assert_eq!(
            (r.since, r.prompt.as_str(), r.harness),
            (Some(10), "from harness", true)
        );
        // Harness set, agb unset
        assert_eq!(resolve(h, Options::default()).state, Some(State::Waiting));
    }

    #[test]
    fn agb_is_the_fallback() {
        let a = Options {
            state: "done",
            since: "5",
            prompt: "p",
        };
        for harness_state in ["", "bogus"] {
            let r = resolve(
                Options {
                    state: harness_state,
                    since: "99",
                    prompt: "ignored",
                },
                a,
            );
            assert_eq!(r.state, Some(State::Done));
            assert_eq!((r.since, r.prompt.as_str(), r.harness), (Some(5), "p", false));
        }
        assert_eq!(resolve(Options::default(), Options::default()).state, None);
    }

    #[test]
    fn harness_values_map_to_states() {
        for (v, s) in [
            ("idle", State::Idle),
            ("done", State::Done),
            ("working", State::Working),
            ("waiting", State::Waiting),
            ("error", State::Error),
        ] {
            let h = Options {
                state: v,
                ..Default::default()
            };
            assert_eq!(resolve(h, Options::default()).state, Some(s));
        }
    }

    #[test]
    fn urgency_orders_states() {
        assert!(State::Waiting.urgency() > State::Done.urgency());
        assert!(State::Done.urgency() > State::Working.urgency());
        for s in ["idle", "done", "working", "waiting", "error"] {
            assert_eq!(State::parse(s).unwrap().as_str(), s);
        }
    }
}
