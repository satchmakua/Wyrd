//! The operations that send data out of a run (§11.3). The prelude lists them
//! (`prelude::SINKS`): a run holds labels at them (M31, ADR-0036), and `wyrd audit`
//! reports the calls of them a module makes (M33, ADR-0042). This holds the list to
//! what a run does: given labeled data, every operation of a prelude capability is
//! refused if the list has it, and carried out if it does not.

use std::path::{Path, PathBuf};

use wyrd_check::prelude;
use wyrd_eval::{
    run_in_world, Declassification, Grants, Host, HttpRequest, HttpResponse, ModelAnswer,
    ModelCall, Provenance, RunConfig,
};
use wyrd_syntax::parse;

/// A host that answers everything, and counts what it was asked to do.
#[derive(Default)]
struct Open {
    asked: usize,
}

impl Host for Open {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(Path::new("/work"), path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        Ok(self.fs_locate(path))
    }

    fn fs_read(&mut self, _real: &Path) -> Result<String, String> {
        self.asked += 1;
        Ok("text".to_string())
    }

    fn fs_write(&mut self, _real: &Path, _text: &str) -> Result<(), String> {
        self.asked += 1;
        Ok(())
    }

    fn fs_list(&mut self, _real: &Path) -> Result<Vec<String>, String> {
        self.asked += 1;
        Ok(Vec::new())
    }

    fn fs_exists(&mut self, _real: &Path) -> bool {
        self.asked += 1;
        true
    }

    fn http(&mut self, _request: &HttpRequest) -> Result<HttpResponse, String> {
        self.asked += 1;
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: "ok".to_string(),
        })
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        self.asked += 1;
        Ok(ModelAnswer {
            text: "{\"title\": \"t\"}".to_string(),
            input_tokens: 1,
            output_tokens: 1,
            stop: "end".to_string(),
        })
    }

    fn env(&mut self, _name: &str) -> Option<String> {
        None
    }

    fn now_ms(&mut self) -> i64 {
        0
    }

    fn sleep_ms(&mut self, _ms: u64) {}

    fn tool(
        &mut self,
        _name: &str,
        _args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        run()
    }

    fn cite(&mut self, _citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
        Err("this test's world has no file to cite".to_string())
    }

    fn declassify(&mut self, _act: &Declassification) {}

    fn provenance(&mut self, _provenance: &Provenance) {}
}

/// A call of each operation of each prelude capability that takes data, given a
/// labeled value: what the secret's text is, and the call.
const CALLS: &[(&str, &str, &str, &str)] = &[
    ("Fs", "read", "data/a.txt", "fs.read(secret.text)"),
    (
        "Fs",
        "write",
        "words",
        "fs.write(\"out/a.txt\", secret.text)",
    ),
    ("Fs", "list", "data", "fs.list(secret.text)"),
    ("Fs", "exists", "data/a.txt", "fs.exists(secret.text)"),
    ("Net", "get", "http://api.example/x", "net.get(secret.text)"),
    (
        "Net",
        "post",
        "words",
        "net.post(\"http://api.example/x\", secret.text)",
    ),
    (
        "Net",
        "put",
        "words",
        "net.put(\"http://api.example/x\", secret.text)",
    ),
    (
        "Net",
        "patch",
        "words",
        "net.patch(\"http://api.example/x\", secret.text)",
    ),
    (
        "Net",
        "delete",
        "http://api.example/x",
        "net.delete(secret.text)",
    ),
    ("Model", "complete", "words", "model.complete(secret.text)"),
    (
        "Model",
        "extract",
        "words",
        "model.extract(secret.text, Map.from([[\"title\", \"Str\"]]))",
    ),
];

const GRANTS: [&str; 3] = ["fs=.", "net=api.example", "model=anthropic/claude-opus-5-5"];

/// Run one call with nothing cleared: the code the run stopped with, if it stopped, and
/// how many times the host was asked to do anything.
fn run(text: &str, call: &str) -> (Option<&'static str>, usize) {
    let source = format!(
        "module m\n\nstruct Secret {{ text: Str @ {{s}} }}\n\n\
         fn main(fs: Fs, net: Net, model: Model) -> Str \
         uses {{ io.fs.read, io.fs.write, io.net, io.model }} {{\n    \
         let secret = Secret {{ text: \"{text}\" }}\n    {call}\n    \"done\"\n}}\n"
    );
    let parsed = parse(&source);
    assert!(!parsed.has_errors(), "{source}\n{:#?}", parsed.diagnostics);
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "{source}\n{:#?}",
        checked.diagnostics
    );
    let config = RunConfig {
        grants: Grants::parse(&GRANTS).expect("well-formed grants"),
        effect_bound: checked
            .effects_of("main")
            .map(|row| row.to_vec().into_iter().collect()),
        ..RunConfig::default()
    };
    let mut host = Open::default();
    let outcome = run_in_world(&parsed.module, "main", config, &mut host);
    (
        outcome.err().map(|failure| failure.error.code()),
        host.asked,
    )
}

#[test]
fn a_run_holds_labels_at_the_operations_the_prelude_lists_and_at_no_other() {
    for &(capability, operation, text, call) in CALLS {
        let (stopped, asked) = run(text, call);
        if prelude::is_sink(capability, operation) {
            // Refused before the host is asked to do anything.
            assert_eq!(stopped, Some("W8001"), "{capability}.{operation}");
            assert_eq!(asked, 0, "{capability}.{operation}");
        } else {
            assert_eq!(stopped, None, "{capability}.{operation}");
            assert_eq!(asked, 1, "{capability}.{operation}");
        }
    }
}

#[test]
fn every_operation_that_takes_data_is_tried_and_the_list_names_only_real_ones() {
    // A new operation of a prelude capability has to be given a line here, which is
    // where it is decided whether it sends data out.
    for capability in prelude::CAPABILITIES {
        for operation in capability.operations {
            let tried = CALLS
                .iter()
                .any(|(of, name, _, _)| *of == capability.name && *name == operation.name);
            // `declassify` takes a label off; it sends nothing anywhere.
            assert!(
                tried || capability.name == "Declassify",
                "`{}.{}` is not tried",
                capability.name,
                operation.name
            );
        }
    }
    for (capability, operation) in prelude::SINKS {
        let known = prelude::capability(capability)
            .is_some_and(|known| known.operations.iter().any(|op| op.name == *operation));
        assert!(known, "`{capability}.{operation}` is no operation");
    }
    let sinks = CALLS
        .iter()
        .filter(|(capability, operation, _, _)| prelude::is_sink(capability, operation))
        .count();
    assert_eq!(sinks, prelude::SINKS.len());
}
