//! Diagnostics as data — with a machine-applicable repair.
//!
//! In a machine-authorship loop the compiler *is* the environment: its diagnostics
//! are the tightest, cheapest feedback an agent receives (foundational design §6.3).
//! So every diagnostic is a structured value first and prose second — a stable
//! code, a span, the violated rule, and, wherever possible, a suggested edit.
//!
//! > **The repair law:** every rejection carries a machine-applicable repair.
//! > A diagnostic that reports a violation without a suggested edit is a bug with a
//! > ticket, not a stylistic shortfall.
//!
//! Diagnostic codes are a compatibility surface, versioned like an ABI (§19.1);
//! the constants in [`codes`] are the registry for this crate.

use serde::{Deserialize, Serialize};

use crate::token::Span;

/// Stable diagnostic codes emitted by the lexer.
///
/// The `W` prefix and four-digit number match the design's convention (e.g.
/// `W2107` in the flagship transcript). Removing or repurposing a code is a
/// breaking change.
pub mod codes {
    // --- Lexer (W00xx) ---
    /// A byte that cannot begin any token.
    pub const UNEXPECTED_CHAR: &str = "W0001";
    /// A string literal with no closing quote before end of line or input.
    pub const UNTERMINATED_STRING: &str = "W0002";

    // --- Parser (W01xx) ---
    /// A required token was missing (the repair inserts it).
    pub const EXPECTED: &str = "W0100";
    /// A token that cannot begin the construct the parser expected here.
    pub const UNEXPECTED: &str = "W0101";
    /// Nesting deeper than the parser's fixed recursion limit — bailed to keep the
    /// parser terminating (and stack-safe) on all inputs.
    pub const TOO_DEEP: &str = "W0102";
    /// An assignment whose left side is not a variable or a field of one.
    pub const INVALID_ASSIGN_TARGET: &str = "W0103";
    /// Another language's syntax for something Wyrd writes differently: `let mut`
    /// (`var`), `::` in a path (`.`), a map literal (`Map.from`), `import` (`use`, or
    /// nothing for the prelude), a `;` (nothing), `xs[i]` (`xs.get(i).unwrap()`, or
    /// `set` when assigned to), `a..b` (`range(a, b)`), a Koka handler naming its effect
    /// once (each arm naming it). The parser reads it as the Wyrd form, so it is
    /// reported once rather than as a cascade, and the repair rewrites it. A body
    /// written `= expr` (ADR-0014) and `=>` as an arrow (ADR-0016) were reported here
    /// once, and are Wyrd now.
    pub const FOREIGN_SYNTAX: &str = "W0104";

