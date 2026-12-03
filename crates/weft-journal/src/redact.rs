//! A journal fit to publish: the same run with named response headers left out of
//! every recorded response, its chain linked again, and its header saying where it came
//! from (ADR-0005, amended).
//!
//! A recorded response keeps everything the server sent, and some servers send
//! identifiers of the account that made the request. Replay never compares a response
//! — it answers with one — so a copy without those headers replays exactly as the
//! recording does, unless the program read one of them. It is a different journal,
//! with a different head, and it says so: its header names the head of the recording
//! it came from and the headers it left out, so it is never taken for the recording.

use std::io::{self, Write};

use serde_json::Value;

use crate::chain::{Journal, Writer};
use crate::encode::{event_blobs, is_act};
use crate::seal::is_keyed;
use crate::{Intent, Record, Redaction};

/// What a redaction wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redacted {
    /// The new journal's head.
    pub head: String,
    /// The head of the recording it came from.
    pub from_head: String,
    /// The response headers left out, lower-cased and sorted.
    pub dropped: Vec<String>,
    /// How many recorded responses lost at least one header.
    pub responses: usize,
    /// How many header lines were left out in all.
    pub headers: usize,
    /// How many recorded responses were left as they were because their headers are
    /// sealed (M35): what is sealed stays sealed, and is not read to be rewritten.
    pub sealed: usize,
}

/// Write `journal` to `out`, leaving each response header named in `drop` (in any
/// case) out of every recorded HTTP response. Every other record is written as it was
/// read, and every link is computed again. A journal that was itself redacted goes on
/// naming the recording it came from, and its list of left-out headers grows.
///
/// # Errors
///
/// Returns the error from writing `out`, or from a recorded response whose headers are
/// not the list of name–value pairs the recorder writes.
pub fn redact<W: Write>(journal: &Journal, drop: &[String], out: W) -> io::Result<Redacted> {
    let earlier = journal.header.redacted.as_ref();
    let mut dropped: Vec<String> = drop
        .iter()
        .map(|name| name.trim().to_ascii_lowercase())
        .chain(
            earlier
                .into_iter()
                .flat_map(|r| r.dropped_response_headers.clone()),
        )
        .collect();
    dropped.sort();
    dropped.dedup();
    let from_head = earlier.map_or_else(|| journal.head.clone(), |r| r.from_head.clone());

    let mut writer = Writer::new(out)?;
    let mut header = journal.header.clone();
    let mut refers = vec![header.program.source.clone()];
    refers.extend(header.env.iter().filter_map(|var| var.value.clone()));
    copy_blobs(&mut writer, journal, &refers)?;
    header.redacted = Some(Redaction {
        from_head: from_head.clone(),
        dropped_response_headers: dropped.clone(),
    });
    writer.write(&Record::Run(Box::new(header)))?;
    // A journal that seals payloads names its key before the first of them (M35). The
    // copy is sealed under the same key: it holds the same sealed payloads, as they were.
    if let Some(id) = &journal.key {
        writer.key(id)?;
    }

    let (mut responses, mut headers, mut sealed) = (0, 0, 0);
    // A durable journal keeps its intents and resumptions where they were (M22).
    let resumed_at = |at: usize| journal.resumptions.iter().filter(move |r| r.at_event == at);
    for event in &journal.events {
        for resumed in resumed_at(event.index) {
            writer.write(&Record::Resumed(resumed.clone()))?;
        }
        let mut event = event.clone();
        if journal.header.durable && is_act(&event) {
            writer.write(&Record::Intent(Intent {
                index: event.index,
                op: event.op.clone(),
                args: event.args.clone(),
            }))?;
        }
        match without_headers(&mut writer, journal, &mut event, &dropped)? {
            Left::Out(left_out) => {
                responses += 1;
                headers += left_out;
            }
            Left::Sealed => sealed += 1,
            Left::Whole => {}
        }
        copy_blobs(&mut writer, journal, &event_blobs(&event))?;
        writer.write(&Record::Event(event))?;
    }
    for resumed in resumed_at(journal.events.len()) {
        writer.write(&Record::Resumed(resumed.clone()))?;
    }
    if let Some(intent) = &journal.in_doubt {
        writer.write(&Record::Intent(intent.clone()))?;
    }
    if let Some(end) = &journal.end {
        // What the run returned is a payload too, where the journal names a key.
        let returned = end.value.as_ref().and_then(Value::as_str);
        let returned = returned.filter(|name| journal.key.is_some() && is_keyed(name));
        let mut refers = vec![end.output.clone()];
        refers.extend(returned.map(str::to_string));
        copy_blobs(&mut writer, journal, &refers)?;
        writer.write(&Record::End(end.clone()))?;
    }
    // A journal whose key was destroyed says so in its copy too.
    if let Some(tombstone) = &journal.tombstone {
        writer.write(&Record::Tombstone(tombstone.clone()))?;
    }
    writer.flush()?;
    Ok(Redacted {
        head: writer.head(),
        from_head,
        dropped,
        responses,
        headers,
        sealed,
    })
}

/// What became of a recorded response's headers.
enum Left {
    /// This many header lines were left out.
    Out(usize),
    /// The headers are sealed, and were left as they were.
    Sealed,
    /// There was no response, or none of its headers was one to leave out.
    Whole,
}

/// Leave the `dropped` headers out of `event`'s recorded response, if it has one that
/// carries any: the kept headers are written as a new blob and the event refers to it.
/// A response whose headers are sealed is left as it was, with or without its key: the
/// headers of an answer that carries a label are never written out in the clear (M35).
fn without_headers<W: Write>(
    writer: &mut Writer<W>,
    journal: &Journal,
    event: &mut crate::Event,
    dropped: &[String],
) -> io::Result<Left> {
    if event.op != "http" {
        return Ok(Left::Whole);
    }
    let index = event.index;
    let Some(ok) = event.result.get_mut("ok").and_then(Value::as_object_mut) else {
        return Ok(Left::Whole); // no response arrived: nothing was sent to leave out
    };
    let Some(hash) = ok
        .get("headers")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Ok(Left::Whole);
    };
    if is_keyed(&hash) {
        return Ok(Left::Sealed);
    }
    let text = journal.text(&hash).ok_or_else(|| {
        io::Error::other(format!(
            "event {index} refers to a blob the journal does not hold"
        ))
    })?;
    let all: Vec<(String, String)> = serde_json::from_str(text).map_err(|e| {
        io::Error::other(format!(
            "event {index}: the response headers are not a list of pairs: {e}"
        ))
    })?;
    let kept: Vec<(String, String)> = all
        .iter()
        .filter(|(name, _)| !dropped.contains(&name.to_ascii_lowercase()))
        .cloned()
        .collect();
    if kept.len() == all.len() {
        return Ok(Left::Whole);
    }
    let text = serde_json::to_string(&kept).map_err(io::Error::other)?;
    let hash = writer.blob(&text, false)?;
    ok.insert("headers".to_string(), Value::String(hash));
    Ok(Left::Out(all.len() - kept.len()))
}

/// Write each payload `hashes` names that the journal holds, once, as it was: a blob as
/// a blob, and a sealed payload sealed, whether or not the journal was opened.
fn copy_blobs<W: Write>(
    writer: &mut Writer<W>,
    journal: &Journal,
    hashes: &[String],
) -> io::Result<()> {
    for hash in hashes {
        if let Some(blob) = journal.blobs.get(hash) {
            writer.blob(&blob.text, blob.secret)?;
        } else if let Some(sealed) = journal.sealed.get(hash) {
            writer.copy_sealed(sealed)?;
        }
    }
    Ok(())
}
