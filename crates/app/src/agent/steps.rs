//! What a reply's run did (DESIGN.md §8, *Steps line*): a step per tool
//! call with its label, source, state, times and error, and what the run
//! cost. Kept on the reply, and read back as the words of its steps line.

use misketch_agent::ToolSource;
use serde::{Deserialize, Serialize};

/// How a step stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// The call has not returned.
    Running,
    /// It returned.
    Done,
    /// It returned an error, or the run ended before it returned.
    Failed,
}

/// One tool call, as kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Step {
    label: String,
    source: ToolSource,
    state: StepState,
    /// Milliseconds since the Unix epoch.
    started: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// The call's id while it runs.
    #[serde(skip)]
    call: String,
}

/// A run's record: its steps, how long it took and what it cost.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunLog {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    steps: Vec<Step>,
    /// Milliseconds since the Unix epoch.
    started: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tokens: Option<u64>,
}

/// A reply's steps line, and the steps it opens to.
#[derive(Clone, Debug, PartialEq)]
pub struct StepsLine {
    /// The run works: the agent's marker leads the words.
    pub working: bool,
    /// `3 steps · ` before the current step, while there is more than one.
    pub count: Option<String>,
    /// The words that truncate first: the current step, or the finished
    /// run's summary.
    pub words: String,
    /// The current step's running time, ` · 12s`.
    pub time: Option<String>,
    /// The steps, shown while the line is open.
    pub steps: Vec<StepRow>,
    /// `$0.12 · 18.2k tokens`, when known.
    pub spent: Option<String>,
}

/// One step of an open steps line.
#[derive(Clone, Debug, PartialEq)]
pub struct StepRow {
    /// What it did.
    pub label: String,
    /// How it stands.
    pub state: StepState,
    /// `0.4s`, `12s`, `1m 12s`.
    pub duration: String,
    /// Why it failed.
    pub error: Option<String>,
}

/// What a finished run changed, for its summary.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Changed {
    pub count: usize,
    pub reverted: bool,
}

impl RunLog {
    /// A run starting at `now`.
    pub(super) fn new(now: u64) -> Self {
        Self {
            steps: Vec::new(),
            started: now,
            ended: None,
            cost_usd: None,
            tokens: None,
        }
    }

    /// The tool call `call` began, or says more about itself: a call still
    /// being written is one step, whose label changes.
    pub(super) fn begin(&mut self, call: String, source: ToolSource, label: String, now: u64) {
        if let Some(step) = self.running(&call) {
            step.label = label;
            return;
        }
        self.steps.push(Step {
            label,
            source,
            state: StepState::Running,
            started: now,
            ended: None,
            error: None,
            call,
        });
    }

    /// The tool call `call` returned, with `error` if it failed. Nothing
    /// happens for a call that is not running.
    pub(super) fn finish(&mut self, call: &str, error: Option<String>, now: u64) {
        if let Some(step) = self.running(call) {
            step.state = match error {
                Some(_) => StepState::Failed,
                None => StepState::Done,
            };
            step.error = error;
            step.ended = Some(now);
        }
    }

    fn running(&mut self, call: &str) -> Option<&mut Step> {
        self.steps
            .iter_mut()
            .find(|step| step.call == call && step.state == StepState::Running)
    }

    /// The run ended: steps still running did not return.
    pub(super) fn end(&mut self, now: u64) {
        for step in &mut self.steps {
            if step.state == StepState::Running {
                step.state = StepState::Failed;
                step.error = Some("The run ended before this finished.".to_owned());
                step.ended = Some(now);
            }
        }
        self.ended.get_or_insert(now);
    }

    /// Ends a run cut off by quitting, at the last time it is known to have
    /// worked.
    pub(super) fn end_cut_off(&mut self) {
        let last = self
            .steps
            .iter()
            .map(|step| step.ended.unwrap_or(step.started))
            .fold(self.started, u64::max);
        self.end(last);
    }

    /// Notes what the run cost: US dollars, if known, and tokens.
    pub(super) fn spent(&mut self, cost_usd: Option<f64>, tokens: u64) {
        self.cost_usd = cost_usd;
        self.tokens = (tokens > 0).then_some(tokens);
    }

