//! `layer.create` built where the person can watch it (DESIGN.md §9, *Claude
//! builds in view*): one layer at a time, the frame first and then its
//! children depth-first, a beat apart, all in one history entry. The result
//! is what the one command would have returned.

use std::collections::BTreeMap;
use std::thread;
use std::time::Duration;

use misketch_core::{Document, NodeId};
use misketch_editor::ActorId;
use serde_json::{Map, Value, json};

use super::EditorAccess;
use super::presence::FILE_CLOSED;

/// The pause between layers (DESIGN.md §9, `--build-step`).
const BUILD_STEP: Duration = Duration::from_millis(80);
/// The most one build's pauses add up to (DESIGN.md §9, `--build-limit`).
const BUILD_LIMIT: Duration = Duration::from_secs(4);
/// Closer than this, layers are placed together: a pause shorter than a
/// frame shows nothing.
const SHORTEST_STEP: Duration = Duration::from_millis(20);

const LAYER_CREATE: &str = "layer.create";

/// One layer to place: its own properties, or a whole group.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Step {
    /// The step that places its container; `None` for a top-level layer.
    under: Option<usize>,
    spec: Value,
}

/// Adds to `steps` those that build the layer `spec` and all it holds, under
/// the step `under`. A group is one step with everything in it, since it
/// takes its box from its children.
pub(super) fn plan(spec: &Value, under: Option<usize>, steps: &mut Vec<Step>) {
    let children = spec.get("children").and_then(Value::as_array);
    match children {
        Some(children) if spec.get("kind").and_then(Value::as_str) != Some("group") => {
            let mut own = spec.clone();
            if let Some(own) = own.as_object_mut() {
                own.remove("children");
            }
            let at = steps.len();
            steps.push(Step { under, spec: own });
            for child in children {
                plan(child, Some(at), steps);
            }
        }
        _ => steps.push(Step {
            under,
            spec: spec.clone(),
        }),
    }
}

/// The steps that build the whole tree of `layer.create` `arguments`.
pub(super) fn plan_tree(arguments: &Value) -> Vec<Step> {
    let mut steps = Vec::new();
    if let Some(layers) = arguments.get("layers").and_then(Value::as_array) {
        for spec in layers {
            plan(spec, None, &mut steps);
        }
    }
    steps
}

/// A tree being built by one actor: the steps placed so far, which join one
/// history entry until the build is finished, stopped or cancelled.
pub(super) struct Build {
    actor: ActorId,
    /// The call's `parent` and `index`, `null` when it has none.
    parent: Value,
    index: Value,
    placed: Vec<Step>,
    /// The layer each placed step made.
    ids: Vec<NodeId>,
    /// Every layer made, in the tree's order, for the result's `keys`.
    made: Vec<Made>,
    paused: Duration,
}

struct Made {
    key: Option<String>,
    id: NodeId,
    name: String,
}

impl Build {
    /// Nothing built yet, for `actor` with a call's `parent` and `index`.
    pub(super) fn new(actor: ActorId, parent: Value, index: Value) -> Self {
        Self {
            actor,
            parent,
            index,
            placed: Vec::new(),
            ids: Vec::new(),
            made: Vec::new(),
            paused: Duration::ZERO,
        }
    }

    /// How many steps are placed.
    pub(super) fn len(&self) -> usize {
        self.placed.len()
    }

    /// Whether what is built so far is the start of this call's tree.
    pub(super) fn begins(
        &self,
        actor: ActorId,
        parent: &Value,
        index: &Value,
        plan: &[Step],
    ) -> bool {
        self.actor == actor
            && self.parent == *parent
            && self.index == *index
            && plan.starts_with(&self.placed)
    }

    /// Places the next steps of `plan` after a beat: one, or a few at once
    /// when so many remain that the build would pass its limit.
    ///
    /// # Errors
    ///
    /// Why a layer could not be created; the ones before it stay.
    pub(super) fn advance(
        &mut self,
        access: &impl EditorAccess,
        plan: &[Step],
    ) -> Result<(), String> {
        let remaining = plan.len().saturating_sub(self.len());
        if remaining == 0 {
            return Ok(());
        }
        let left = BUILD_LIMIT.saturating_sub(self.paused);
        let beats = (left.as_millis() / SHORTEST_STEP.as_millis()).max(1) as usize;
        let together = remaining.div_ceil(beats);
        if !self.placed.is_empty() {
            let pause = (left / remaining.div_ceil(together) as u32).min(BUILD_STEP);
            // Waiting here, off the editor's thread, keeps the editor and the
            // person's work free meanwhile.
            thread::sleep(pause);
            self.paused += pause;
        }
        for step in &plan[self.len()..self.len() + together] {
            self.place(access, step.clone())?;
        }
        Ok(())
    }

