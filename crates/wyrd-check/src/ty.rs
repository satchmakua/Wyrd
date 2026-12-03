//! Types, as the checker knows them (§9.1).
//!
//! Checking is **gradual**: where a program does not say what a value is, its type is
//! [`Ty::Unknown`], and an unknown type is never an error — the interpreter still
//! checks every operation on it as it runs. So a type error the checker reports is
//! about values whose types the tree does state: a literal, a declared parameter, what
//! a prelude call gives back. The absence of one is not a proof.
//!
//! [`Signature`] is a prelude call's type, written as data — `(Int) -> Option[T]` —
//! with variables the receiver binds: `T` for a list's items or what an `Option` or
//! `Result` wraps, `K` and `V` for a map's keys and values, `E` for a `Result`'s error,
//! and `U` for what a function argument gives back.

use std::collections::BTreeMap;
use std::fmt;

/// The type of a value, as far as the checker can tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    /// Not stated by the program: checked operation by operation at run time.
    Unknown,
    /// A computation that does not come back: `return`, `break`, `continue`, `resume`.
    Never,
    /// `()`.
    Unit,
    /// `Int`.
    Int,
    /// `Float`.
    Float,
    /// `Bool`.
    Bool,
    /// `Str`.
    Str,
    /// `List[T]`.
    List(Box<Ty>),
    /// `Map[K, V]`.
    Map(Box<Ty>, Box<Ty>),
    /// `Option[T]`.
    Option(Box<Ty>),
    /// `Result[T, E]`.
    Result(Box<Ty>, Box<Ty>),
    /// A declared `struct`, or a prelude record, by name.
    Record(String),
    /// A declared `enum`, by name.
    Enum(String),
    /// A capability, the prelude's or the module's, by name.
    Capability(String),
    /// A principal: who a run acts as (§9.5).
    Principal,
    /// A function value: its parameters, and what it gives back.
    Fn(Vec<Ty>, Box<Ty>),
}

impl Ty {
    /// `List[item]`.
    #[must_use]
    pub fn list(item: Ty) -> Ty {
        Ty::List(Box::new(item))
    }

    /// `Map[key, value]`.
    #[must_use]
    pub fn map(key: Ty, value: Ty) -> Ty {
        Ty::Map(Box::new(key), Box::new(value))
    }

    /// `Option[inner]`.
    #[must_use]
    pub fn option(inner: Ty) -> Ty {
        Ty::Option(Box::new(inner))
    }

    /// `Result[ok, err]`.
    #[must_use]
    pub fn result(ok: Ty, err: Ty) -> Ty {
        Ty::Result(Box::new(ok), Box::new(err))
    }

    /// Whether the program states this type at all.
    #[must_use]
    pub fn is_known(&self) -> bool {
        !matches!(self, Ty::Unknown | Ty::Never)
    }

    /// What an `Option` or a `Result` wraps: the type of the value inside.
    #[must_use]
    pub fn wrapped(&self) -> Option<&Ty> {
        match self {
            Ty::Option(inner) | Ty::Result(inner, _) => Some(inner),
            _ => None,
        }
    }

    /// Whether a value of this type could be used where `wanted` is: the two agree
    /// wherever both are stated. An unknown type fits anything, and anything fits an
    /// unknown one — that is the gradual part.
    #[must_use]
    pub fn fits(&self, wanted: &Ty) -> bool {
        match (self, wanted) {
            (Ty::Unknown | Ty::Never, _) | (_, Ty::Unknown) => true,
            (Ty::List(a), Ty::List(b)) | (Ty::Option(a), Ty::Option(b)) => a.fits(b),
            (Ty::Map(ak, av), Ty::Map(bk, bv)) => ak.fits(bk) && av.fits(bv),
            (Ty::Result(ao, ae), Ty::Result(bo, be)) => ao.fits(bo) && ae.fits(be),
            (Ty::Fn(ap, ar), Ty::Fn(bp, br)) => {
                ap.len() == bp.len() && ap.iter().zip(bp).all(|(a, b)| a.fits(b)) && ar.fits(br)
            }
            (a, b) => a == b,
        }
    }

