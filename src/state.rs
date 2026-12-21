//! Agent states, as tmux-harnessd reports them (`state` of a session).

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

/// One line of at most `max` characters: whitespace collapsed and control
/// characters dropped.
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
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarize_makes_one_line() {
        assert_eq!(summarize("a\n  b", 10), "a b");
        assert_eq!(summarize("one two three", 7), "one tw…");
        assert_eq!(summarize("x\u{7}y", 10), "xy");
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
