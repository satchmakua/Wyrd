//! The prelude's signatures, held to the interpreter.
//!
//! The checker types a call from the signature its prelude row declares, so a row that
//! promised more than the interpreter does would reject a program that runs. Here every
//! built-in method, function, and ambient operation is called with sample arguments,
//! and what the interpreter gives back must be what the signature says it gives.
//!
//! Capability operations need a world to reach; `tests/world.rs` runs those.

use wyrd_check::prelude::{self, Receiver};
use wyrd_check::ty::{SigTy, Signature, Ty};
use wyrd_eval::{run_in_world, Key, NoWorld, RunConfig, Value};
use wyrd_syntax::parse;

/// Whether `value` is of type `ty`, as far as `ty` says.
fn agrees(ty: &Ty, value: &Value) -> bool {
    match (ty, value) {
        (Ty::Unknown, _)
        | (Ty::Unit, Value::Unit)
        | (Ty::Int, Value::Int { .. })
        | (Ty::Float, Value::Float { .. })
        | (Ty::Bool, Value::Bool { .. })
        | (Ty::Str, Value::Str { .. })
        | (Ty::Principal, Value::Principal { .. }) => true,
        (Ty::List(item), Value::List { items }) => items.iter().all(|value| agrees(item, value)),
        (Ty::Map(key, held), Value::Map { entries }) => entries.iter().all(|(k, v)| {
            let key_agrees = matches!(
                (key.as_ref(), k),
                (Ty::Unknown, _)
                    | (Ty::Str, Key::Str(_))
                    | (Ty::Int, Key::Int(_))
                    | (Ty::Bool, Key::Bool(_))
            );
            key_agrees && agrees(held, v)
        }),
        (
            Ty::Option(inner),
            Value::Variant {
                owner,
                name,
                payload,
            },
        ) if &**owner == "Option" => match &**name {
            "Some" => payload.len() == 1 && agrees(inner, &payload[0]),
            "None" => payload.is_empty(),
            _ => false,
        },
        (
            Ty::Result(ok, err),
            Value::Variant {
                owner,
                name,
                payload,
            },
        ) if &**owner == "Result" => match &**name {
            "Ok" => payload.len() == 1 && agrees(ok, &payload[0]),
            "Err" => payload.len() == 1 && agrees(err, &payload[0]),
            _ => false,
        },
        (Ty::Record(name), Value::Record { name: actual, .. }) => name.as_str() == &**actual,
        _ => false,
    }
}

#[test]
fn a_value_of_another_type_does_not_agree() {
    assert!(!agrees(&Ty::Int, &Value::str("a")));
    assert!(!agrees(
        &Ty::list(Ty::Int),
        &Value::list(vec![Value::int(1), Value::str("a")])
    ));
    assert!(!agrees(&Ty::option(Ty::Int), &Value::int(1)));
    assert!(!agrees(&Ty::Unit, &Value::int(1)));
    assert!(agrees(
        &Ty::list(Ty::Unknown),
        &Value::list(vec![Value::str("a")])
    ));
}

/// A sample argument for a parameter: its text, and its type.
fn sample(param: &SigTy) -> (String, Ty) {
    match param {
        // The receivers below hold `Int`s, keyed by "k", and fail with text.
        SigTy::Int | SigTy::Unknown | SigTy::Var('T' | 'V' | 'U') => ("1".into(), Ty::Int),
        SigTy::Float => ("1.5".into(), Ty::Float),
        SigTy::Bool => ("true".into(), Ty::Bool),
        SigTy::Str => ("\"1\"".into(), Ty::Str),
        SigTy::Var('K') => ("\"k\"".into(), Ty::Str),
        SigTy::Var('E') => ("\"no\"".into(), Ty::Str),
        SigTy::List(item) => {
            let (text, ty) = sample(item);
            (format!("[{text}]"), Ty::list(ty))
        }
        SigTy::Map(..) => ("Map.from([[\"k\", 1]])".into(), Ty::map(Ty::Str, Ty::Int)),
        // A function that gives back its first argument, or `true` where a `Bool` is
        // asked for.
        SigTy::Fn(params, ret) => {
            let names: Vec<String> = (0..params.len()).map(|i| format!("p{i}")).collect();
            let takes: Vec<Ty> = params.iter().map(|param| sample(param).1).collect();
            let (body, gives) = match ret.as_ref() {
                SigTy::Bool => ("true".to_string(), Ty::Bool),
                _ => (
                    names.first().cloned().unwrap_or_else(|| "1".into()),
                    takes.first().cloned().unwrap_or(Ty::Int),
                ),
            };
            (
                format!("fn({}) {{ {body} }}", names.join(", ")),
                Ty::Fn(takes, Box::new(gives)),
            )
        }
        // An actor whose behavior keeps its state, and the policy it is supervised by.
        SigTy::Named(name) if name == "Actor" => (
            "Actor.spawn(\"a\", fn(state, message) { state }, 1, Supervisor.escalate())".into(),
            Ty::Unknown,
        ),
        SigTy::Named(name) if name == "Supervisor" => ("Supervisor.escalate()".into(), Ty::Unknown),
        other => panic!("no sample argument for a parameter of type {other:?}"),
    }
}

/// Run `main` of `source`, which must check cleanly first: the samples are programs a
/// correct signature accepts.
fn run(source: &str) -> Value {
    let parsed = parse(source);
    assert!(
        parsed.diagnostics.is_empty(),
        "{source}\n{:#?}",
        parsed.diagnostics
    );
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "the checker rejects a sample the interpreter is about to run:\n{source}\n{:#?}",
        checked.diagnostics
    );
    run_in_world(&parsed.module, "main", RunConfig::default(), &mut NoWorld)
        .unwrap_or_else(|failure| panic!("{source}\n{failure:?}"))
        .value
}

