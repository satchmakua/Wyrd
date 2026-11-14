//! The `WyrdBench` v0 task set.
//!
//! Tasks are embedded rather than loaded from disk so a benchmark run is
//! reproducible by construction (§16.1) — no path resolution, no I/O, no ordering
//! surprises. Each task is a small program that is broken in one specific way,
//! spanning the checkable surface §7.1 names: syntax, effect discipline, resolution,
//! continuation affinity, authority, and the body rules for bindings and control flow.

/// What part of the checkable surface a task exercises.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// Lexical or syntactic structure.
    Syntax,
    /// Top-level name resolution.
    Resolution,
    /// Effect rows (§9.3) — the mechanism that leads (§2.4).
    Effects,
    /// One-shot continuation discipline (§9.3).
    Affinity,
    /// Authority: holding a capability for the effects performed (§9.4).
    Capabilities,
    /// Body rules: mutability, loop control, and `return` inside handler arms (§9.2).
    Bindings,
    /// Another language's syntax or names — `let mut`, `=>`, `print`, `null`,
    /// `xs.length()` — the mistakes a model trained on other languages makes first.
    Habits,
    /// A program that is already correct; the harness must leave it alone.
    Control,
}

/// One benchmark task.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Task {
    pub name: &'static str,
    pub category: Category,
    /// What a solver has to notice, in one line.
    pub description: &'static str,
    pub source: &'static str,
}

