# AGENTS.md

Guidance for AI coding agents (and humans) working in this repository.

## Tests: not allowed

This project does not allow tests. Do not write, generate, or suggest tests of any kind: no unit, integration, end-to-end (e2e), UI, snapshot, property-based, fuzz, or performance tests. Concretely:

- no `#[test]` functions and no `#[cfg(test)]` modules;
- no `tests/` directory and no e2e or browser test suites (Playwright, Cypress, etc.);
- no runnable code blocks in doc comments (doctests): describe behavior in prose, or mark an illustrative snippet ```` ```ignore ````;
- no test-only dependencies, fixtures, mocks, or helpers.

Don't propose tests in code reviews either. Check changes by building and linting (`cargo check`, `cargo clippy`) and by running the program.

## Interface design

[DESIGN.md](DESIGN.md) is the design system for the client: color, type, spacing and motion tokens, the panel layout, components, and the parity rules that make people and the agent equal actors in a file. Read it before building or changing any interface, and follow it exactly: no value outside that file may appear in the interface. If a design needs something it does not cover, update DESIGN.md first.

## Code design

Write code at two levels:

- **Structure:** how the system is divided into modules (functions, types, modules, crates, services) and what their interfaces look like. Each module should have a **simple interface** and a **powerful implementation**. The interface is the cost callers pay; the functionality is the benefit. Aim for benefit far greater than cost.
- **Details:** how the code inside each module reads: clear names, readable functions, no duplication, consistent formatting.

**Tie-breaking rule:** at module boundaries, depth wins. Inside the implementation, readability wins.

The examples at the end are in Rust.

---

### 1. Module structure (depth)

When designing or writing new code:

1. **Start from the caller.** Write the call site you wish existed before the implementation. Keep it to as few methods and parameters as possible.
2. **Make the common case trivial.** Choose sensible defaults so most callers pass nothing extra. Optional knobs are fine; required knobs are a cost.
3. **Pull complexity downward.** Handle tricky things (retries, caching, parsing, encoding, error recovery) inside the module instead of pushing them to callers via flags or config.
4. **Design somewhat general-purpose.** Shape the interface around the concept (e.g. `config.get(key)`), not around one caller's exact sequence of steps.
5. **Hide information.** Callers should not need to know file formats, storage details, call ordering, or internal data structures.
6. **Define errors out of existence where reasonable.** Prefer semantics that make errors impossible (e.g. removing a missing key is a no-op) over errors every caller must handle.

Structural red flags — avoid:

- **Shallow module:** interface nearly as complex as the implementation.
- **Pass-through method:** forwards arguments to another method with the same signature.
- **Classitis:** many tiny types that each do almost nothing and must be wired together by callers.
- **Information leakage:** the same design decision (format, protocol, ordering) known by several modules.
- **Temporal decomposition:** modules split by the order things happen (read → parse → validate) instead of by the knowledge they hide.
- **Required call ordering:** callers must call `init()` / `open()` / `setup()` in the right sequence.
- **Configuration explosion:** many parameters exposed instead of good defaults.
- **Repeated caller boilerplate:** several call sites performing the same multi-step dance.

### 2. Code inside modules (readability)

1. **Intention-revealing names.** Say what something is or does, not how. No abbreviations, noise words (`data`, `info`, `manager`) or misleading names. One word per concept across the codebase.
2. **Readable functions.** Read top to bottom at a single level of abstraction. Prefer 0–2 parameters; group related ones into a struct.
3. **No duplication.** Extract repeated logic into one place.
4. **No flag arguments.** A boolean that switches behavior usually means two functions are hiding in one.
5. **No side-effect surprises.** `get_x` must not modify state.
6. **Command-query separation.** A function either does something or answers something, not both.
7. **Small, focused internals.** Private helpers and internal types can be small; they are not part of the public interface.
8. **Consistent formatting.** Keep related code together; follow the project's existing style (`rustfmt`).
9. **Clear error handling.** Fail with meaningful messages. Don't return magic values (`-1`, empty strings, sentinel IDs) to signal errors: return `Result` with a meaningful error type, or `Option` when absence is a normal outcome.

### 3. Balancing rules

- **Function size:** split only when each piece is independently understandable and has a meaningful name. Never split to hit a line count; a longer function that reads clearly is fine.
- **Comments:** always document public interfaces (what it promises, parameters, units, edge cases, errors, panics). Implementation comments are rare and explain *why*, never *what*.
- **Number of types:** one responsibility per module, where a responsibility is *a piece of knowledge hidden*, not a single step.
- **Abstraction layers:** every layer must hide something or transform the abstraction. Remove layers that only forward calls.

### 4. Refactoring

- Merge shallow pieces that are always used together into one module with a single entry point.
- Move repeated caller boilerplate into the module.
- Replace required parameters with defaults; keep advanced options optional.
- Remove pass-through layers or give them a real responsibility.
- Inside modules: rename unclear identifiers, remove duplication, split flag-argument functions.
- Preserve behavior, update call sites, and note any public API changes.
- Don't over-merge: if combining modules mixes unrelated responsibilities or makes the implementation hard to follow, keep them separate. Depth is about hiding complexity, not about size.

### 5. Code review format

When reviewing code, respond with, highest-impact first (structure outranks naming and formatting):

1. **Depth verdict** per key module: Deep / Acceptable / Shallow, with one line of reasoning (interface cost vs. functionality).
2. **Structural red flags**, each with file/function and why it matters.
3. **Readability issues** (naming, duplication, flag arguments, side effects), grouped and prioritized.
4. **Suggested interface:** the simpler call site, before and after.
5. **Refactor steps**, ordered and minimal.

### 6. Self-tests before finishing

These are questions to ask yourself, not code tests.

- **Depth:** "To use this, how much must I know, compared to how much it does for me?" If about equal, it's shallow.
- **Readability:** "Could a new teammate read this function once and explain what it does?" If not, rename, restructure, or add a *why* comment.

---

### Examples

**Deep module over shallow pieces** — one entry point hides files, parsing, caching, nesting and defaults:

```rust
// ❌ every caller orchestrates ConfigFile::exists/read_raw/parse_json + ConfigCache::get/put
// ✅
pub struct Config {
    path: PathBuf,
    values: OnceCell<serde_json::Value>,
}

