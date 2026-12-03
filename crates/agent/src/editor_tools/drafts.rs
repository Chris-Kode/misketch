//! Building from `layer.create` calls Claude is still writing: the cursor
//! goes to where the frame will be, and each of its children is built as soon
//! as it is complete. The call, when it arrives, takes the build over; one
//! that never does is removed.
//!
//! One thread per [`super::EditorTools`] does the work, so that reading the
//! stream never waits for the editor.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use misketch_editor::ActorId;
use serde_json::{Value, json};

use super::EditorAccess;
use super::build::Build;
use super::partial::Written;
use super::presence::Presence;
use super::travel;

enum Request {
    Written(String, Box<Written>),
    /// The call of this id is over, or will never come.
    Drop(String),
    DropAll,
    /// A `layer.create` call arrived and takes what is built.
    Take(Sender<Option<Build>>),
}

/// The handle callers hold; the thread does the work. Every method but
/// [`Drafts::take`] only queues work.
pub(super) struct Drafts {
    requests: Sender<Request>,
}

impl Drafts {
    pub(super) fn start<A: EditorAccess>(access: A, presence: Arc<Presence>) -> Self {
        let (requests, receiver) = mpsc::channel();
        let worker = Worker {
            access,
            presence,
            open: None,
            closed: HashSet::new(),
        };
        // Without a worker nothing is built early and `take` finds nothing.
        let _ = thread::Builder::new()
            .name("misketch-agent-drafts".into())
            .spawn(move || worker.serve(&receiver));
        Self { requests }
    }

    /// The arguments of the call `call` read this far.
    pub(super) fn written(&self, call: String, written: Written) {
        let _ = self
            .requests
            .send(Request::Written(call, Box::new(written)));
    }

    /// Removes what was built for the call `call`, unless the call took it.
    pub(super) fn drop_call(&self, call: String) {
        let _ = self.requests.send(Request::Drop(call));
    }

    /// Removes what was built for calls that have not arrived.
    pub(super) fn drop_all(&self) {
        let _ = self.requests.send(Request::DropAll);
    }

    /// Hands over what is built, after the work queued so far.
    pub(super) fn take(&self) -> Option<Build> {
        let (reply, answer) = mpsc::channel();
        self.requests.send(Request::Take(reply)).ok()?;
        answer.recv().ok()?
    }
}

/// A build in progress for a call still being written.
struct Open {
    call: String,
    /// Nothing until the frame's first step can be placed.
    build: Option<Build>,
    travelled: bool,
}

struct Worker<A> {
    access: A,
    presence: Arc<Presence>,
    open: Option<Open>,
    /// Calls that were taken or dropped: later pieces of them are ignored.
    closed: HashSet<String>,
}

impl<A: EditorAccess> Worker<A> {
    fn serve(mut self, requests: &Receiver<Request>) {
        for request in requests {
            match request {
                Request::Written(call, written) => self.follow(call, &written),
                Request::Drop(call) => {
                    if self.open.as_ref().is_some_and(|open| open.call == call) {
                        self.cancel();
                    }
                    self.closed.insert(call);
                }
                Request::DropAll => self.cancel(),
                Request::Take(reply) => {
                    let build = self.open.take().and_then(|open| {
                        self.closed.insert(open.call);
                        open.build
                    });
                    let _ = reply.send(build);
                }
            }
        }
        self.cancel();
    }

    /// Removes what was built for the open call.
    fn cancel(&mut self) {
        if let Some(open) = self.open.take() {
            self.discard(open);
        }
    }

    /// Removes what was built for `open` and ignores the rest of its call.
    fn discard(&mut self, open: Open) {
        if let Some(build) = open.build {
            build.cancel(&self.access);
        }
        self.closed.insert(open.call);
    }

    /// Catches the build up with what is written of the call `call`.
    fn follow(&mut self, call: String, written: &Written) {
        if self.closed.contains(&call) {
            return;
        }
        // One call is built from at a time.
        let mut open = self.open.take().unwrap_or_else(|| Open {
            call: call.clone(),
            build: None,
            travelled: false,
        });
        if open.call != call || self.catch_up(&mut open, written) {
            self.open = Some(open);
        } else {
            // The call itself will say what is wrong with it.
            self.discard(open);
        }
    }

    /// Builds what `written` has that `open` does not. `false` if what is
    /// built can no longer be the start of the call.
    fn catch_up(&self, open: &mut Open, written: &Written) -> bool {
        let Ok(visit) = self.presence.visit() else {
            return false;
        };
        let actor = visit.actor();
        if !open.travelled && written.frame.contains_key("x") && written.frame.contains_key("y") {
            open.travelled = true;
            self.travel_to_frame(actor, written);
        }
        if written.plan.is_empty() {
            return true;
        }
        let build = open.build.get_or_insert_with(|| {
            Build::new(actor, written.parent.clone(), written.index.clone())
        });
        // An older piece of the call has less than is built; one that says
        // something else about it (a `parent` written after the layers)
        // means the build is in the wrong place.
        if build.len() <= written.plan.len()
            && !build.begins(actor, &written.parent, &written.index, &written.plan)
        {
            return false;
        }
        while build.len() < written.plan.len() {
            if !self.presence.note_edit() || build.advance(&self.access, &written.plan).is_err() {
                return false;
            }
        }
        true
    }

    /// Moves the cursor to where the frame being written will go.
    fn travel_to_frame(&self, actor: ActorId, written: &Written) {
        let arguments = json!({
            "parent": written.parent,
            "layers": [Value::Object(written.frame.clone())],
        });
        self.access.call(move |editor| {
            if let Some(target) = travel::target(editor, actor, &Value::Null, &arguments) {
                travel::move_cursor(editor, actor, target.bounds);
            }
        });
    }
}
