//! Edits from a client that does not open runs itself (Claude Code in a
//! terminal reaching an open window through `misketch mcp`) are grouped into
//! a run named after the client, so they head one group in history and can
//! be reverted as one step. The run ends after a quiet period.

use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use misketch_editor::{ActorId, RunId, RunOutcome};

use super::EditorAccess;

/// How long without edits before a client's run ends.
const QUIET_PERIOD: Duration = Duration::from_secs(8);
/// How often the end of a run is checked for.
const CHECK_EVERY: Duration = Duration::from_millis(500);

/// The run opened for a client's edits, if one is open.
#[derive(Default)]
pub(super) struct ClientRuns {
    client: Mutex<Option<String>>,
    open: Arc<Mutex<Option<OpenRun>>>,
}

struct OpenRun {
    run: RunId,
    last_edit: Instant,
}

impl ClientRuns {
    /// Remembers the client's name for the runs opened for it.
    pub(super) fn set_client(&self, client: &str) {
        *lock(&self.client) = Some(client.to_owned());
    }

    /// Records an edit by `actor`: joins the client's open run, or opens one
    /// when the actor has no run (an agent run started by the app is left
    /// alone).
    pub(super) fn note_edit<A: EditorAccess>(&self, access: &A, actor: ActorId) {
        let mut open = lock(&self.open);
        if let Some(current) = open.as_mut() {
            current.last_edit = Instant::now();
            return;
        }
        let request = match lock(&self.client).as_deref() {
            Some(client) => format!("Changes from {client}"),
            None => "Changes from an MCP client".to_owned(),
        };
        let opened = access
            .call(move |editor| match editor.history().open_run(actor) {
                Some(_) => None,
                None => editor.begin_run(actor, request),
            })
            .flatten();
        let Some(run) = opened else { return };
        *open = Some(OpenRun {
            run,
            last_edit: Instant::now(),
        });
        let open = self.open.clone();
        let access = access.clone();
        let _ = thread::Builder::new()
            .name("misketch-client-run".into())
            .spawn(move || close_when_quiet(&open, &access, actor));
    }
}

fn close_when_quiet<A: EditorAccess>(open: &Mutex<Option<OpenRun>>, access: &A, actor: ActorId) {
    loop {
        thread::sleep(CHECK_EVERY);
        let mut current = lock(open);
        let Some(run) = current.as_ref() else { return };
        if run.last_edit.elapsed() < QUIET_PERIOD {
            continue;
        }
        let run = run.run;
        *current = None;
        drop(current);
        access.call(move |editor| {
            // Someone may have ended it, or the app opened its own run.
            if editor.history().open_run(actor) == Some(run) {
                editor.end_run(actor, RunOutcome::Done);
            }
        });
        return;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