    fn place(&mut self, access: &impl EditorAccess, step: Step) -> Result<(), String> {
        let actor = self.actor;
        let mut spec = step.spec.clone();
        let mut arguments = Map::new();
        match step.under {
            Some(under) => {
                arguments.insert("parent".into(), json!(self.ids[under]));
                // Alone, a layer without a position is centered in its
                // parent; inside a tree it sits at the parent's origin.
                if let Some(spec) = spec.as_object_mut()
                    && !spec.contains_key("x")
                    && !spec.contains_key("y")
                {
                    spec.insert("x".into(), json!(0));
                }
            }
            None => {
                if !self.parent.is_null() {
                    arguments.insert("parent".into(), self.parent.clone());
                }
                if let Some(index) = self.index.as_u64() {
                    let before = self
                        .placed
                        .iter()
                        .filter(|step| step.under.is_none())
                        .count();
                    arguments.insert("index".into(), json!(index.saturating_add(before as u64)));
                }
            }
        }
        arguments.insert("layers".into(), json!([spec]));
        let first = self.placed.is_empty();
        let tree = step.spec.clone();
        let (id, made) = access
            .call(move |editor| {
                if first {
                    editor.begin_gesture(actor);
                }
                let result = editor
                    .run_json(actor, LAYER_CREATE, Value::Object(arguments))
                    .map_err(|error| error.to_string())?;
                let id = result["ids"][0]
                    .as_u64()
                    .map(NodeId)
                    .ok_or_else(|| "The layer was created without an id.".to_owned())?;
                let mut made = Vec::new();
                note(editor.document(), id, &tree, &mut made);
                Ok::<_, String>((id, made))
            })
            .ok_or_else(|| FILE_CLOSED.to_owned())??;
        self.placed.push(step);
        self.ids.push(id);
        self.made.extend(made);
        Ok(())
    }

    /// Ends the build, selecting the top-level layers as the one command
    /// does, and returns its result.
    pub(super) fn finish(self, access: &impl EditorAccess) -> Value {
        let (actor, tops) = (self.actor, self.tops());
        access.call(move |editor| {
            let _ = editor.run_json(actor, "selection.set", json!({ "layers": tops }));
        });
        self.stop(access)
    }

    /// Ends the build keeping what it made, and returns that as the command's
    /// result.
    pub(super) fn stop(self, access: &impl EditorAccess) -> Value {
        let actor = self.actor;
        access.call(move |editor| editor.end_gesture(actor));
        let mut keys: BTreeMap<&str, NodeId> = BTreeMap::new();
        let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
        for made in &self.made {
            match &made.key {
                Some(key) => {
                    keys.insert(key, made.id);
                }
                None => *uses.entry(&made.name).or_default() += 1,
            }
        }
        // A name stands for a layer without a key when it is used once.
        for made in &self.made {
            if made.key.is_none() && uses[made.name.as_str()] == 1 {
                keys.entry(&made.name).or_insert(made.id);
            }
        }
        json!({ "ids": self.tops(), "keys": keys })
    }

    /// Removes everything the build made, and its history entry.
    pub(super) fn cancel(self, access: &impl EditorAccess) {
        let actor = self.actor;
        access.call(move |editor| editor.cancel_gesture(actor));
    }

    fn tops(&self) -> Vec<NodeId> {
        self.placed
            .iter()
            .zip(&self.ids)
            .filter(|(step, _)| step.under.is_none())
            .map(|(_, id)| *id)
            .collect()
    }
}

/// Notes the layer `id` built from `spec`, then the layers inside it that
/// the same step built.
fn note(document: &Document, id: NodeId, spec: &Value, made: &mut Vec<Made>) {
    made.push(Made {
        key: spec.get("key").and_then(Value::as_str).map(str::to_owned),
        id,
        name: document
            .node(id)
            .map(|node| node.name.clone())
            .unwrap_or_default(),
    });
    if let Some(specs) = spec.get("children").and_then(Value::as_array) {
        for (child, spec) in document.children(id).iter().zip(specs) {
            note(document, *child, spec, made);
        }
    }
}
