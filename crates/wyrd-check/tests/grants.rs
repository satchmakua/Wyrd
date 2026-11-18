//! Grant contexts (§9.4): what a grant elaborates to, and where it stops.

use wyrd_check::{check_module, grants::elaborate};
use wyrd_syntax::{format_module, parse, Diagnostic};

const HELPERS: &str = "
fn load(path: Str, fs: Fs) -> Str uses { io.fs.read } {
    fs.read(path).unwrap_or(\"\")
}

fn fetch(url: Str, net: Net) uses { io.net } {
    net.get(url)
}

fn both(fs: Fs, net: Net) uses { io.fs.read, io.net } {
    0
}

fn labelled(fs: Fs, label: Str) uses { io.fs.read } {
    label
}
";

fn module(main: &str) -> String {
    format!("module grants\n{HELPERS}\n{main}\n")
}

/// The source of `main` once elaborated, which must also check cleanly.
fn elaborated_main(main: &str) -> String {
    let src = module(main);
    let parsed = parse(&src);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let checked = check_module(&parsed.module);
    assert!(checked.diagnostics.is_empty(), "{:#?}", checked.diagnostics);
    let (elaborated, diagnostics) = elaborate(&parsed.module);
    assert!(diagnostics.is_empty());
    let text = format_module(&elaborated);
    text[text.find("fn main").expect("a main")..].to_string()
}

fn diagnostics(main: &str) -> (String, Vec<Diagnostic>) {
    let src = module(main);
    let parsed = parse(&src);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let found = check_module(&parsed.module).diagnostics;
    (src, found)
}

fn apply(src: &str, diagnostic: &Diagnostic) -> String {
    let repair = diagnostic.repair.as_ref().expect("a repair");
    let (start, end) = (repair.span.start as usize, repair.span.end as usize);
    format!("{}{}{}", &src[..start], repair.replacement, &src[end..])
}

#[test]
fn a_grant_fills_missing_capability_parameters_by_name() {
    let main = elaborated_main(
        "fn main(fs: Fs, net: Net) uses { io.fs.read, io.net } {
    grant { fs: fs, net: net } in {
        load(\"a.txt\")
        fetch(\"http://example.com/\")
        both()
    }
}",
    );
    assert!(main.contains("load(\"a.txt\", fs: fs)"), "{main}");
    assert!(
        main.contains("fetch(\"http://example.com/\", net: net)"),
        "{main}"
    );
    assert!(main.contains("both(fs: fs, net: net)"), "{main}");
}

#[test]
fn a_grant_leaves_alone_what_it_does_not_fill() {
    let src = module(
        "fn main(fs: Fs, other: Fs) uses { io.fs.read } {
    grant { fs: fs } in {
        load(\"a.txt\", other)
        labelled(\"x\")
    }
}",
    );
    let parsed = parse(&src);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let (elaborated, refused) = elaborate(&parsed.module);
    assert!(refused.is_empty());
    let main = format_module(&elaborated);
    // Already given: kept. A parameter before it that is not a capability: the grant
    // cannot skip past it, so nothing is added —
    assert!(main.contains("load(\"a.txt\", other)"), "{main}");
    assert!(main.contains("labelled(\"x\")"), "{main}");
    // — and the call it leaves is short an argument, which the checker says.
    let found = check_module(&parsed.module).diagnostics;
    assert!(
        found
            .iter()
            .any(|d| d.code == "W0217" && d.message.contains("`labelled` takes 2")),
        "{found:#?}"
    );
}

#[test]
fn a_value_that_is_not_a_name_is_evaluated_once() {
    let main = elaborated_main(
        "fn main(fs: Fs) uses { io.fs.read } {
    let fs_grant = 1
    grant { fs: fs.read_only() } in {
        load(\"a.txt\")
        load(\"b.txt\")
    }
}",
    );
    // Bound to a fresh local that nothing else in the function uses.
    assert!(main.contains("let fs_grant_2 = fs.read_only()"), "{main}");
    assert!(main.contains("load(\"a.txt\", fs: fs_grant_2)"), "{main}");
    assert!(main.contains("load(\"b.txt\", fs: fs_grant_2)"), "{main}");
    assert_eq!(main.matches("read_only").count(), 1, "{main}");
}

#[test]
fn an_inner_grant_overrides_an_outer_one_and_literals_inherit() {
    let main = elaborated_main(
        "fn main(fs: Fs, narrow: Fs) uses { io.fs.read } {
    grant { fs: fs } in {
        load(\"outer.txt\")
        grant { fs: narrow } in {
            load(\"inner.txt\")
        }
        [\"x.txt\"].map(fn(path) { load(path) })
    }
}",
    );
    assert!(main.contains("load(\"outer.txt\", fs: fs)"), "{main}");
    assert!(main.contains("load(\"inner.txt\", fs: narrow)"), "{main}");
    assert!(main.contains("load(path, fs: fs)"), "{main}");
}

#[test]
fn a_call_to_a_local_of_the_same_name_is_not_filled() {
    let main = elaborated_main(
        "fn main(fs: Fs) uses { io.fs.read } {
    let load = fn(path) { path }
    grant { fs: fs } in {
        load(\"a.txt\")
    }
}",
    );
    assert!(main.contains("load(\"a.txt\")\n"), "{main}");
}

#[test]
fn a_grant_does_not_cross_into_code_running_as_another_principal() {
    let (src, found) = diagnostics(
        "fn main(me: Principal, fs: Fs) uses { io.fs.read } {
    let bot = me.derive(\"agent:bot\")
    grant { fs: fs.read_only() } in {
        load(\"mine.txt\")
        as bot {
            load(\"theirs.txt\")
        }
    }
}",
    );
    assert_eq!(found.len(), 1, "{found:#?}");
    let crossing = &found[0];
    assert_eq!(crossing.code, "W2109");
    assert!(
        crossing.message.contains("`load` would take `fs`"),
        "{}",
        crossing.message
    );
    let call = &src[crossing.span.start as usize..crossing.span.end as usize];
    assert_eq!(call, "load(\"theirs.txt\")");

    // The repair writes the argument out, as the grant wrote it, and then it checks.
    let repaired = apply(&src, crossing);
    assert!(
        repaired.contains("load(\"theirs.txt\", fs: fs.read_only())"),
        "{repaired}"
    );
    let parsed = parse(&repaired);
    assert!(check_module(&parsed.module).diagnostics.is_empty());
}

#[test]
fn inside_an_as_block_a_grant_of_its_own_works() {
    let main = elaborated_main(
        "fn main(me: Principal, fs: Fs) uses { io.fs.read } {
    let bot = me.derive(\"agent:bot\")
    let theirs = fs.read_only()
    grant { fs: fs } in {
        as bot {
            grant { fs: theirs } in {
                load(\"theirs.txt\")
            }
        }
    }
}",
    );
    assert!(main.contains("load(\"theirs.txt\", fs: theirs)"), "{main}");
}

#[test]
fn a_call_with_no_argument_is_repaired_without_a_leading_comma() {
    let (src, found) = diagnostics(
        "fn main(me: Principal, fs: Fs, net: Net) uses { io.fs.read, io.net } {
    grant { fs: fs, net: net } in {
        as me.derive(\"agent:bot\") {
            both()
        }
    }
}",
    );
    assert_eq!(found.len(), 1, "{found:#?}");
    let repaired = apply(&src, &found[0]);
    assert!(repaired.contains("both(fs: fs, net: net)"), "{repaired}");
}