    /// The line while the run works, at `now`.
    pub(super) fn working_line(&self, now: u64) -> StepsLine {
        let current = self
            .steps
            .iter()
            .rev()
            .find(|step| step.state == StepState::Running);
        let (words, since) = match current {
            Some(step) => (step.label.clone(), step.started),
            None => {
                let since = self
                    .steps
                    .iter()
                    .filter_map(|step| step.ended)
                    .fold(self.started, u64::max);
                ("working".to_owned(), since)
            }
        };
        StepsLine {
            working: true,
            count: (self.steps.len() > 1).then(|| format!("{} · ", steps(self.steps.len()))),
            words,
            time: Some(format!(" · {}", seconds(now.saturating_sub(since) / 1000))),
            steps: self.rows(now),
            spent: None,
        }
    }

    /// The line of the finished run that changed `changed`: `3 steps · 2
    /// changes · 48s`. `None` for a run that neither called a tool nor
    /// changed the file.
    pub(super) fn finished_line(&self, changed: Changed) -> Option<StepsLine> {
        if self.steps.is_empty() && changed.count == 0 {
            return None;
        }
        let ended = self.ended.unwrap_or(self.started);
        let mut words = Vec::new();
        if !self.steps.is_empty() {
            words.push(steps(self.steps.len()));
        }
        words.push(super::view::changes_or_none(changed.count));
        words.push(seconds(ended.saturating_sub(self.started) / 1000));
        if changed.reverted {
            words.push("reverted".to_owned());
        }
        Some(StepsLine {
            working: false,
            count: None,
            words: words.join(" · "),
            time: None,
            steps: self.rows(ended),
            spent: self.spent_words(),
        })
    }

    fn rows(&self, now: u64) -> Vec<StepRow> {
        self.steps
            .iter()
            .map(|step| StepRow {
                label: step.label.clone(),
                state: step.state,
                duration: duration(step.ended.unwrap_or(now).saturating_sub(step.started)),
                error: step.error.clone(),
            })
            .collect()
    }

    fn spent_words(&self) -> Option<String> {
        cost_words(self.cost_usd, self.tokens)
    }
}

/// What several runs cost together, as far as Claude Code reported it.
#[derive(Default)]
pub struct Spending {
    cost_usd: Option<f64>,
    tokens: u64,
}

impl Spending {
    /// Counts one run.
    pub fn add(&mut self, log: &RunLog) {
        if let Some(cost) = log.cost_usd {
            self.cost_usd = Some(self.cost_usd.unwrap_or(0.) + cost);
        }
        self.tokens += log.tokens.unwrap_or(0);
    }

    /// `$1.24 · 182.0k tokens`; `None` when nothing was reported.
    pub fn words(&self) -> Option<String> {
        cost_words(self.cost_usd, (self.tokens > 0).then_some(self.tokens))
    }
}

/// `$0.12 · 18.2k tokens`, whichever are known.
fn cost_words(cost_usd: Option<f64>, tokens: Option<u64>) -> Option<String> {
    let cost = cost_usd.map(|cost| match cost {
        cost if cost < 0.01 => "<$0.01".to_owned(),
        cost => format!("${cost:.2}"),
    });
    let tokens = tokens.map(|tokens| match tokens {
        count if count < 1_000 => format!("{count} tokens"),
        count if count < 1_000_000 => format!("{:.1}k tokens", count as f64 / 1_000.),
        count => format!("{:.1}M tokens", count as f64 / 1_000_000.),
    });
    let words: Vec<String> = cost.into_iter().chain(tokens).collect();
    (!words.is_empty()).then(|| words.join(" · "))
}

/// The line of a reply whose steps were not kept: what its run changed.
pub(super) fn changes_line(changed: Changed) -> StepsLine {
    let mut words = super::view::changes_or_none(changed.count);
    if changed.reverted {
        words.push_str(" · reverted");
    }
    StepsLine {
        working: false,
        count: None,
        words,
        time: None,
        steps: Vec::new(),
        spent: None,
    }
}

fn steps(count: usize) -> String {
    match count {
        1 => "1 step".to_owned(),
        count => format!("{count} steps"),
    }
}

/// A step's duration: tenths under ten seconds.
fn duration(millis: u64) -> String {
    match millis {
        millis if millis < 10_000 => format!("{:.1}s", millis as f64 / 1000.),
        millis => seconds(millis / 1000),
    }
}

/// `48s`, `1m 12s`.
pub(super) fn seconds(seconds: u64) -> String {
    match seconds {
        seconds if seconds < 60 => format!("{seconds}s"),
        seconds => format!("{}m {}s", seconds / 60, seconds % 60),
    }
}