    // --- Resolver & checker (W02xx) ---
    /// Two top-level definitions share a name (the repair deletes the duplicate).
    pub const DUPLICATE_DEF: &str = "W0200";
    /// A body performs an effect not covered by the function's declared `uses` row
    /// (the repair widens the row to include it).
    pub const EFFECT_NOT_IN_ROW: &str = "W0201";
    /// A handler arm resumes its continuation more than once. Continuations are
    /// affine — one-shot — so this is rejected statically (§9.3).
    pub const CONTINUATION_NOT_AFFINE: &str = "W0202";
    /// A handler arm calls `resume` somewhere other than tail position, so the work
    /// after it could never run.
    pub const RESUME_NOT_IN_TAIL_POSITION: &str = "W0203";
    /// An assignment to a binding that is not mutable: a `let`, a parameter, a loop
    /// variable, or a pattern binding (§9.2). The repair makes the binding `var`.
    pub const ASSIGN_TO_IMMUTABLE: &str = "W0204";
    /// `break` or `continue` with no enclosing loop — including a loop outside the
    /// `handle` whose arm it appears in (the repair removes it).
    pub const LOOP_CONTROL_OUTSIDE_LOOP: &str = "W0205";
    /// `return` — or `?`, which returns on `Err` / `None` — inside a handler arm.
    /// Leaving the enclosing function from an arm would unwind through the computation
    /// the arm is answering; an arm's value is what the `handle` evaluates to instead.
    pub const RETURN_IN_HANDLER_ARM: &str = "W0206";
    /// A name nothing defines: not a local, a module item, an import, a built-in, or a
    /// prelude namespace. The repair renames it to what was probably meant — another
    /// language's name for a Wyrd one, or a close spelling — or makes it exist: a hole
    /// for an unknown function, a parameter for an unknown value.
    pub const UNDEFINED_NAME: &str = "W0207";
    /// A method its receiver does not have. Where the receiver's type is not known:
    /// a method no type has, when the one meant can be named — another language's name
    /// for a prelude method (`length`), or a close misspelling. Where it is known: a
    /// method that type lacks (a map's `insert`), or an operation a capability lacks.
    /// The repair renames the call. In a module that imports, a method the prelude does
    /// not know is left to the run: what is imported may supply it.
    pub const UNKNOWN_METHOD: &str = "W0208";
    /// A member a namespace does not have: a prelude namespace (`json.loads`), an
    /// effect (`random.next_float`), or a declared enum (`Risk.Lw`). The repair names
    /// the closest member.
    pub const UNKNOWN_MEMBER: &str = "W0209";
    /// The nothing a method that changes its receiver in place gives back, assigned
    /// back over that receiver: `counts = counts.set(k, v)` leaves `counts` as `()`.
    /// The repair drops the assignment and keeps the call.
    pub const IN_PLACE_RESULT_ASSIGNED: &str = "W0210";
    /// An `Option` or a `Result` turned into text straight from the call that gives it
    /// — `m.get(k).to_str()`, `"n: " ++ m.get(k)` — which renders `Some(…)` rather than
    /// the value. The repair takes the value out: `?` where the function itself gives
    /// back the same kind, `.unwrap()` otherwise.
    pub const WRAPPED_AS_TEXT: &str = "W0211";
    /// An `Option` or a `Result` where the value inside it was meant: an operand, the
    /// receiver of its contents' method, the owner of a field, what a `for` walks. The
    /// repair takes the value out: `?` where the function gives back the same kind,
    /// `.unwrap()` otherwise. `W3003` is the same mistake met at run time.
    pub const WRAPPED_VALUE: &str = "W0212";
    /// An operator applied to types it does not take: `"a" + "b"` (text joins with
    /// `++`), an `Int` with a `Float` (`.to_float()`). `W3005` at run time.
    pub const MISMATCHED_OPERANDS: &str = "W0213";
    /// A value of one type where the program declares another: an argument against a
    /// parameter, what a function gives back against its signature, a field against
    /// its struct, what a handler resumes with against its operation. The repair is the
    /// conversion, where there is one: `.to_str()`, `Some(…)`, `.unwrap()`.
    pub const MISMATCHED_TYPE: &str = "W0214";
    /// A condition that is not a `Bool`: another language's truthiness. The repair is
    /// the test it stands for: `n != 0`, `.is_some()`, `!xs.is_empty()`.
    pub const NOT_A_CONDITION: &str = "W0215";
    /// A `for` over something it cannot walk: it walks a list, a map's keys, a
    /// string's characters. An `Int` is repaired to `range(n)`.
    pub const NOT_ITERABLE: &str = "W0216";
    /// A call with more or fewer arguments than the function it names takes. The
    /// repair drops what it does not take, or passes a local of a missing parameter's
    /// name. `W3007` at run time.
    pub const WRONG_ARGUMENT_COUNT: &str = "W0217";
    /// A field its owner does not have: one a struct does not declare (the repair
    /// names the nearest it does), or any field of a value that is not a record.
    /// `W3004` at run time.
    pub const UNKNOWN_FIELD: &str = "W0218";
    /// A method that changes its receiver in place, called on a value nothing holds:
    /// `items.keys().sort()`. The repair calls the method that gives back a changed
    /// copy (`sorted`). `W3002` at run time.
    pub const IN_PLACE_ON_A_VALUE_STATIC: &str = "W0219";
    /// A `narrow` that names something its capability cannot be narrowed by:
    /// `net.narrow(method: ["GET"])`, or `issues.narrow(rep: "a/b")` where no operation
    /// of `Issues` takes a `rep`. The repair names the nearest thing it can be.
    pub const UNKNOWN_NARROWING: &str = "W0220";
    /// A `match` that does not cover every value it can be given (ADR-0027): a case of an
    /// enum, `Option`, `Result`, or `Bool` that no arm covers, or — for a number, text,
    /// or anything else with no cases a pattern can name — no catch-all arm. The repair
    /// adds an arm for each missing case, its body a hole to fill (`Risk.High -> ???`).
    /// `W3008` is the same gap met at run time.
    pub const NON_EXHAUSTIVE_MATCH: &str = "W0221";
    /// A pattern that can never match what its `match` is given: a case the type does not
    /// have, a case of another type, or a case given the wrong number of values. Its arm
    /// never runs. The repair names the nearest case, or gives the case the values it
    /// holds, or, where no case is near, deletes the arm, which changes nothing the
    /// program does.
    pub const PATTERN_NEVER_MATCHES: &str = "W0222";

