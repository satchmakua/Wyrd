//! The `WyrdBench` v0 task set.
//!
//! Tasks are embedded rather than loaded from disk so a benchmark run is
//! reproducible by construction (§16.1) — no path resolution, no I/O, no ordering
//! surprises. Each task is a small program that is broken in one specific way,
//! spanning the checkable surface §7.1 names: syntax, effect discipline, resolution,
//! continuation affinity, authority, the body rules for bindings and control flow,
//! the habits of other languages, and types.
//!
//! Most tasks say what `main` returns once the program is right. A repair that only
//! makes such a program check has not repaired it: the second G1 measurement found
//! five compiler repairs that did exactly that, and each of those tasks now runs.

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
    /// What a call gives back, used as what it is not: the nothing an in-place method
    /// returns kept (`m = m.set(…)`), an `Option` turned into text.
    Values,
    /// A value of one type used as another, where the checker can see both: an
    /// `Option` for its contents, text joined with `+`, a number for a condition, a
    /// call with the wrong arguments, a method its receiver's type does not have.
    Types,
    /// A program that checks — the fault is on a value whose type the checker cannot
    /// see — but stops when it runs: the runtime's diagnostic and the repair it names
    /// from the value it met (§6.3).
    Runtime,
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
    /// What `main` returns once the program is repaired, for a task that can run in a
    /// world that grants nothing: such a task also runs `main` once it checks, and
    /// converges when it returns this.
    pub expected: Option<&'static str>,
}

