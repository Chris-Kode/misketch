//! Tool calls reach the editor through the session's [`RemoteEditor`].

use misketch_agent::EditorAccess;
use misketch_editor::Editor;

use crate::session::RemoteEditor;

impl EditorAccess for RemoteEditor {
    fn call<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Editor) -> R + Send + 'static,
    ) -> Option<R> {
        RemoteEditor::call(self, work)
    }
}
