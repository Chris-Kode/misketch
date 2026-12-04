//! What happens in threads that the person should hear of: read aloud by a
//! screen reader (DESIGN.md §11) and, while misketch is not in front, posted
//! as a system notification (DESIGN.md §8, *Notifications*).

use super::ThreadId;

/// One thing that happened in a thread.
#[derive(Clone, Debug)]
pub struct News {
    /// The thread.
    pub thread: ThreadId,
    /// Its title.
    pub title: String,
    /// What happened.
    pub what: Happened,
}

/// What happened in a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Happened {
    /// A run started.
    Started,
    /// A message waits for the working run to end.
    Queued,
    /// The working run does something else now: the activity words.
    Doing(String),
    /// Claude asked a question.
    NeedsAnswer,
    /// A run finished with this many changes.
    Finished(usize),
    /// A run was stopped or failed.
    Stopped,
}

impl News {
    /// The sentence that says it (DESIGN.md §11).
    pub fn words(&self) -> String {
        let title = &self.title;
        match &self.what {
            Happened::Started => format!("Claude started in {title}"),
            Happened::Queued => format!("Message queued in {title}"),
            Happened::Doing(activity) => format!("Claude is {activity}"),
            Happened::NeedsAnswer => format!("Claude needs an answer in {title}"),
            Happened::Finished(changes) => {
                let changes = match changes {
                    0 => "no changes".to_owned(),
                    1 => "1 change".to_owned(),
                    count => format!("{count} changes"),
                };
                format!("Claude finished in {title}: {changes}")
            }
            Happened::Stopped => format!("Claude stopped in {title}"),
        }
    }

    /// Whether it ends the person's wait, so it is worth a notification.
    pub fn ends_a_wait(&self) -> bool {
        matches!(
            self.what,
            Happened::NeedsAnswer | Happened::Finished(_) | Happened::Stopped
        )
    }
}
