//! Places: where data comes from and where it goes, as an operator names them (§11.3).
//!
//! A `--label` flag names a place as a source and a `--clear` flag as where data may go
//! (M31, ADR-0036); a flow rule's `except` lists the places it lets data go (M34,
//! ADR-0043). All three write a place the same way, so it is read in one place: here.

/// A place a `--label` names as a source, a `--clear` as where data may go, or a flow
/// rule as an exception: `fs:out`, `net:api.github.com`,
/// `model:anthropic/claude-opus-5-5`, `env:TOKEN`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// A file, or a directory and what is beneath it, by its real path.
    Fs(String),
    /// A host, exactly.
    Net(String),
    /// A model, `provider/id`.
    Model(String),
    /// An environment variable, by name: a source only.
    Env(String),
}

impl Place {
    /// Read a place as a flag writes it.
    ///
    /// # Errors
    ///
    /// When it names no kind of place, or an empty one.
    pub fn parse(text: &str) -> Result<Place, String> {
        let Some((kind, rest)) = text.split_once(':') else {
            return Err(format!(
                "`{text}` is not a place: write `fs:<path>`, `net:<host>`, \
                 `model:<provider>/<id>`, or `env:<NAME>`"
            ));
        };
        let rest = rest.trim();
        if rest.is_empty() {
            return Err(format!("`{text}` names no {kind}"));
        }
        match kind.trim() {
            "fs" => Ok(Place::Fs(rest.to_string())),
            "net" => {
                if rest.contains(['/', ':', '@', ' ']) {
                    return Err(format!(
                        "`{rest}` is not a host: `net:` takes a host alone, like \
                         `net:api.github.com`"
                    ));
                }
                Ok(Place::Net(rest.to_ascii_lowercase()))
            }
            "model" if rest.contains('/') => Ok(Place::Model(rest.to_string())),
            "model" => Err(format!(
                "`{rest}` is not a model: one is written provider/id, like \
                 `model:anthropic/claude-opus-5-5`"
            )),
            "env" => Ok(Place::Env(rest.to_string())),
            other => Err(format!(
                "`{other}` is not a kind of place: it is `fs`, `net`, `model`, or `env`"
            )),
        }
    }

    /// The place as a flag writes it.
    #[must_use]
    pub fn written(&self) -> String {
        match self {
            Place::Fs(path) => format!("fs:{path}"),
            Place::Net(host) => format!("net:{host}"),
            Place::Model(id) => format!("model:{id}"),
            Place::Env(name) => format!("env:{name}"),
        }
    }

    /// The kind of sink the place is, if data can be sent to it: the environment is a
    /// source only.
    #[must_use]
    pub fn sink(&self) -> Option<Sink> {
        match self {
            Place::Fs(_) => Some(Sink::Fs),
            Place::Net(_) => Some(Sink::Net),
            Place::Model(_) => Some(Sink::Model),
            Place::Env(_) => None,
        }
    }
}

/// A kind of sink: where an operation that sends data out of a run sends it. Each is a
/// prelude capability, and the word a place of that kind starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sink {
    /// A file written (`Fs.write`).
    Fs,
    /// A request made (every `Net` operation).
    Net,
    /// A model called (`Model.complete`, `Model.extract`).
    Model,
}

impl Sink {
    /// Every kind of sink, in the order reports list them.
    pub const ALL: [Sink; 3] = [Sink::Fs, Sink::Net, Sink::Model];

    /// The kind as a place and a flow rule write it: `fs`, `net`, `model`.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Sink::Fs => "fs",
            Sink::Net => "net",
            Sink::Model => "model",
        }
    }

    /// The kind `word` names, if it names one.
    #[must_use]
    pub fn named(word: &str) -> Option<Sink> {
        Sink::ALL.into_iter().find(|sink| sink.word() == word)
    }

    /// The prelude capability whose operations send to it: `Fs`, `Net`, `Model`.
    #[must_use]
    pub fn capability(self) -> &'static str {
        match self {
            Sink::Fs => "Fs",
            Sink::Net => "Net",
            Sink::Model => "Model",
        }
    }

    /// What sending to it is, as a report says it: `a write to a file`.
    #[must_use]
    pub fn sending(self) -> &'static str {
        match self {
            Sink::Fs => "a write to a file",
            Sink::Net => "a request to a host",
            Sink::Model => "a call of a model",
        }
    }

    /// The effects of the prelude's operations that send to it.
    #[must_use]
    pub fn effects(self) -> Vec<&'static str> {
        let capability = self.capability();
        let mut effects: Vec<&'static str> = crate::prelude::SINKS
            .iter()
            .filter(|(of, _)| *of == capability)
            .filter_map(|(of, operation)| {
                crate::prelude::capability(of)?
                    .operations
                    .iter()
                    .find(|op| op.name == *operation)
                    .map(|op| op.effect)
            })
            .collect();
        effects.sort_unstable();
        effects.dedup();
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_reads_as_a_flag_writes_it_and_writes_back_the_same() {
        for (text, place) in [
            ("fs:out/reports", Place::Fs("out/reports".into())),
            ("net:API.GitHub.com", Place::Net("api.github.com".into())),
            (
                "model:anthropic/claude-opus-5-5",
                Place::Model("anthropic/claude-opus-5-5".into()),
            ),
            ("env:TOKEN", Place::Env("TOKEN".into())),
        ] {
            let read = Place::parse(text).unwrap();
            assert_eq!(read, place);
            assert_eq!(Place::parse(&read.written()).unwrap(), place);
        }
        // A Windows path keeps its drive: only the first `:` ends the kind.
        assert_eq!(
            Place::parse("fs:C:\\srv\\out").unwrap(),
            Place::Fs("C:\\srv\\out".into())
        );
        for (bad, says) in [
            ("out", "is not a place"),
            ("net:https://x.com/y", "is not a host"),
            ("model:claude", "is not a model"),
            ("disk:out", "is not a kind of place"),
            ("fs:", "names no fs"),
        ] {
            let why = Place::parse(bad).unwrap_err();
            assert!(why.contains(says), "{bad}: {why}");
        }
    }

    #[test]
    fn every_kind_of_sink_is_a_capability_with_an_operation_that_sends() {
        for sink in Sink::ALL {
            assert_eq!(Sink::named(sink.word()), Some(sink));
            assert!(crate::prelude::capability(sink.capability()).is_some());
            assert!(!sink.effects().is_empty(), "{sink:?} sends by no effect");
        }
        assert_eq!(Sink::Fs.effects(), ["io.fs.write"]);
        assert_eq!(Sink::Net.effects(), ["io.net"]);
        assert_eq!(Sink::Model.effects(), ["io.model"]);
        assert_eq!(Sink::named("Model"), None);
        assert_eq!(Place::Env("TOKEN".into()).sink(), None);
        assert_eq!(Place::Net("a.b".into()).sink(), Some(Sink::Net));
        // Every capability the prelude lists a sink for is a kind of sink here.
        for (capability, _) in crate::prelude::SINKS {
            assert!(
                Sink::ALL
                    .iter()
                    .any(|sink| sink.capability() == *capability),
                "{capability} sends data out, and no kind of sink is it"
            );
        }
    }
}