    // --- Capabilities (W21xx) ---
    /// Code performs an effect for which it holds no authorizing capability — it is
    /// reaching for authority beyond what it was granted (§9.4). The repair adds the
    /// capability parameter. This is the flagship demonstration's first beat.
    pub const CAPABILITY_EXCEEDS_GRANT: &str = "W2107";
    /// A run's entry point asks for a capability the operator did not grant. Nothing
    /// is granted by default (§9.4), so the run is refused before it starts. The
    /// repair is a flag for the operator, not an edit to the program: what a run may
    /// touch is their decision.
    pub const UNGRANTED_CAPABILITY: &str = "W2108";
    /// A call inside an `as` block relies on a grant context from outside it. A grant
    /// context does not cross into code running as another principal (§9.4): where
    /// trust changes hands, authority is passed as an argument, in plain sight. The
    /// repair writes the argument out.
    pub const GRANT_CROSSES_PRINCIPAL: &str = "W2109";
    /// The broker refused an operation while the program ran: past a narrowed limit,
    /// past a meter, after a revocation, or outside the operator's grant. When the
    /// operator's grant is what refused, the repair is the flag that would permit it —
    /// offered, never assumed, since what a run may touch is their decision.
    pub const DENIED_AT_RUN_TIME: &str = "W2110";
    /// Something a principal may not do (§9.5): act as one that is neither itself nor
    /// derived from it, revoke one it did not derive, or act once revoked.
    pub const PRINCIPAL_REFUSED: &str = "W2111";
    /// A grant narrows a capability the entry point does not take, or by a parameter
    /// none of its operations has, so the run does not start (§9.4). Runtime.
    pub const GRANT_NARROWS_NOTHING: &str = "W2112";

