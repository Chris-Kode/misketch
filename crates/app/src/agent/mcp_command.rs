//! `misketch mcp [project]`: misketch's tools over stdio for an external MCP
//! client, such as Claude Code started by hand in the project folder.
//!
//! If a window has the project open, the calls are relayed to it, so the
//! person sees the edits live and they join that window's history.
//! Otherwise the project is opened here, without a window, and every edit
//! is saved as soon as it is made.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};

use misketch_agent::{EditorAccess, EditorTools, HttpEndpoint, proxy_stdio, serve_stdio};
use misketch_core::{Project, text};
use misketch_editor::{Editor, Event};

use crate::session::take_up_history;

/// Serves the project in `folder` (the working directory if `None`) until
/// the client closes stdin. Messages go to stderr; stdout carries only MCP.
pub fn run(folder: Option<PathBuf>) -> ExitCode {
    let folder = folder.unwrap_or_else(|| PathBuf::from("."));
    let result = Project::open(&folder)
        .map_err(|error| error.to_string())
        .and_then(|project| match HttpEndpoint::advertised_in(&project.state_folder()) {
            Some(endpoint) => proxy_stdio(&endpoint).map_err(|error| {
                format!("The misketch window stopped answering: {error}. Start the MCP server again.")
            }),
            None => serve_headless(project),
        });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("misketch mcp: {message}");
            ExitCode::FAILURE
        }
    }
}

fn serve_headless(project: Project) -> Result<(), String> {
    text::fonts::register_folder(&project.fonts_folder());
    let mut editor = Editor::new(project.document().clone(), project.assets().clone())
        .with_project_folder(project.folder());
    take_up_history(&mut editor, &project);
    let access = Headless(Arc::new(Mutex::new((editor, project))));
    serve_stdio(EditorTools::for_clients(access)).map_err(|error| error.to_string())
}

/// The editor of a project opened without a window, saved after each edit.
#[derive(Clone)]
struct Headless(Arc<Mutex<(Editor, Project)>>);

impl EditorAccess for Headless {
    fn call<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Editor) -> R + Send + 'static,
    ) -> Option<R> {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (editor, project) = &mut *guard;
        let result = work(editor);
        let changed = editor
            .drain_events()
            .iter()
            .any(|event| matches!(event, Event::Document(_) | Event::History | Event::Lagged));
        if changed {
            let saved = project
                .save(editor.document())
                .and_then(|()| project.save_history(&editor.stored_history()));
            if let Err(error) = saved {
                eprintln!("misketch mcp: {error}");
            }
        }
        Some(result)
    }
}
