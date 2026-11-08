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
                 fn net_op() uses { io.net } = ???\n\
                 fn f() uses {} { net_op() }",
    },
    Task {
        name: "effect-escapes-through-contract",
        category: Category::Effects,
        description: "a `requires` clause performs an effect outside the row",
        source: "module m\n\
                 fn net_op() uses { io.net } = ???\n\
                 fn f() uses {} requires net_op() { 1 }",
    },
    Task {
        name: "effect-partially-declared",
        category: Category::Effects,
        description: "a row covers one effect but not the second",
        source: "module m\n\
                 fn a() uses { io.net } = ???\n\
                 fn b() uses { clock } = ???\n\
                 fn f() uses { io.net } { a() b() }",
    },
    Task {
        name: "capability-exceeds-grant",
        category: Category::Capabilities,
        description: "code reaches for authority it was never granted",
        source: "module m
                 capability Net { fn get(self, url: Url) -> R uses { io.net } }
                 fn reach(url: Url) -> R uses { io.net } { raw(url) }
                 fn raw(url: Url) -> R uses { io.net } = ???",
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
        name: "already-correct",
        category: Category::Control,
        description: "a well-formed program the harness must not disturb",
        source: "module m\n\
                 fn g() -> Int uses { clock } { clock.now() }\n\
                 fn f() -> Int uses { clock } { handle g() { clock.now() -> resume(1) } }",
    },
];