/// The v0 task set.
pub const TASKS: &[Task] = &[
    Task {
        name: "missing-close-brace",
        category: Category::Syntax,
        description: "a struct body is not closed",
        source: "module m\nstruct Site { id: SiteId ",
    },
    Task {
        name: "missing-close-paren",
        category: Category::Syntax,
        description: "a call is not closed",
        source: "module m\nfn f() { g(1 }",
    },
    Task {
        name: "missing-fn-body",
        category: Category::Syntax,
        description: "a function has a signature but no body or hole",
        source: "module m\nfn f() -> Int",
    },
    Task {
        name: "stray-token",
        category: Category::Syntax,
        description: "a stray character between items",
        source: "module m\n$\nfn f() { 1 }",
    },
    Task {
        name: "unterminated-string",
        category: Category::Syntax,
        description: "a string literal is not closed",
        source: "module m\nfn f() { g(\"oops) }",
    },
    Task {
        name: "duplicate-definition",
        category: Category::Resolution,
        description: "two top-level definitions share a name",
        source: "module m\nfn a() { 1 }\nfn a() { 2 }",
    },
    Task {
        name: "effect-escapes-declared-row",
        category: Category::Effects,
        description: "a body performs an effect its `uses` row does not cover",
        source: "module m\n\
                 fn draw() uses { random } = ???\n\
                 fn f() uses {} { draw() }",
    },
    Task {
        name: "effect-escapes-through-contract",
        category: Category::Effects,
        description: "a `requires` clause performs an effect outside the row",
        source: "module m\n\
                 fn draw() uses { random } = ???\n\
                 fn f() uses {} requires draw() { 1 }",
    },
    Task {
        name: "effect-partially-declared",
        category: Category::Effects,
        description: "a row covers one effect but not the second",
        source: "module m\n\
                 fn a() uses { random } = ???\n\
                 fn b() uses { clock } = ???\n\
                 fn f() uses { random } { a() b() }",
    },
    Task {
        name: "capability-exceeds-grant",
        category: Category::Capabilities,
        description: "code reaches for authority it was never granted",
        source: "module m
                 fn reach(url: Str) -> Result uses { io.net } { raw(url) }
                 fn raw(url: Str) -> Result uses { io.net } = ???",
    },
    Task {
        name: "ambient-filesystem",
        category: Category::Capabilities,
        description: "a file is read through an `fs` nothing supplied",
        source: "module m
                 fn load(path: Str) -> Result uses { io.fs.read } { fs.read(path) }",
    },
    Task {
        name: "capability-type-as-namespace",
        category: Category::Capabilities,
        description: "an operation is called on the capability's type, not a value of it",
        source: "module m
                 fn fetch(url: Str) -> Result uses { io.net } { Net.get(url) }",
    },
    Task {
        name: "untyped-capability-parameter",
        category: Category::Capabilities,
        description: "a parameter is used as a capability but not declared as one",
        source: "module m
                 fn send(api, body: Str) -> Result { api.post(\"https://a.example\", body) }",
    },
    Task {
        name: "grant-crosses-principal",
        category: Category::Capabilities,
        description: "code running as another principal leans on a grant context from outside",
        source: "module m
                 fn load(path: Str, fs: Fs) -> Str uses { io.fs.read } { fs.read(path).unwrap_or(\"\") }
                 fn main(me: Principal, fs: Fs) uses { io.fs.read } {
                     grant { fs: fs } in { as me.derive(\"agent:a\") { load(\"x\") } }
                 }",
    },
    Task {
        name: "continuation-resumed-twice",
        category: Category::Affinity,
        description: "a handler arm resumes its continuation more than once",
        source: "module m\n\
                 fn g() uses { clock } { clock.now() }\n\
                 fn f() { handle g() { clock.now() -> resume(resume(1)) } }",
    },
    Task {
        name: "resume-not-in-tail-position",
        category: Category::Affinity,
        description: "a handler arm does work after resuming",
        source: "module m\n\
                 fn g() uses { clock } { clock.now() }\n\
                 fn f() { handle g() { clock.now() -> g(resume(1)) } }",
    },
    Task {
        name: "assign-to-let",
        category: Category::Bindings,
        description: "a counter bound with `let` is incremented in a loop",
        source: "module m
                 fn count(xs: List) -> Int {
                     let n = 0
                     for x in xs { n += 1 }
                     n
                 }",
    },
    Task {
        name: "assign-to-parameter",
        category: Category::Bindings,
        description: "a parameter is reassigned without being declared `var`",
        source: "module m
                 fn countdown(n: Int) -> Int {
                     while n > 0 { n -= 1 }
                     n
                 }",
    },
    Task {
        name: "break-outside-loop",
        category: Category::Bindings,
        description: "a `break` with no loop to leave",
        source: "module m
                 fn first(xs: List) -> Int {
                     if xs == [] { break }
                     0
                 }",
    },
    Task {
        name: "return-in-handler-arm",
        category: Category::Bindings,
        description: "a handler arm tries to return from the enclosing function",
        source: "module m
                 fn now() -> Int uses { clock } { clock.now() }
                 fn frozen() -> Int { handle now() { clock.now() -> return 0 } }",
    },
    Task {
        name: "effect-through-function-value",
        category: Category::Effects,
        description: "a function declared pure passes an effectful one to `map`",
        source: "module m
                 fn shout(x: Int) -> Int { io.print(\"loud\")\n x }
                 fn each(xs: List) -> List uses {} { xs.map(shout) }",
    },
    Task {
        name: "let-mut",
        category: Category::Habits,
        description: "Rust's `let mut` for a mutable binding",
        source: "module m
                 fn total(xs: List) -> Int {
                     let mut sum = 0
                     for x in xs { sum += x }
                     sum
                 }",
    },
    Task {
        name: "fat-arrow",
        category: Category::Habits,
        description: "`=>` for a match arm's arrow",
        source: "module m
                 fn or_zero(x: Option) -> Int { match x { Some(v) => v, None -> 0 } }",
    },
    Task {
        name: "double-colon-path",
        category: Category::Habits,
        description: "Rust's `::` between path segments",
        source: "module m
                 fn counts() -> Map { Map::new() }",
    },
    Task {
        name: "map-literal",
        category: Category::Habits,
        description: "a Python or JavaScript map literal",
        source: "module m
                 fn ages() -> Map { {\"ada\": 36, \"alan\": 41} }",
    },
    Task {
        name: "import-prelude",
        category: Category::Habits,
        description: "an `import` of something the prelude already provides",
        source: "module m
                 import json
                 fn load(text: Str) -> Result { json.parse(text) }",
    },
    Task {
        name: "print-function",
        category: Category::Habits,
        description: "`print` for output, which Wyrd performs as `io.print`",
        source: "module m
                 fn main() uses { io.print } { print(\"hello\") }",
    },
    Task {
        name: "null",
        category: Category::Habits,
        description: "`null` for the absent value",
        source: "module m
                 fn nothing() -> Option { null }",
    },
    Task {
        name: "length-method",
        category: Category::Habits,
        description: "`.length()` for the prelude's `.len()`",
        source: "module m
                 fn size(xs: List) -> Int { xs.length() }",
    },
    Task {
        name: "len-function",
        category: Category::Habits,
        description: "Python's `len(xs)` for the method `xs.len()`",
        source: "module m
                 fn size(xs: List) -> Int { len(xs) }",
    },
    Task {
        name: "json-loads",
        category: Category::Habits,
        description: "Python's `json.loads` for `json.parse`",
        source: "module m
                 fn load(text: Str) -> Result { json.loads(text) }",
    },
    Task {
        name: "rust-closure",
        category: Category::Habits,
        description: "Rust's `|x| …` for a function literal",
        source: "module m
                 fn doubled(xs: List) -> List { xs.map(|x| x * 2) }",
    },
    Task {
        name: "arrow-function",
        category: Category::Habits,
        description: "JavaScript's `x => …` for a function literal",
        source: "module m
                 fn positive(xs: List) -> List { xs.filter(x => x > 0) }",
    },
    Task {
        name: "python-lambda",
        category: Category::Habits,
        description: "Python's `lambda x: …` for a function literal",
        source: "module m
                 fn by_count(xs: List) -> List { xs.sorted_by(lambda e: -e.count) }",
    },
    Task {
        name: "nested-function",
        category: Category::Habits,
        description: "a named function declared inside a body",
        source: "module m
                 fn total(xs: List) -> Int {
                     fn square(x) { x * x }
                     xs.map(square).sum()
                 }",
    },
    Task {
        name: "write-to-captured",
        category: Category::Bindings,
        description: "a function literal adds to a variable it closed over",
        source: "module m
                 fn total(xs: List) -> Int {
                     var sum = 0
                     xs.map(fn(x) { sum += x })
                     sum
                 }",
    },
    Task {
        name: "undefined-helper",
        category: Category::Resolution,
        description: "a call to a helper nothing defines yet",
        source: "module m
                 fn report(xs: List) -> Str { summarize(xs) }",
    },
    Task {
        name: "already-correct",
        category: Category::Control,
        description: "a well-formed program the harness must not disturb",
        source: "module m\n\
                 fn g() -> Int uses { clock } { clock.now() }\n\
                 fn f() -> Int uses { clock } { handle g() { clock.now() -> resume(1) } }",
    },
];