    /// The type of a value that is one of the two: theirs where they agree, unknown
    /// where they do not.
    #[must_use]
    pub fn join(&self, other: &Ty) -> Ty {
        match (self, other) {
            (Ty::Never, ty) | (ty, Ty::Never) => ty.clone(),
            (Ty::List(a), Ty::List(b)) => Ty::list(a.join(b)),
            (Ty::Option(a), Ty::Option(b)) => Ty::option(a.join(b)),
            (Ty::Map(ak, av), Ty::Map(bk, bv)) => Ty::map(ak.join(bk), av.join(bv)),
            (Ty::Result(ao, ae), Ty::Result(bo, be)) => Ty::result(ao.join(bo), ae.join(be)),
            (a, b) if a == b => a.clone(),
            _ => Ty::Unknown,
        }
    }

    /// The type with what is inside it forgotten: a `var` collection can be written in
    /// place, so only its kind is certain.
    #[must_use]
    pub fn shallow(&self) -> Ty {
        match self {
            Ty::List(_) => Ty::list(Ty::Unknown),
            Ty::Map(..) => Ty::map(Ty::Unknown, Ty::Unknown),
            other => other.clone(),
        }
    }

    /// The type named with its article, for a message: "an `Option`", "a `List`".
    #[must_use]
    pub fn described(&self) -> String {
        let name = self.to_string();
        let article = match name.chars().next() {
            Some('I' | 'O' | 'E' | 'A') => "an",
            _ => "a",
        };
        format!("{article} `{name}`")
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Unknown => f.write_str("?"),
            Ty::Never => f.write_str("Never"),
            Ty::Unit => f.write_str("Unit"),
            Ty::Int => f.write_str("Int"),
            Ty::Float => f.write_str("Float"),
            Ty::Bool => f.write_str("Bool"),
            Ty::Str => f.write_str("Str"),
            Ty::Principal => f.write_str("Principal"),
            Ty::List(item) if !item.is_known() => f.write_str("List"),
            Ty::List(item) => write!(f, "List[{item}]"),
            Ty::Map(key, value) if !key.is_known() && !value.is_known() => f.write_str("Map"),
            Ty::Map(key, value) => write!(f, "Map[{key}, {value}]"),
            Ty::Option(inner) if !inner.is_known() => f.write_str("Option"),
            Ty::Option(inner) => write!(f, "Option[{inner}]"),
            Ty::Result(ok, err) if !ok.is_known() && !err.is_known() => f.write_str("Result"),
            Ty::Result(ok, err) => write!(f, "Result[{ok}, {err}]"),
            Ty::Record(name) | Ty::Enum(name) | Ty::Capability(name) => f.write_str(name),
            Ty::Fn(params, ret) => {
                let params: Vec<String> = params.iter().map(ToString::to_string).collect();
                write!(f, "fn({}) -> {ret}", params.join(", "))
            }
        }
    }
}

/// A type in a prelude signature: a type, or a variable the receiver binds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SigTy {
    /// `?`: not stated, so not checked.
    Unknown,
    /// `()`.
    Unit,
    /// `Int`.
    Int,
    /// `Float`.
    Float,
    /// `Bool`.
    Bool,
    /// `Str`.
    Str,
    /// `Principal`.
    Principal,
    /// `T`, `K`, `V`, `E`, `U`.
    Var(char),
    /// The receiver's own type: `narrow` gives back the kind of capability it is
    /// called on.
    This,
    /// A record or capability the prelude declares, by name: `Response`.
    Named(String),
    /// `List[T]`.
    List(Box<SigTy>),
    /// `Map[K, V]`.
    Map(Box<SigTy>, Box<SigTy>),
    /// `Option[T]`.
    Option(Box<SigTy>),
    /// `Result[T, E]`.
    Result(Box<SigTy>, Box<SigTy>),
    /// `fn(A, B) -> R`: a function value.
    Fn(Vec<SigTy>, Box<SigTy>),
}