    // --- Run time (W30xx) ---
    // A run that stops is reported as a diagnostic too: a code, the span that raised
    // it, and a repair wherever one can be named (§6.3). The runtime knows what the
    // checker could not — the value a call was made on — and names the edit from it.
    /// A runtime error of no more specific class.
    pub const RUNTIME_ERROR: &str = "W3000";
    /// A method the value it was called on does not have. The repair renames the call
    /// to that kind's method for it: another language's name for one (a map's
    /// `insert` is `set`), or a close spelling.
    pub const NO_SUCH_METHOD: &str = "W3001";
    /// A method that changes its receiver in place, called on a value that is not a
    /// variable, so the change would be lost: `items.keys().sort()`. The repair calls
    /// the method that gives back a changed copy instead (`sorted`, `reversed`).
    pub const IN_PLACE_ON_A_VALUE: &str = "W3002";
    /// An `Option` or a `Result` where the value inside it was meant: an operand, the
    /// receiver of its contents' method, the owner of a field. The repair takes the
    /// value out: `?` where the function itself gives back the same kind, `.unwrap()`
    /// where there is a value, a default of the kind needed where there is none.
    pub const WRAPPED_VALUE_USED: &str = "W3003";
    /// A field the value does not have.
    pub const NO_SUCH_FIELD: &str = "W3004";
    /// An operator applied to values it does not take: `"a" - 1`.
    pub const BAD_OPERANDS: &str = "W3005";
    /// Integer arithmetic that overflowed, or a division by zero. Arithmetic is
    /// checked: a wrong program fails where it went wrong, never with a wrapped value.
    pub const ARITHMETIC: &str = "W3006";
    /// A call with the wrong number of arguments.
    pub const ARITY_AT_RUN_TIME: &str = "W3007";
    /// A `match` whose arms do not cover the value it was given.
    pub const NO_MATCHING_ARM: &str = "W3008";
    /// The run used its budget of evaluation steps, or nested deeper than its stack:
    /// a long run or a loop that never ends, which the budget alone cannot tell apart.
    pub const RUN_LIMIT: &str = "W3009";
    /// An actor's behavior failed and its supervisor passed the failure up to the run:
    /// the policy escalates, or it restarts and the actor was restarted as often as it
    /// allows (§13.6). The message names the actor and says what went wrong; the span
    /// and the repair are the failure's own.
    pub const ACTOR_FAILED: &str = "W3010";
    /// The run reached what is not written yet (§6.6): `???` in a body, or a function
    /// declared `= ???`. `wyrd holes` lists every hole, with what a fill must meet.
    pub const REACHED_HOLE: &str = "W3011";

    // --- Native code (W4xxx) ---
    /// `wyrd run --native` on an entry point that did not compile: outside the integer
    /// core, or calling something that is (§16.2). The repair runs it on the
    /// interpreter, which runs every program.
    pub const NOT_COMPILED: &str = "W4001";

    // --- Durable runs (W5xxx) ---
    /// A run that reaches a `durable fn` with no journal to be durable in (§13.5). The
    /// repair gives it one: `--durable <journal>`.
    pub const NOT_DURABLE: &str = "W5001";
    /// A durable run that stopped while sending a request other than GET: whether it
    /// arrived is not known, so resuming it sends it again only when told to
    /// (`--again`), after the operator has checked the far side.
    pub const IN_DOUBT: &str = "W5002";
    /// A durable run resumed from another directory than the one it ran in, where its
    /// paths would lead elsewhere. The repair resumes it from its own.
    pub const RESUMED_ELSEWHERE: &str = "W5003";
    /// A run asked to be made inside Weft's component, with no component there to run:
    /// the file is missing, or is not that component (M23). The repair builds it.
    pub const NO_COMPONENT: &str = "W6001";

    // --- Policy (M29, ADR-0034): met only where a run is held to a policy ---

    /// A policy file that does not parse, or names a fact or an effect that is not
    /// there, compares a fact the wrong way, or names a policy twice. The repair is the
    /// nearest name, where there is one.
    pub const POLICY_MALFORMED: &str = "W7001";
    /// A function that performs an effect a policy denies outright.
    pub const POLICY_DENIES_EFFECT: &str = "W7002";
    /// A run whose grants, principal, or entry row a policy refuses, before it starts.
    /// The repair is the grant that meets the rule, where a flag can.
    pub const POLICY_REFUSES_RUN: &str = "W7003";
    /// An effect a policy denies the principal acting when it is performed.
    pub const POLICY_REFUSES_EFFECT: &str = "W7004";
    /// An admission a policy refuses: nothing is written to the store.
    pub const POLICY_REFUSES_ADMISSION: &str = "W7005";
    /// Data carrying a label that a policy's flow rule denies, about to be sent where
    /// the rule covers, as the principal acting (M34, ADR-0043). Held at every sink,
    /// before the clearances, so no `--clear` lets it go, and nothing is sent. The
    /// repair, where the code at the sink holds a `Declassify` that covers the labels,
    /// is the edit that takes them off there with a reason. Runtime.
    pub const POLICY_REFUSES_FLOW: &str = "W7006";

    // --- Flow (M31, ADR-0036): met only where values carry labels ---