/// The v0 task set.
pub const TASKS: &[Task] = &[
    Task {
        name: "missing-close-brace",
        category: Category::Syntax,
        description: "a struct body is not closed",
        source: concat!(
            "module m\n",
            "struct Site { id: SiteId ",
        ),
        expected: None,
    },
    Task {
        name: "missing-close-paren",
        category: Category::Syntax,
        description: "a call is not closed",
        source: concat!(
            "module m\n",
            "fn double(n: Int) -> Int { n * 2 }\n",
            "fn main() -> Int { double(21 }",
        ),
        expected: Some("42"),
    },
    Task {
        name: "missing-fn-body",
        category: Category::Syntax,
        description: "a function has a signature but no body or hole",
        source: concat!(
            "module m\n",
            "fn f() -> Int",
        ),
        expected: None,
    },
    Task {
        name: "stray-token",
        category: Category::Syntax,
        description: "a stray character between items",
        source: concat!(
            "module m\n",
            "$\n",
            "fn main() -> Int { 1 }",
        ),
        expected: Some("1"),
    },
    Task {
        name: "unterminated-string",
        category: Category::Syntax,
        description: "a string literal is not closed",
        source: concat!(
            "module m\n",
            "fn shout(s: Str) -> Str { s ++ \"!\" }\n",
            "fn main() -> Str { shout(\"oops) }",
        ),
        expected: Some("oops!"),
    },
    Task {
        name: "duplicate-definition",
        category: Category::Resolution,
        description: "two top-level definitions share a name",
        source: concat!(
            "module m\n",
            "fn a() { 1 }\n",
            "fn a() { 2 }",
        ),
        expected: None,
    },
    Task {
        name: "effect-escapes-declared-row",
        category: Category::Effects,
        description: "a body performs an effect its `uses` row does not cover",
        source: concat!(
            "module m\n",
            "fn draw() uses { random } = ???\n",
            "fn f() uses {} { draw() }",
        ),
        expected: None,
    },
    Task {
        name: "effect-escapes-through-contract",
        category: Category::Effects,
        description: "a `requires` clause performs an effect outside the row",
        source: concat!(
            "module m\n",
            "fn draw() uses { random } = ???\n",
            "fn f() uses {} requires draw() { 1 }",
        ),
        expected: None,
    },
    Task {
        name: "effect-partially-declared",
        category: Category::Effects,
        description: "a row covers one effect but not the second",
        source: concat!(
            "module m\n",
            "fn a() uses { random } = ???\n",
            "fn b() uses { clock } = ???\n",
            "fn f() uses { random } { a() b() }",
        ),
        expected: None,
    },
    Task {
        name: "capability-exceeds-grant",
        category: Category::Capabilities,
        description: "code reaches for authority it was never granted",
        source: concat!(
            "module m\n",
            "fn reach(url: Str) -> Result uses { io.net } { raw(url) }\n",
            "fn raw(url: Str) -> Result uses { io.net } = ???",
        ),
        expected: None,
    },
    Task {
        name: "ambient-filesystem",
        category: Category::Capabilities,
        description: "a file is read through an `fs` nothing supplied",
        source: concat!(
            "module m\n",
            "fn load(path: Str) -> Result uses { io.fs.read } { fs.read(path) }",
        ),
        expected: None,
    },
    Task {
        name: "capability-type-as-namespace",
        category: Category::Capabilities,
        description: "an operation is called on the capability's type, not a value of it",
        source: concat!(
            "module m\n",
            "fn fetch(url: Str) -> Result uses { io.net } { Net.get(url) }",
        ),
        expected: None,
    },
    Task {
        name: "untyped-capability-parameter",
        category: Category::Capabilities,
        description: "a parameter is used as a capability but not declared as one",
        source: concat!(
            "module m\n",
            "fn send(api, body: Str) -> Result { api.post(\"https://a.example\", body) }",
        ),
        expected: None,
    },
    Task {
        name: "grant-crosses-principal",
        category: Category::Capabilities,
        description: "code running as another principal leans on a grant context from outside",
        source: concat!(
            "module m\n",
            "fn load(path: Str, fs: Fs) -> Str uses { io.fs.read } { fs.read(path).unwrap_or(\"\") }\n",
            "fn main(me: Principal, fs: Fs) uses { io.fs.read } {\n",
            "    grant { fs: fs } in { as me.derive(\"agent:a\") { load(\"x\") } }\n",
            "}",
        ),
        expected: None,
    },
    Task {
        name: "capability-operation-misnamed",
        category: Category::Capabilities,
        description: "a file read by another language's name for the operation",
        source: concat!(
            "module m\n",
            "fn load(fs: Fs, path: Str) -> Result uses { io.fs.read } { fs.read_file(path) }",
        ),
        expected: None,
    },
    Task {
        name: "continuation-resumed-twice",
        category: Category::Affinity,
        description: "a handler arm resumes its continuation more than once",
        source: concat!(
            "module m\n",
            "fn now() -> Int uses { clock } { clock.now() }\n",
            "fn main() -> Int { handle now() { clock.now() -> resume(resume(1)) } }",
        ),
        expected: Some("1"),
    },
    Task {
        name: "resume-not-in-tail-position",
        category: Category::Affinity,
        description: "a handler arm keeps what `resume` gives back before giving it back",
        source: concat!(
            "module m\n",
            "fn now() -> Int uses { clock } { clock.now() }\n",
            "fn main() -> Int {\n",
            "    handle now() {\n",
            "        clock.now() -> {\n",
            "            let at = resume(1)\n",
            "            at\n",
            "        }\n",
            "    }\n",
            "}",
        ),
        expected: Some("1"),
    },
    Task {
        name: "assign-to-let",
        category: Category::Bindings,
        description: "a counter bound with `let` is incremented in a loop",
        source: concat!(
            "module m\n",
            "fn count(xs: List) -> Int {\n",
            "    let n = 0\n",
            "    for x in xs { n += 1 }\n",
            "    n\n",
            "}\n",
            "fn main() -> Int { count([7, 8, 9]) }",
        ),
        expected: Some("3"),
    },
    Task {
        name: "assign-to-parameter",
        category: Category::Bindings,
        description: "a parameter is reassigned without being declared `var`",
        source: concat!(
            "module m\n",
            "fn countdown(n: Int) -> Int {\n",
            "    while n > 0 { n -= 1 }\n",
            "    n\n",
            "}\n",
            "fn main() -> Int { countdown(3) }",
        ),
        expected: Some("0"),
    },
    Task {
        name: "break-outside-loop",
        category: Category::Bindings,
        description: "a `break` with no loop to leave",
        source: concat!(
            "module m\n",
            "fn first(xs: List) -> Int {\n",
            "    if xs == [] { break }\n",
            "    0\n",
            "}\n",
            "fn main() -> Int { first([]) }",
        ),
        expected: Some("0"),
    },
    Task {
        name: "return-in-handler-arm",
        category: Category::Bindings,
        description: "a handler arm tries to return from the enclosing function",
        source: concat!(
            "module m\n",
            "fn now() -> Int uses { clock } { clock.now() }\n",
            "fn frozen() -> Int { handle now() { clock.now() -> return 0 } }\n",
            "fn main() -> Int { frozen() }",
        ),
        expected: Some("0"),
    },
    Task {
        name: "effect-through-function-value",
        category: Category::Effects,
        description: "a function declared pure passes an effectful one to `map`",
        source: concat!(
            "module m\n",
            "fn shout(x: Int) -> Int {\n",
            "    io.print(\"loud\")\n",
            "    x\n",
            "}\n",
            "fn each(xs: List) -> List uses {} { xs.map(shout) }",
        ),
        expected: None,
    },
    Task {
        name: "let-mut",
        category: Category::Habits,
        description: "Rust's `let mut` for a mutable binding",
        source: concat!(
            "module m\n",
            "fn total(xs: List) -> Int {\n",
            "    let mut sum = 0\n",
            "    for x in xs { sum += x }\n",
            "    sum\n",
            "}\n",
            "fn main() -> Int { total([1, 2, 3]) }",
        ),
        expected: Some("6"),
    },
    Task {
        name: "fat-arrow",
        category: Category::Habits,
        description: "`=>` for a match arm's arrow",
        source: concat!(
            "module m\n",
            "fn or_zero(x: Option) -> Int { match x { Some(v) => v, None -> 0 } }\n",
            "fn main() -> Int { or_zero(Some(4)) + or_zero(None) }",
        ),
        expected: Some("4"),
    },
    Task {
        name: "double-colon-path",
        category: Category::Habits,
        description: "Rust's `::` between path segments",
        source: concat!(
            "module m\n",
            "fn counts() -> Map { Map::new() }\n",
            "fn main() -> Int { counts().len() }",
        ),
        expected: Some("0"),
    },
    Task {
        name: "map-literal",
        category: Category::Habits,
        description: "a Python or JavaScript map literal",
        source: concat!(
            "module m\n",
            "fn ages() -> Map { {\"ada\": 36, \"alan\": 41} }\n",
            "fn main() -> Int { ages().get_or(\"ada\", 0) }",
        ),
        expected: Some("36"),
    },
    Task {
        name: "import-prelude",
        category: Category::Habits,
        description: "an `import` of something the prelude already provides",
        source: concat!(
            "module m\n",
            "import json\n",
            "fn load(text: Str) -> Result { json.parse(text) }\n",
            "fn main() -> Int { load(\"[1, 2]\").unwrap().len() }",
        ),
        expected: Some("2"),
    },
    Task {
        name: "print-function",
        category: Category::Habits,
        description: "`print` for output, which Wyrd performs as `io.print`",
        source: concat!(
            "module m\n",
            "fn main() uses { io.print } { print(\"hello\") }",
        ),
        expected: None,
    },
    Task {
        name: "null",
        category: Category::Habits,
        description: "`null` for the absent value",
        source: concat!(
            "module m\n",
            "fn nothing() -> Option { null }\n",
            "fn main() -> Bool { nothing().is_none() }",
        ),
        expected: Some("true"),
    },
    Task {
        name: "length-method",
        category: Category::Habits,
        description: "`.length()` for the prelude's `.len()`",
        source: concat!(
            "module m\n",
            "fn size(xs: List) -> Int { xs.length() }\n",
            "fn main() -> Int { size([1, 2, 3]) }",
        ),
        expected: Some("3"),
    },
    Task {
        name: "len-function",
        category: Category::Habits,
        description: "Python's `len(xs)` for the method `xs.len()`",
        source: concat!(
            "module m\n",
            "fn size(xs: List) -> Int { len(xs) }\n",
            "fn main() -> Int { size([1, 2, 3]) }",
        ),
        expected: Some("3"),
    },
    Task {
        name: "json-loads",
        category: Category::Habits,
        description: "Python's `json.loads` for `json.parse`",
        source: concat!(
            "module m\n",
            "fn load(text: Str) -> Result { json.loads(text) }\n",
            "fn main() -> Int { load(\"[1, 2]\").unwrap().len() }",
        ),
        expected: Some("2"),
    },
    Task {
        name: "rust-closure",
        category: Category::Habits,
        description: "Rust's `|x| …` for a function literal",
        source: concat!(
            "module m\n",
            "fn doubled(xs: List) -> List { xs.map(|x| x * 2) }\n",
            "fn main() -> List { doubled([1, 2, 3]) }",
        ),
        expected: Some("[2, 4, 6]"),
    },
    Task {
        name: "arrow-function",
        category: Category::Habits,
        description: "JavaScript's `x => …` for a function literal",
        source: concat!(
            "module m\n",
            "fn positive(xs: List) -> List { xs.filter(x => x > 0) }\n",
            "fn main() -> List { positive([-1, 2, 3]) }",
        ),
        expected: Some("[2, 3]"),
    },
    Task {
        name: "python-lambda",
        category: Category::Habits,
        description: "Python's `lambda x: …` for a function literal",
        source: concat!(
            "module m\n",
            "fn descending(xs: List) -> List { xs.sorted_by(lambda n: -n) }\n",
            "fn main() -> List { descending([1, 3, 2]) }",
        ),
        expected: Some("[3, 2, 1]"),
    },
    Task {
        name: "nested-function",
        category: Category::Habits,
        description: "a named function declared inside a body",
        source: concat!(
            "module m\n",
            "fn total(xs: List) -> Int {\n",
            "    fn square(x) { x * x }\n",
            "    xs.map(square).sum()\n",
            "}\n",
            "fn main() -> Int { total([1, 2, 3]) }",
        ),
        expected: Some("14"),
    },
    Task {
        name: "write-to-captured",
        category: Category::Bindings,
        description: "a function literal adds to a variable it closed over",
        source: concat!(
            "module m\n",
            "fn total(xs: List) -> Int {\n",
            "    var sum = 0\n",
            "    xs.map(fn(x) { sum += x })\n",
            "    sum\n",
            "}\n",
            "fn main() -> Int { total([1, 2, 3]) }",
        ),
        expected: Some("6"),
    },
    Task {
        name: "undefined-helper",
        category: Category::Resolution,
        description: "a call to a helper nothing defines yet",
        source: concat!(
            "module m\n",
            "fn report(xs: List) -> Str { summarize(xs) }",
        ),
        expected: None,
    },
    Task {
        name: "expression-body",
        category: Category::Habits,
        description: "a body written `= expr`, as Kotlin and Scala write one",
        source: concat!(
            "module m\n",
            "fn double(x: Int) -> Int = x * 2\n",
            "fn main() -> Int { double(21) }",
        ),
        expected: Some("42"),
    },
    Task {
        name: "semicolons",
        category: Category::Habits,
        description: "statements ended with `;`",
        source: concat!(
            "module m\n",
            "fn area(w: Int, h: Int) -> Int {\n",
            "    let a = w * h;\n",
            "    a\n",
            "}\n",
            "fn main() -> Int { area(6, 7) }",
        ),
        expected: Some("42"),
    },
    Task {
        name: "indexing",
        category: Category::Habits,
        description: "`xs[0]`, where Wyrd's list answers `get`",
        source: concat!(
            "module m\n",
            "fn first(xs: List) -> Int { xs[0] }\n",
            "fn main() -> Int { first([7, 8]) }",
        ),
        expected: Some("7"),
    },
    Task {
        name: "index-assignment",
        category: Category::Habits,
        description: "`seen[k] = v`, where Wyrd writes `seen.set(k, v)`",
        source: concat!(
            "module m\n",
            "fn mark(k: Str) -> Map {\n",
            "    var seen = Map.new()\n",
            "    seen[k] = true\n",
            "    seen\n",
            "}\n",
            "fn main() -> Map { mark(\"a\") }",
        ),
        expected: Some("{\"a\": true}"),
    },
    Task {
        name: "type-as-namespace",
        category: Category::Habits,
        description: "`Str.from(n)` for turning a value into text",
        source: concat!(
            "module m\n",
            "fn label(n: Int) -> Str { \"n = \" ++ Str.from(n) }\n",
            "fn main() -> Str { label(7) }",
        ),
        expected: Some("n = 7"),
    },
    Task {
        name: "list-pattern",
        category: Category::Habits,
        description: "a list taken apart by pattern, as Rust and Haskell do",
        source: concat!(
            "module m\n",
            "fn total(xs: List) -> Int {\n",
            "    match xs {\n",
            "        [] => 0,\n",
            "        [x, ..rest] => x + total(rest),\n",
            "    }\n",
            "}\n",
            "fn main() -> Int { total([1, 2, 3]) }",
        ),
        expected: Some("6"),
    },
    Task {
        name: "arrow-literal",
        category: Category::Habits,
        description: "a `fn` literal whose body is `=>` and an expression",
        source: concat!(
            "module m\n",
            "fn doubled(xs: List) -> List { xs.map(fn(x) => x * 2) }\n",
            "fn main() -> List { doubled([1, 2, 3]) }",
        ),
        expected: Some("[2, 4, 6]"),
    },
    Task {
        name: "map-empty",
        category: Category::Habits,
        description: "`Map.empty()` for a new map, which Wyrd makes with `Map.new()`",
        source: concat!(
            "module m\n",
            "fn counts(words: List) -> Map {\n",
            "    var seen = Map.empty()\n",
            "    for w in words { seen.set(w, seen.get_or(w, 0) + 1) }\n",
            "    seen\n",
            "}\n",
            "fn main() -> Map { counts([\"a\", \"b\", \"a\"]) }",
        ),
        expected: Some("{\"a\": 2, \"b\": 1}"),
    },
    Task {
        name: "lowercase-type-namespace",
        category: Category::Habits,
        description: "`int.to_string(n)`: a type's name, lower-cased, as a namespace of conversions",
        source: concat!(
            "module m\n",
            "fn label(n: Int) -> Str { \"n = \" ++ int.to_string(n) }\n",
            "fn main() -> Str { label(7) }",
        ),
        expected: Some("n = 7"),
    },
    Task {
        name: "fold-over-a-list",
        category: Category::Habits,
        description: "a fold over a list, which Wyrd writes as a `var` and a `for`",
        source: concat!(
            "module m\n",
            "fn total(xs: List) -> Int {\n",
            "    xs.fold(0, fn(sum, x) { sum + x })\n",
            "}\n",
            "fn main() -> Int { total([1, 2, 3]) }",
        ),
        expected: Some("6"),
    },
    Task {
        name: "assigned-back",
        category: Category::Values,
        description: "`m = m.set(…)`, keeping the nothing an in-place method gives back",
        source: concat!(
            "module m\n",
            "fn counts(words: List) -> Map {\n",
            "    var m = Map.new()\n",
            "    for w in words {\n",
            "        m = m.set(w, m.get_or(w, 0) + 1)\n",
            "    }\n",
            "    m\n",
            "}\n",
            "fn main() -> Map { counts([\"a\", \"b\", \"a\"]) }",
        ),
        expected: Some("{\"a\": 2, \"b\": 1}"),
    },
    Task {
        name: "option-as-text",
        category: Category::Values,
        description: "an `Option` turned into text, which reads `Some(7)`, not `7`",
        source: concat!(
            "module m\n",
            "fn line(stock: Map, item: Str) -> Str {\n",
            "    item ++ \": \" ++ stock.get(item)\n",
            "}\n",
            "fn main() -> Str { line(Map.from([[\"figs\", 7]]), \"figs\") }",
        ),
        expected: Some("figs: 7"),
    },
    Task {
        name: "literal-row",
        category: Category::Effects,
        description: "a function literal performs more than the row it declares",
        source: concat!(
            "module m\n",
            "fn shown(xs: List) -> List uses { io.print } {\n",
            "    xs.map(fn(x: Int) -> Int uses {} {\n",
            "        io.print(x.to_str())\n",
            "        x\n",
            "    })\n",
            "}",
        ),
        expected: None,
    },
    Task {
        name: "map-insert",
        category: Category::Types,
        description: "a map's `insert`, which Wyrd calls `set`",
        source: concat!(
            "module m\n",
            "fn main() -> Map {\n",
            "    var stock = Map.new()\n",
            "    stock.insert(\"figs\", 7)\n",
            "    stock\n",
            "}",
        ),
        expected: Some("{\"figs\": 7}"),
    },
    Task {
        name: "sort-a-temporary",
        category: Category::Types,
        description: "`sort` on a value nothing holds, where `sorted` gives a copy",
        source: concat!(
            "module m\n",
            "fn main() -> List { [3, 1, 2].sort() }",
        ),
        expected: Some("[1, 2, 3]"),
    },
    Task {
        name: "option-operand",
        category: Category::Types,
        description: "an `Option` added to a number",
        source: concat!(
            "module m\n",
            "fn main() -> Int {\n",
            "    let stock = Map.from([[\"figs\", 7]])\n",
            "    stock.get(\"figs\") + 1\n",
            "}",
        ),
        expected: Some("8"),
    },
    Task {
        name: "result-method",
        category: Category::Types,
        description: "a list's method called on the `Result` that holds the list",
        source: concat!(
            "module m\n",
            "fn count(text: Str) -> Int { json.parse(text).len() }\n",
            "fn main() -> Int { count(\"[1, 2, 3]\") }",
        ),
        expected: Some("3"),
    },
    Task {
        name: "text-plus",
        category: Category::Types,
        description: "text joined with `+`, which Wyrd writes `++`",
        source: concat!(
            "module m\n",
            "fn greet(name: Str) -> Str { \"hello, \" + name }\n",
            "fn main() -> Str { greet(\"ada\") }",
        ),
        expected: Some("hello, ada"),
    },
    Task {
        name: "int-float-mix",
        category: Category::Types,
        description: "a `Float` divided by an `Int`",
        source: concat!(
            "module m\n",
            "fn mean(total: Float, n: Int) -> Float { total / n }\n",
            "fn main() -> Float { mean(7.0, 2) }",
        ),
        expected: Some("3.5"),
    },
    Task {
        name: "mismatched-return",
        category: Category::Types,
        description: "a number given back where the function says text",
        source: concat!(
            "module m\n",
            "fn label(n: Int) -> Str { n }\n",
            "fn main() -> Str { label(7) }",
        ),
        expected: Some("7"),
    },
    Task {
        name: "mismatched-argument",
        category: Category::Types,
        description: "text passed where the function takes a number",
        source: concat!(
            "module m\n",
            "fn double(n: Int) -> Int { n * 2 }\n",
            "fn main() -> Int { double(\"21\") }",
        ),
        expected: Some("42"),
    },
    Task {
        name: "number-as-condition",
        category: Category::Types,
        description: "a number for a condition, as C and Python allow",
        source: concat!(
            "module m\n",
            "fn any(xs: List) -> Bool {\n",
            "    if xs.len() { true } else { false }\n",
            "}\n",
            "fn main() -> Bool { any([1]) }",
        ),
        expected: Some("true"),
    },
    Task {
        name: "option-as-condition",
        category: Category::Types,
        description: "an `Option` for a condition",
        source: concat!(
            "module m\n",
            "fn known(stock: Map, item: Str) -> Bool {\n",
            "    if stock.get(item) { true } else { false }\n",
            "}\n",
            "fn main() -> Bool { known(Map.from([[\"figs\", 7]]), \"figs\") }",
        ),
        expected: Some("true"),
    },
    Task {
        name: "loop-over-a-number",
        category: Category::Types,
        description: "`for i in n`, where a loop walks `range(n)`",
        source: concat!(
            "module m\n",
            "fn sum_below(n: Int) -> Int {\n",
            "    var total = 0\n",
            "    for i in n { total += i }\n",
            "    total\n",
            "}\n",
            "fn main() -> Int { sum_below(4) }",
        ),
        expected: Some("6"),
    },
    Task {
        name: "extra-argument",
        category: Category::Types,
        description: "a call with more arguments than the function takes",
        source: concat!(
            "module m\n",
            "fn double(n: Int) -> Int { n * 2 }\n",
            "fn main() -> Int { double(21, 0) }",
        ),
        expected: Some("42"),
    },
    Task {
        name: "missing-argument",
        category: Category::Types,
        description: "a call missing an argument a local of that name holds",
        source: concat!(
            "module m\n",
            "fn scale(n: Int, by: Int) -> Int { n * by }\n",
            "fn main() -> Int {\n",
            "    let by = 3\n",
            "    scale(14)\n",
            "}",
        ),
        expected: Some("42"),
    },
    Task {
        name: "unknown-field",
        category: Category::Types,
        description: "a field the record does not have, one letter from one it has",
        source: concat!(
            "module m\n",
            "struct Entry { word: Str, count: Int }\n",
            "fn tally(e: Entry) -> Int { e.counts }\n",
            "fn main() -> Int { tally(Entry { word: \"figs\", count: 7 }) }",
        ),
        expected: Some("7"),
    },
    Task {
        name: "unwrap-a-plain-value",
        category: Category::Types,
        description: "`unwrap` on a value that is not wrapped",
        source: concat!(
            "module m\n",
            "fn size(xs: List) -> Int { xs.len().unwrap() }\n",
            "fn main() -> Int { size([1, 2, 3]) }",
        ),
        expected: Some("3"),
    },
    Task {
        name: "map-insert-unseen",
        category: Category::Runtime,
        description: "a map's `insert` on a parameter that declares no type, met when it runs",
        source: concat!(
            "module m\n",
            "fn stocked(var stock) -> Map {\n",
            "    stock.insert(\"figs\", 7)\n",
            "    stock\n",
            "}\n",
            "fn main() -> Map { stocked(Map.new()) }",
        ),
        expected: Some("{\"figs\": 7}"),
    },
    Task {
        name: "option-operand-unseen",
        category: Category::Runtime,
        description: "an `Option` from a function that declares no result, added to a number",
        source: concat!(
            "module m\n",
            "fn first(xs) { xs.get(0) }\n",
            "fn main() -> Int { first([7, 8]) + 1 }",
        ),
        expected: Some("8"),
    },
    Task {
        name: "already-correct",
        category: Category::Control,
        description: "a well-formed program the harness must not disturb",
        source: concat!(
            "module m\n",
            "fn g() -> Int uses { clock } { clock.now() }\n",
            "fn f() -> Int uses { clock } { handle g() { clock.now() -> resume(1) } }",
        ),
        expected: None,
    },
];