/// The receivers each kind of method is called on: text, type, and the methods that
/// stop the run on that receiver (taking a value out of where there is none).
fn receivers(kind: Receiver) -> Vec<(&'static str, Ty, &'static [&'static str])> {
    match kind {
        Receiver::Any => vec![
            ("1", Ty::Int, &[]),
            ("\"a\"", Ty::Str, &[]),
            ("[1]", Ty::list(Ty::Int), &[]),
        ],
        Receiver::Str => vec![("\"12\"", Ty::Str, &[]), ("\"a b\"", Ty::Str, &[])],
        Receiver::Int => vec![("7", Ty::Int, &[])],
        Receiver::Float => vec![("2.5", Ty::Float, &[])],
        Receiver::List => vec![("[3, 1, 2]", Ty::list(Ty::Int), &[])],
        Receiver::Map => vec![("Map.from([[\"k\", 1]])", Ty::map(Ty::Str, Ty::Int), &[])],
        Receiver::Option => vec![
            ("Some(1)", Ty::option(Ty::Int), &[]),
            ("None", Ty::option(Ty::Int), &["unwrap"]),
        ],
        Receiver::Result => vec![
            ("Ok(1)", Ty::result(Ty::Int, Ty::Str), &[]),
            ("Err(\"no\")", Ty::result(Ty::Int, Ty::Str), &["unwrap"]),
        ],
        Receiver::Principal => vec![("me.derive(\"agent:a\")", Ty::Principal, &[])],
    }
}

#[test]
fn every_method_gives_back_what_its_signature_says() {
    let mut called = 0;
    for method in prelude::METHODS {
        let sig = Signature::parse(method.sig)
            .unwrap_or_else(|| panic!("`{}` is not a signature", method.sig));
        for (receiver, receiver_ty, stops) in receivers(method.receiver) {
            if stops.contains(&method.name) {
                continue;
            }
            for &arity in method.arity {
                let (mut texts, mut types) = (Vec::new(), Vec::new());
                for param in sig.params.iter().take(arity) {
                    // A principal is derived by a `kind:name`.
                    let (text, ty) = if method.receiver == Receiver::Principal {
                        ("\"agent:b\"".to_string(), Ty::Str)
                    } else {
                        sample(param)
                    };
                    texts.push(text);
                    types.push(ty);
                }
                assert_eq!(
                    texts.len(),
                    arity,
                    "`{}` declares fewer parameters than its arity {arity}",
                    method.sig
                );
                let takes = if method.receiver == Receiver::Principal {
                    "me: Principal"
                } else {
                    ""
                };
                let source = format!(
                    "module m\nfn main({takes}) {{\n    var r = {receiver}\n    r.{}({})\n}}\n",
                    method.name,
                    texts.join(", ")
                );
                let value = run(&source);
                let declared = sig.returns(&receiver_ty, &types, &|_| Ty::Unknown);
                assert!(
                    agrees(&declared, &value),
                    "`{}.{}` is declared `{}` — {declared} on this receiver — but gave `{value}`:\n{source}",
                    receiver,
                    method.name,
                    method.sig
                );
                called += 1;
            }
        }
    }
    assert!(called >= prelude::METHODS.len(), "{called} calls");
}

#[test]
fn every_function_gives_back_what_its_signature_says() {
    for function in prelude::FUNCTIONS {
        let sig = Signature::parse(function.sig)
            .unwrap_or_else(|| panic!("`{}` is not a signature", function.sig));
        for &arity in function.arity {
            let (mut texts, mut types) = (Vec::new(), Vec::new());
            for param in sig.params.iter().take(arity) {
                let (text, ty) = match function.path {
                    // A map is made from pairs.
                    "Map.from" => ("[[\"k\", 1]]".to_string(), Ty::list(Ty::list(Ty::Unknown))),
                    _ => sample(param),
                };
                texts.push(text);
                types.push(ty);
            }
            let source = format!(
                "module m\nfn main() {{\n    {}({})\n}}\n",
                function.path,
                texts.join(", ")
            );
            let value = run(&source);
            let declared = sig.returns(&Ty::Unknown, &types, &|_| Ty::Unknown);
            assert!(
                agrees(&declared, &value),
                "`{}` is declared `{}` but gave `{value}`:\n{source}",
                function.path,
                function.sig
            );
        }
    }
    // Text that is JSON and text that is not are both a `Result`.
    for text in ["[1, 2]", "{\\\"a\\\": 1}", "not json"] {
        let value = run(&format!(
            "module m\nfn main() {{\n    json.parse(\"{text}\")\n}}\n"
        ));
        assert!(
            agrees(&Ty::result(Ty::Unknown, Ty::Str), &value),
            "{text}: {value}"
        );
    }
}

#[test]
fn every_ambient_operation_gives_back_what_its_signature_says() {
    for operation in prelude::OPERATIONS {
        let sig = Signature::parse(operation.sig)
            .unwrap_or_else(|| panic!("`{}` is not a signature", operation.sig));
        assert_eq!(
            sig.params.len(),
            operation.arity,
            "`{}`: `{}`",
            operation.path,
            operation.sig
        );
        let texts: Vec<String> = sig.params.iter().map(|param| sample(param).0).collect();
        let source = format!(
            "module m\nfn main() uses {{ {} }} {{\n    {}({})\n}}\n",
            operation.effect,
            operation.path,
            texts.join(", ")
        );
        let value = run(&source);
        let declared = sig.returns(&Ty::Unknown, &[], &|_| Ty::Unknown);
        assert!(
            agrees(&declared, &value),
            "`{}` is declared `{}` but gave `{value}`:\n{source}",
            operation.path,
            operation.sig
        );
    }
}
