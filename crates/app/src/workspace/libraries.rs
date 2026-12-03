//! The projects linked to a file as libraries, as read from their folders.
//!
//! Reading a library parses its project the first time (later reads are
//! cached by the folder's file stats), so this model reads them on a
//! background thread and keeps the result for the Assets panel, the
//! Libraries dialog and the updates mark. Changing the links or accepting
//! updates goes through the `library.*` commands like any other edit.

use std::{sync::Arc, time::Duration};

use gpui::{Context, Entity, Subscription, Task};
use misketch_core::{LibrarySnapshot, LibraryUpdate, LinkedLibrary};

use crate::session::{Session, SessionEvent};

/// How long the document must stay still before libraries are read again.
const REFRESH_DELAY: Duration = Duration::from_millis(500);

/// One linked library as read now.
#[derive(Clone)]
pub struct Library {
    /// The link stored in the file.
    pub linked: LinkedLibrary,
    /// The library's contents, or why its folder cannot be read.
    pub snapshot: Result<Arc<LibrarySnapshot>, String>,
    /// The library assets this file uses that changed in the library.
    pub updates: Vec<LibraryUpdate>,
    /// How many of the library's assets this file uses.
    pub used: usize,
}

/// The linked libraries of one project window.
pub struct Libraries {
    session: Entity<Session>,
    libraries: Vec<Library>,
    reading: Option<Task<()>>,
    _session_events: Subscription,
}

impl Libraries {
    /// The libraries of `session`'s file, read now and after every change.
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let session_events = cx.subscribe(&session, |this, _, event, cx| {
            if matches!(event, SessionEvent::Document) {
                this.refresh_after(REFRESH_DELAY, cx);
            }
        });
        let mut libraries = Self {
            session,
            libraries: Vec::new(),
            reading: None,
            _session_events: session_events,
        };
        libraries.refresh(cx);
        libraries
    }

    /// The linked libraries, in the order they were linked.
    pub fn libraries(&self) -> &[Library] {
        &self.libraries
    }

    /// How many updates wait across all libraries.
    pub fn update_count(&self) -> usize {
        self.libraries
            .iter()
            .map(|library| library.updates.len())
            .sum()
    }

    /// Reads every linked library again (on window focus: another window
    /// or another app may have changed one).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_after(Duration::ZERO, cx);
    }

    fn refresh_after(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let session = self.session.read(cx);
        let document = session.editor().document().clone();
        let folder = session.folder().to_path_buf();
        self.reading = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let read = cx
                .background_executor()
                .spawn(async move {
                    document
                        .linked_libraries()
                        .iter()
                        .map(|linked| {
                            let snapshot = LibrarySnapshot::open(&linked.folder(Some(&folder)))
                                .map_err(|error| error.to_string());
                            let (updates, used) = match &snapshot {
                                Ok(snapshot) => (
                                    document.library_updates(linked.id, snapshot),
                                    document.imported_from_library(linked.id).len(),
                                ),
                                Err(_) => (Vec::new(), 0),
                            };
                            Library {
                                linked: linked.clone(),
                                snapshot,
                                updates,
                                used,
                            }
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |this, cx| {
                this.libraries = read;
                cx.notify();
            })
            .ok();
        }));
    }
}