/// A prelude call's parameters and what it gives back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// The parameters' types; a method's receiver is not one of them.
    pub params: Vec<SigTy>,
    /// What it gives back.
    pub ret: SigTy,
}

impl Signature {
    /// Parse `(Int, T) -> Option[T]`. `None` if the text is not a signature.
    #[must_use]
    pub fn parse(text: &str) -> Option<Signature> {
        let mut parser = SigParser {
            chars: text.chars().collect(),
            at: 0,
        };
        let params = parser.params()?;
        parser.arrow()?;
        let ret = parser.ty()?;
        parser.skip_spaces();
        (parser.at == parser.chars.len()).then_some(Signature { params, ret })
    }

    /// What a call gives back, for a receiver and arguments of these types.
    ///
    /// The receiver binds the variables. An argument never narrows one: `get_or(k, 0)`
    /// on a map of unknown values gives back an unknown value, not an `Int`, because
    /// the value found may be anything. An argument given for a variable widens it
    /// instead — `first().unwrap_or("none")` on a list of `Int` is an `Int` or a `Str`.
    /// `U` is what a function argument gives back.
    #[must_use]
    pub fn returns(&self, receiver: &Ty, args: &[Ty], named: &dyn Fn(&str) -> Ty) -> Ty {
        let mut vars = bindings(receiver);
        for (param, arg) in self.params.iter().zip(args) {
            match param {
                SigTy::Var(var) => {
                    if let Some(bound) = vars.get_mut(var) {
                        *bound = bound.join(arg);
                    }
                }
                SigTy::Fn(_, ret) => {
                    if let (SigTy::Var(var), Ty::Fn(_, gives)) = (ret.as_ref(), arg) {
                        vars.insert(*var, (**gives).clone());
                    }
                }
                _ => {}
            }
        }
        instantiate(&self.ret, receiver, &vars, named)
    }

    /// What a function argument at `index` is called with, for a receiver of this type:
    /// `map` on a `List[Int]` calls its argument with an `Int`. `None` where that
    /// parameter is not a function.
    #[must_use]
    pub fn calls_with(
        &self,
        index: usize,
        receiver: &Ty,
        named: &dyn Fn(&str) -> Ty,
    ) -> Option<Vec<Ty>> {
        let SigTy::Fn(params, _) = self.params.get(index)? else {
            return None;
        };
        let vars = bindings(receiver);
        Some(
            params
                .iter()
                .map(|param| instantiate(param, receiver, &vars, named))
                .collect(),
        )
    }

    /// Whether what it gives back comes out of the receiver: its result's type names a
    /// variable the receiver binds (`get` gives an `Option[T]`, where `len` gives an
    /// `Int`), or leaves a part unstated (`entries` gives a `List[List[?]]`, the keys
    /// and the values). The label check reads it to tell a method that takes something
    /// out of a holder from one that only asks about the holder (ADR-0042).
    #[must_use]
    pub fn gives_contents(&self) -> bool {
        fn names_a_variable(ty: &SigTy) -> bool {
            match ty {
                SigTy::Var(_) | SigTy::Unknown => true,
                SigTy::List(inner) | SigTy::Option(inner) => names_a_variable(inner),
                SigTy::Map(key, value) | SigTy::Result(key, value) => {
                    names_a_variable(key) || names_a_variable(value)
                }
                SigTy::Fn(params, ret) => {
                    params.iter().any(names_a_variable) || names_a_variable(ret)
                }
                _ => false,
            }
        }
        names_a_variable(&self.ret)
    }

    /// The type a parameter asks for, where the signature states one outright: a
    /// scalar the runtime insists on (`split` needs a `Str`), or a kind of collection.
    /// A variable asks for nothing here — a list takes items of any type.
    #[must_use]
    pub fn wants(&self, index: usize) -> Ty {
        match self.params.get(index) {
            Some(SigTy::Int) => Ty::Int,
            Some(SigTy::Float) => Ty::Float,
            Some(SigTy::Bool) => Ty::Bool,
            Some(SigTy::Str) => Ty::Str,
            Some(SigTy::List(_)) => Ty::list(Ty::Unknown),
            _ => Ty::Unknown,
        }
    }
}