impl Config {
    /// Reads `app.json` in the working directory.
    pub fn new() -> Self { Self::at("app.json") }

    pub fn at(path: impl Into<PathBuf>) -> Self { /* ... */ }

    /// Returns the value at a dotted key (e.g. `"server.port"`), or `fallback`
    /// if the file, the key, or a value of type `T` is missing.
    pub fn get<T: DeserializeOwned>(&self, key: &str, fallback: T) -> T {
        /* loads lazily, caches, walks keys */
    }
}

let port: u16 = Config::new().get("server.port", 8080);
```

**No required call ordering:**

```rust
// ❌ client.connect()?; client.authenticate(&token)?; client.fetch("/orders")?;
// ✅
let client = ApiClient::new(url, token);
let orders: Vec<Order> = client.get("/orders")?; // connects and authenticates on first use
```

**Defaults instead of configuration explosion:**

```rust
// ❌ http_get(url, 3, 200, 2.0, 5000, true, false)?;
// ✅
http_get(url)?;
http_get_with(url, RequestOptions { timeout: Duration::from_secs(10), ..Default::default() })?;
```

**Define errors out of existence:**

```rust
// ❌ if session.contains("draft") { session.remove("draft")?; } // errors if missing
// ✅
session.remove("draft"); // no-op if "draft" is absent
```

**No flag arguments:**

```rust
// ❌ render_report(&report, true);
// ✅
render_report_as_pdf(&report);
render_report_as_html(&report);
```

**Command-query separation** — `&self` vs `&mut self` makes the difference visible in the signature:

```rust
// ❌ fn get_next_ticket(&mut self) -> Ticket // also removes it from the queue
// ✅
impl TicketQueue {
    /// Removes and returns the next ticket, or `None` if the queue is empty.
    pub fn take_next(&mut self) -> Option<Ticket> { /* ... */ }

    /// Returns the next ticket without removing it.
    pub fn peek_next(&self) -> Option<&Ticket> { /* ... */ }
}
```

**Explicit absence, meaningful errors:**

```rust
// ❌ fn find_user_index(&self, id: UserId) -> i64 // -1 if missing
// ✅
pub fn find_user(&self, id: UserId) -> Option<&User> { /* ... */ }

pub fn require_user(&self, id: UserId) -> Result<&User, NotFoundError> {
    self.find_user(id)
        .ok_or_else(|| NotFoundError::new(format!("user {id} does not exist")))
}
```

**Document the contract, comment the why:**

```rust
/// Converts an amount in cents to the target currency, in cents.
///
/// `rate` is units of target currency per 1 unit of source currency.
/// Rounds half-even to avoid systematic bias in batch conversions.
///
/// # Panics
///
/// Panics if `rate` is not greater than zero.
pub fn convert_cents(amount_cents: i64, rate: f64) -> i64 {
    assert!(rate > 0.0, "rate must be > 0, got {rate}");
    // Bankers' rounding: finance reconciles batches against this behavior.
    round_half_even(amount_cents as f64 * rate)
}
```
