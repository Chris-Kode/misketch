//! Reading `layer.create` arguments while Claude is still writing them: how
//! many layers they describe so far, and which parts are complete enough to
//! build.

use serde_json::{Map, Value};

use super::build::{Step, plan};

/// What can be told from arguments still being written.
#[derive(Debug, Default)]
pub(super) struct Written {
    /// Layers whose description has started.
    pub(super) layers: usize,
    /// The call's `parent` and `index`, `null` while not written.
    pub(super) parent: Value,
    pub(super) index: Value,
    /// The first top-level layer's properties written so far.
    pub(super) frame: Map<String, Value>,
    /// The steps that can already be built: the first top-level layer once
    /// its children have begun, then each complete child.
    pub(super) plan: Vec<Step>,
}

/// Reads `partial`, the start of the JSON arguments.
pub(super) fn read(partial: &str) -> Written {
    let mut written = Written::default();
    let Some(arguments) = Reader::new(partial).value() else {
        return written;
    };
    for (name, value) in arguments.fields() {
        match name.as_str() {
            "parent" => written.parent = value.complete().unwrap_or_default(),
            "index" => written.index = value.complete().unwrap_or_default(),
            "layers" => {
                written.layers = value.items().iter().map(count).sum();
                if let Some(first) = value.items().first() {
                    read_frame(first, &mut written);
                }
            }
            _ => {}
        }
    }
    written
}

/// Reads the first top-level layer into `written`.
fn read_frame(frame: &Json, written: &mut Written) {
    let mut children: Option<&[Json]> = None;
    for (name, value) in frame.fields() {
        if name == "children" {
            children = Some(value.items());
        } else if let Some(value) = value.complete() {
            written.frame.insert(name.clone(), value);
        }
    }
    // Its properties are complete once its children have begun. A group
    // cannot be built before all of them.
    let group = written.frame.get("kind").and_then(Value::as_str) == Some("group");
    let Some(children) = children.filter(|_| !group && written.frame.contains_key("kind")) else {
        return;
    };
    let mut own = written.frame.clone();
    own.insert("children".into(), Value::Array(Vec::new()));
    plan(&Value::Object(own), None, &mut written.plan);
    for child in children.iter().filter_map(Json::complete) {
        plan(&child, Some(0), &mut written.plan);
    }
}

/// The layers described in `layer`, itself included, once its kind is
/// written.
fn count(layer: &Json) -> usize {
    layer
        .fields()
        .iter()
        .map(|(name, value)| match name.as_str() {
            "kind" => 1,
            "children" => value.items().iter().map(count).sum(),
            _ => 0,
        })
        .sum()
}

/// A JSON value that may still be being written; containers say whether they
/// are closed. Fields keep the order they were written in.
enum Json {
    Scalar(Value),
    Object(Vec<(String, Json)>, bool),
    Array(Vec<Json>, bool),
}

impl Json {
    fn fields(&self) -> &[(String, Json)] {
        match self {
            Json::Object(fields, _) => fields,
            _ => &[],
        }
    }

    fn items(&self) -> &[Json] {
        match self {
            Json::Array(items, _) => items,
            _ => &[],
        }
    }

    /// The value, if all of it is written.
    fn complete(&self) -> Option<Value> {
        match self {
            Json::Scalar(value) => Some(value.clone()),
            Json::Object(fields, true) => fields
                .iter()
                .map(|(name, value)| Some((name.clone(), value.complete()?)))
                .collect::<Option<Map<_, _>>>()
                .map(Value::Object),
            Json::Array(items, true) => items.iter().map(Json::complete).collect(),
            Json::Object(_, false) | Json::Array(_, false) => None,
        }
    }
}

/// Reads the start of a JSON text. A string or number cut off by the end is
/// left out.
struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn peek(&mut self) -> Option<u8> {
        let rest = self.text.as_bytes().get(self.at..)?;
        let skipped = rest
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\n' | b'\r' | b'\t' | b',' | b':'))?;
        self.at += skipped;
        rest.get(skipped).copied()
    }

    fn value(&mut self) -> Option<Json> {
        match self.peek()? {
            b'{' => Some(self.object()),
            b'[' => Some(self.array()),
            b'"' => self.string().map(Json::Scalar),
            _ => self.literal().map(Json::Scalar),
        }
    }

    fn object(&mut self) -> Json {
        self.at += 1;
        let mut fields = Vec::new();
        loop {
            match self.peek() {
                Some(b'}') => {
                    self.at += 1;
                    return Json::Object(fields, true);
                }
                Some(b'"') => {}
                _ => return Json::Object(fields, false),
            }
            let Some(Value::String(name)) = self.string() else {
                return Json::Object(fields, false);
            };
            let Some(value) = self.value() else {
                return Json::Object(fields, false);
            };
            fields.push((name, value));
        }
    }

    fn array(&mut self) -> Json {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Some(b']') => {
                    self.at += 1;
                    return Json::Array(items, true);
                }
                // A stray closer would be read as a value forever.
                Some(b'}') | None => return Json::Array(items, false),
                Some(_) => {}
            }
            match self.value() {
                Some(item) => items.push(item),
                None => return Json::Array(items, false),
            }
        }
    }

    fn string(&mut self) -> Option<Value> {
        let bytes = self.text.as_bytes();
        let mut end = self.at + 1;
        while *bytes.get(end)? != b'"' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        let string = serde_json::from_str(&self.text[self.at..=end]).ok();
        self.at = end + 1;
        string
    }

    /// A number, `true`, `false` or `null`, once something follows it.
    fn literal(&mut self) -> Option<Value> {
        let length = self.text[self.at..].find([',', '}', ']', ' ', '\n', '\r', '\t'])?;
        let literal = serde_json::from_str(&self.text[self.at..self.at + length]).ok()?;
        self.at += length;
        Some(literal)
    }
}