    /// An operation about to send data out of a run (`Fs.write`, a `Net` request, a
    /// model call) whose data carries a label nothing clears for where it would go.
    /// Nothing is sent. The repair is the operator's `--clear` flag, and, where the code
    /// at the sink holds a `Declassify` that covers the labels, the edit that takes
    /// them off there with a reason (M32).
    pub const FLOW_REFUSED: &str = "W8001";
    /// A `declassify` from `std.labels` that is not written as a declassification is
    /// (M32, ADR-0041): the value, then `to:` as a set of labels, `using:`, and
    /// `reason:` by name, each once. The repair writes the part that is missing, names
    /// the one that is not named, or takes out the one that does not belong.
    pub const DECLASSIFY_MALFORMED: &str = "W8002";
    /// A declassification the run would not make (M32): its reason is not text, is
    /// empty, or carries a label, which would put labeled data in the record in the
    /// clear; or the labels to keep are not a list of names. Runtime.
    pub const DECLASSIFY_REFUSED: &str = "W8003";
    /// A value whose declared labels pass a bound a signature states (M33, ADR-0042):
    /// an argument given to a parameter written `@ {…}`, or what a function with a
    /// bound on its result gives back. Advice, never a rejection: the checker sees only
    /// the labels a program declares, and a run holds labels at its sinks, not here
    /// (§11.3). The repair widens the bound to admit them.
    pub const BOUND_PASSED: &str = "W8004";
}

/// How serious a diagnostic is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// The program is rejected until it is fixed.
    Error,
    /// Advice: the program is not rejected for it.
    Warning,
}

impl Severity {
    /// The severity as JSON and reports write it: `error` or `warning`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

/// A machine-applicable edit: replace the text under `span` with `replacement`.
///
/// An empty `replacement` means "delete"; an empty `span` means "insert at a
/// point". `description` is a human-readable summary of the fix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repair {
    /// What the edit does, in a line.
    pub description: String,
    /// The text it replaces.
    pub span: Span,
    /// The text it puts there.
    pub replacement: String,
}

/// A single structured diagnostic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    /// A stable code from a registry (see [`codes`]).
    pub code: &'static str,
    /// How serious it is.
    pub severity: Severity,
    /// One-line, human-facing summary of the violated rule.
    pub message: String,
    /// Where it points.
    pub span: Span,
    /// The suggested edit. Per the repair law this should be present whenever a
    /// mechanical fix exists.
    pub repair: Option<Repair>,
}

impl Diagnostic {
    /// An error-severity diagnostic with no repair.
    #[must_use]
    pub fn error(code: &'static str, message: impl Into<String>, span: Span) -> Self {
        Self {
            code,
            severity: Severity::Error,
            message: message.into(),
            span,
            repair: None,
        }
    }

    /// Advice with no repair yet: a diagnostic of warning severity, which rejects
    /// nothing (§11.3). Whoever gives advice keeps it apart from the rejections, so that
    /// nothing reads it as one.
    #[must_use]
    pub fn advice(code: &'static str, message: impl Into<String>, span: Span) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(code, message, span)
        }
    }

    /// Attach a machine-applicable repair (builder style).
    #[must_use]
    pub fn with_repair(
        mut self,
        description: impl Into<String>,
        span: Span,
        replacement: impl Into<String>,
    ) -> Self {
        self.repair = Some(Repair {
            description: description.into(),
            span,
            replacement: replacement.into(),
        });
        self
    }

    /// Render the diagnostic for a human, resolving spans against `source`.
    ///
    /// This is the "prose renderer over structured diagnostics" of §16.2 — the
    /// structured value is authoritative; this is a view of it.
    #[must_use]
    pub fn render(&self, source: &str) -> String {
        use std::fmt::Write as _;
        let at = self.span.locate(source);
        let mut out = format!(
            "{severity}[{code}]: {message}\n  --> {line}:{col}",
            severity = self.severity.as_str(),
            code = self.code,
            message = self.message,
            line = at.line,
            col = at.col,
        );
        if let Some(repair) = &self.repair {
            let _ = write!(out, "\n  repair: {}", repair.description);
        }
        out
    }
}
