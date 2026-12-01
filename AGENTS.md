# AGENTS.md

Guidance for AI coding agents (and humans) working in this repository.

## Code design

Write code at two levels:

- **Structure:** how the system is divided into modules (functions, classes, packages, services) and what their interfaces look like. Each module should have a **simple interface** and a **powerful implementation**. The interface is the cost callers pay; the functionality is the benefit. Aim for benefit far greater than cost.
- **Details:** how the code inside each module reads: clear names, readable functions, no duplication, consistent formatting.

**Tie-breaking rule:** at module boundaries, depth wins. Inside the implementation, readability wins.

These rules are language-agnostic. Examples below are TypeScript for illustration only; apply the idea, not the syntax.

---

### 1. Module structure (depth)

When designing or writing new code:

1. **Start from the caller.** Write the call site you wish existed before the implementation. Keep it to as few methods and parameters as possible.
2. **Make the common case trivial.** Choose sensible defaults so most callers pass nothing extra. Optional knobs are fine; required knobs are a cost.
3. **Pull complexity downward.** Handle tricky things (retries, caching, parsing, encoding, error recovery) inside the module instead of pushing them to callers via flags or config.
4. **Design somewhat general-purpose.** Shape the interface around the concept (e.g. `config.get(key)`), not around one caller's exact sequence of steps.
5. **Hide information.** Callers should not need to know file formats, storage details, call ordering, or internal data structures.
6. **Define errors out of existence where reasonable.** Prefer semantics that make errors impossible (e.g. deleting a missing key is a no-op) over exceptions every caller must handle.

Structural red flags — avoid:

- **Shallow module:** interface nearly as complex as the implementation.
- **Pass-through method:** forwards arguments to another method with the same signature.
- **Classitis:** many tiny classes that each do almost nothing and must be wired together by callers.
- **Information leakage:** the same design decision (format, protocol, ordering) known by several modules.
- **Temporal decomposition:** modules split by the order things happen (read → parse → validate) instead of by the knowledge they hide.
- **Required call ordering:** callers must call `init()` / `open()` / `setup()` in the right sequence.
- **Configuration explosion:** many parameters exposed instead of good defaults.
- **Repeated caller boilerplate:** several call sites performing the same multi-step dance.

### 2. Code inside modules (readability)

1. **Intention-revealing names.** Say what something is or does, not how. No abbreviations, noise words (`data`, `info`, `manager`) or misleading names. One word per concept across the codebase.
2. **Readable functions.** Read top to bottom at a single level of abstraction. Prefer 0–2 parameters; group related ones into an object.
3. **No duplication.** Extract repeated logic into one place.
4. **No flag arguments.** A boolean that switches behavior usually means two functions are hiding in one.
5. **No side-effect surprises.** `get_x` must not modify state.
6. **Command-query separation.** A function either does something or answers something, not both.
7. **Small, focused internals.** Private helpers and internal classes can be small; they are not part of the public interface.
8. **Consistent formatting.** Keep related code together; follow the project's existing style.
9. **Clear error handling.** Fail with meaningful messages. Don't return magic values (`-1`, `None`, `null`) to signal errors when the language offers better options.

### 3. Balancing rules

- **Function size:** split only when each piece is independently understandable and has a meaningful name. Never split to hit a line count; a longer function that reads clearly is fine.
- **Comments:** always document public interfaces (what it promises, parameters, units, edge cases, errors). Implementation comments are rare and explain *why*, never *what*.
- **Number of classes:** one responsibility per module, where a responsibility is *a piece of knowledge hidden*, not a single step.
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

- **Depth:** "To use this, how much must I know, compared to how much it does for me?" If about equal, it's shallow.
- **Readability:** "Could a new teammate read this function once and explain what it does?" If not, rename, restructure, or add a *why* comment.

---

### Examples

**Deep module over shallow pieces** — one entry point hides files, parsing, caching, nesting and defaults:

```ts
// ❌ every caller orchestrates ConfigFile.exists/readRaw/parseJson + ConfigCache.get/put
// ✅
class Config {
  constructor(private readonly path = "app.json") {}

  /** Returns the value at a dotted key (e.g. "server.port"), or `fallback` if absent. */
  get<T>(key: string, fallback: T): T { /* loads lazily, caches, walks keys */ }
}

const port = new Config().get("server.port", 8080);
```

**No required call ordering:**

```ts
// ❌ await client.connect(); await client.authenticate(token); await client.fetch("/orders");
// ✅
const client = new ApiClient({ url, token });
const orders = await client.get("/orders"); // connects and authenticates on first use
```

**Defaults instead of configuration explosion:**

```ts
// ❌ httpGet(url, 3, 200, 2.0, 5000, true, false);
// ✅
httpGet(url);
httpGet(url, { timeoutMs: 10_000 });
```

**Define errors out of existence:**

```ts
// ❌ if (session.has("draft")) session.remove("draft"); // throws if missing
// ✅
session.remove("draft"); // safe whether or not "draft" exists
```

**No flag arguments:**

```ts
// ❌ renderReport(report, true);
// ✅
renderReportAsPdf(report);
renderReportAsHtml(report);
```

**Command-query separation:**

```ts
// ❌ getNextTicket(queue) that also shifts the queue
// ✅
function takeNextTicket(queue: TicketQueue): Ticket { /* removes and returns */ }
function peekNextTicket(queue: TicketQueue): Ticket | undefined { /* read-only */ }
```

**Explicit absence, meaningful errors:**

```ts
// ❌ users.findIndex(u => u.id === id); // -1 if missing
// ✅
function findUser(id: string): User | undefined { /* ... */ }

function requireUser(id: string): User {
  const user = findUser(id);
  if (!user) throw new NotFoundError(`User ${id} does not exist`);
  return user;
}
```

**Document the contract, comment the why:**

```ts
/**
 * Converts an amount in cents to the target currency, in cents.
 * Rounds half-even to avoid systematic bias in batch conversions.
 * @param rate units of target currency per 1 unit of source currency; must be > 0
 */
export function convertCents(amountCents: number, rate: number): number {
  // Bankers' rounding: finance reconciles batches against this behavior.
  return roundHalfEven(amountCents * rate);
}
```
