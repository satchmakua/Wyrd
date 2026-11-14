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

use serde::Serialize;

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
    /// (`var`), `=>` in an arm (`->`), `::` in a path (`.`), a map literal
    /// (`Map.from`), `import` (`use`, or nothing for the prelude). The parser reads it as
    /// the Wyrd form, so it is reported once rather than as a cascade, and the repair
    /// rewrites it.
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
    /// A method no type has, when the method meant can be named: another language's
    /// name for a prelude method (`length`), or a close misspelling. The repair renames
    /// the call. Other unknown methods are left to the runtime, since without types the
    /// checker cannot rule out a method of a value from outside the module.
    pub const UNKNOWN_METHOD: &str = "W0208";
    /// A member a namespace does not have: a prelude namespace (`json.loads`), an
    /// effect (`random.next_float`), or a declared enum (`Risk.Lw`). The repair names
    /// the closest member.
    pub const UNKNOWN_MEMBER: &str = "W0209";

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
}

/// How serious a diagnostic is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Repair {
    pub description: String,
    pub span: Span,
    pub replacement: String,
}

/// A single structured diagnostic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    /// A stable code from a registry (see [`codes`]).
    pub code: &'static str,
    pub severity: Severity,
    /// One-line, human-facing summary of the violated rule.
    pub message: String,
    pub span: Span,
    /// The suggested edit. Per the repair law this should be present whenever a
    /// mechanical fix exists.
    pub repair: Option<Repair>,
}

impl Diagnostic {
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