/// The variables a receiver's type binds.
fn bindings(receiver: &Ty) -> BTreeMap<char, Ty> {
    let mut vars = BTreeMap::new();
    match receiver {
        Ty::List(item) | Ty::Option(item) => {
            vars.insert('T', (**item).clone());
        }
        Ty::Map(key, value) => {
            vars.insert('K', (**key).clone());
            vars.insert('V', (**value).clone());
        }
        Ty::Result(ok, err) => {
            vars.insert('T', (**ok).clone());
            vars.insert('E', (**err).clone());
        }
        _ => {}
    }
    vars
}

fn instantiate(
    ty: &SigTy,
    receiver: &Ty,
    vars: &BTreeMap<char, Ty>,
    named: &dyn Fn(&str) -> Ty,
) -> Ty {
    let inner = |ty: &SigTy| instantiate(ty, receiver, vars, named);
    match ty {
        SigTy::Unknown => Ty::Unknown,
        SigTy::Unit => Ty::Unit,
        SigTy::Int => Ty::Int,
        SigTy::Float => Ty::Float,
        SigTy::Bool => Ty::Bool,
        SigTy::Str => Ty::Str,
        SigTy::Principal => Ty::Principal,
        SigTy::Var(var) => vars.get(var).cloned().unwrap_or(Ty::Unknown),
        SigTy::This => receiver.clone(),
        SigTy::Named(name) => named(name),
        SigTy::List(item) => Ty::list(inner(item)),
        SigTy::Map(key, value) => Ty::map(inner(key), inner(value)),
        SigTy::Option(item) => Ty::option(inner(item)),
        SigTy::Result(ok, err) => Ty::result(inner(ok), inner(err)),
        SigTy::Fn(params, ret) => Ty::Fn(params.iter().map(inner).collect(), Box::new(inner(ret))),
    }
}

struct SigParser {
    chars: Vec<char>,
    at: usize,
}

impl SigParser {
    fn skip_spaces(&mut self) {
        while self.chars.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }

    fn eat(&mut self, wanted: char) -> bool {
        self.skip_spaces();
        if self.chars.get(self.at) == Some(&wanted) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn arrow(&mut self) -> Option<()> {
        (self.eat('-') && self.eat('>')).then_some(())
    }

    /// `(` types `)`.
    fn params(&mut self) -> Option<Vec<SigTy>> {
        self.eat('(').then_some(())?;
        let mut params = Vec::new();
        if self.eat(')') {
            return Some(params);
        }
        loop {
            params.push(self.ty()?);
            if self.eat(')') {
                return Some(params);
            }
            self.eat(',').then_some(())?;
        }
    }

    /// `[` types `]`, exactly `count` of them.
    fn args(&mut self, count: usize) -> Option<Vec<SigTy>> {
        self.eat('[').then_some(())?;
        let mut args = Vec::new();
        loop {
            args.push(self.ty()?);
            if self.eat(']') {
                return (args.len() == count).then_some(args);
            }
            self.eat(',').then_some(())?;
        }
    }

    fn ty(&mut self) -> Option<SigTy> {
        self.skip_spaces();
        if self.eat('?') {
            return Some(SigTy::Unknown);
        }
        let start = self.at;
        while self
            .chars
            .get(self.at)
            .is_some_and(char::is_ascii_alphanumeric)
        {
            self.at += 1;
        }
        let name: String = self.chars[start..self.at].iter().collect();
        Some(match name.as_str() {
            "" => return None,
            "fn" => {
                let params = self.params()?;
                self.arrow()?;
                SigTy::Fn(params, Box::new(self.ty()?))
            }
            "Unit" => SigTy::Unit,
            "Int" => SigTy::Int,
            "Float" => SigTy::Float,
            "Bool" => SigTy::Bool,
            "Str" => SigTy::Str,
            "Principal" => SigTy::Principal,
            "Self" => SigTy::This,
            "T" | "K" | "V" | "E" | "U" => SigTy::Var(name.chars().next()?),
            "List" => SigTy::List(Box::new(self.args(1)?.remove(0))),
            "Option" => SigTy::Option(Box::new(self.args(1)?.remove(0))),
            "Map" => {
                let mut args = self.args(2)?;
                let value = args.remove(1);
                SigTy::Map(Box::new(args.remove(0)), Box::new(value))
            }
            "Result" => {
                let mut args = self.args(2)?;
                let err = args.remove(1);
                SigTy::Result(Box::new(args.remove(0)), Box::new(err))
            }
            _ => SigTy::Named(name),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unnamed(_: &str) -> Ty {
        Ty::Unknown
    }

    #[test]
    fn an_unknown_type_fits_anything_and_two_stated_types_must_agree() {
        assert!(Ty::Unknown.fits(&Ty::Int) && Ty::Int.fits(&Ty::Unknown));
        assert!(Ty::list(Ty::Unknown).fits(&Ty::list(Ty::Int)));
        assert!(
            !Ty::Int.fits(&Ty::Float),
            "no coercion: the runtime has none"
        );
        assert!(!Ty::list(Ty::Int).fits(&Ty::list(Ty::Str)));
        assert!(!Ty::option(Ty::Int).fits(&Ty::Int));
        assert!(Ty::Never.fits(&Ty::Int));
    }

    #[test]
    fn a_join_keeps_what_two_types_agree_on() {
        assert_eq!(Ty::Int.join(&Ty::Int), Ty::Int);
        assert_eq!(Ty::Int.join(&Ty::Str), Ty::Unknown);
        assert_eq!(Ty::Never.join(&Ty::Str), Ty::Str);
        assert_eq!(
            Ty::list(Ty::Int).join(&Ty::list(Ty::Str)),
            Ty::list(Ty::Unknown)
        );
        assert_eq!(Ty::Unknown.join(&Ty::Int), Ty::Unknown);
    }

    #[test]
    fn a_signature_is_read_and_answers_for_its_receiver() {
        let get = Signature::parse("(Int) -> Option[T]").unwrap();
        assert_eq!(
            get.returns(&Ty::list(Ty::Str), &[Ty::Int], &unnamed),
            Ty::option(Ty::Str)
        );
        assert_eq!(
            get.returns(&Ty::Unknown, &[Ty::Int], &unnamed),
            Ty::option(Ty::Unknown)
        );
        let map = Signature::parse("(fn(T) -> U) -> List[U]").unwrap();
        let doubling = Ty::Fn(vec![Ty::Int], Box::new(Ty::Float));
        assert_eq!(
            map.returns(&Ty::list(Ty::Int), &[doubling], &unnamed),
            Ty::list(Ty::Float)
        );
        assert_eq!(Signature::parse("(Int -> Int"), None);
        assert_eq!(Signature::parse("() -> Map[Str]"), None);
    }

    #[test]
    fn an_argument_widens_a_variable_and_never_narrows_one() {
        let get_or = Signature::parse("(K, V) -> V").unwrap();
        // The value found may be anything: the default says nothing about it.
        let unknown = Ty::map(Ty::Unknown, Ty::Unknown);
        assert_eq!(
            get_or.returns(&unknown, &[Ty::Str, Ty::Int], &unnamed),
            Ty::Unknown
        );
        let counts = Ty::map(Ty::Str, Ty::Int);
        assert_eq!(
            get_or.returns(&counts, &[Ty::Str, Ty::Int], &unnamed),
            Ty::Int
        );
        // A default of another type: the result is one or the other.
        assert_eq!(
            get_or.returns(&counts, &[Ty::Str, Ty::Str], &unnamed),
            Ty::Unknown
        );
    }

    #[test]
    fn a_type_is_described_with_its_article() {
        assert_eq!(Ty::option(Ty::Int).described(), "an `Option[Int]`");
        assert_eq!(Ty::list(Ty::Unknown).described(), "a `List`");
        assert_eq!(Ty::Int.described(), "an `Int`");
        assert_eq!(Ty::Unit.described(), "a `Unit`");
    }
}
