//! What Reeve reads from GitHub (M28.9), against a GitHub on a loopback port that answers
//! a list a page at a time and fails on purpose: every page of a list is read, a GET that
//! went unanswered is made again, a list longer than Reeve reads is refused rather than
//! cut short, and an act GitHub could not answer is never made twice.

mod common;

use std::path::{Path, PathBuf};

use common::{
    github_with, issue, json_of, plan_by_hand, printed, reeve, workspace, Server, Trouble, AUTH,
    TRIAGE, TRIAGE_REQUEST,
};
use serde_json::{json, Value};

/// 250 open issues and pull requests, listed together as GitHub lists them: crashes in
/// #7 and #243, on the first page and the third, and a pull request about one in #150.
fn tracker() -> Vec<Value> {
    (1..=250)
        .map(|n| {
            let title = match n {
                7 | 243 => format!("Crash number {n}"),
                150 => "Fix the crash in fmt".to_string(),
                _ => format!("Item {n}"),
            };
            let mut item = issue(n, &title, "", &[], "2026-11-01T00:00:00Z");
            if n == 150 {
                item["pull_request"] = json!({"url": "https://api.github.com/pulls/150"});
            }
            item
        })
        .collect()
}

/// The GETs the stand-in was asked, each as its path and query.
fn gets(gh: &Server) -> Vec<String> {
    gh.seen()
        .iter()
        .filter(|seen| seen.method == "GET")
        .map(|seen| seen.path.clone())
        .collect()
}

/// A workspace whose GitHub gets `trouble` wrong, holding the triage plan.
fn triage(name: &str, trouble: Trouble) -> (Server, PathBuf) {
    let (gh, _) = github_with("t0k", tracker(), Vec::new(), trouble);
    let ws = workspace(name, &gh, &[]);
    let made = plan_by_hand(
        &ws,
        "triage",
        TRIAGE_REQUEST,
        TRIAGE,
        r#"{"labels": ["bug"], "writes": 10}"#,
    );
    assert!(made.status.success(), "{}", printed(&made).0);
    (gh, ws)
}

fn preview(ws: &Path) -> Value {
    let preview = json_of(&reeve(ws, &["preview", "triage", "--json"], &[AUTH]));
    assert_eq!(preview["preview"]["status"], "previewed", "{preview}");
    preview["preview"].clone()
}

fn acts(preview: &Value) -> Vec<String> {
    preview["acts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|act| format!("{} {}", act["act"], act["target"]))
        .collect()
}

/// What the plan returned, as the text in its `Ok` or `Err`.
fn returned(preview: &Value) -> (String, String) {
    let value = &preview["returned"];
    (
        value["name"].as_str().unwrap_or_default().to_string(),
        value["payload"][0]["value"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

const PAGE: &str = "/repos/satchmakua/Wyrd/issues?state=open&per_page=100&page=";

#[test]
fn a_list_is_read_to_its_last_page() {
    let (gh, ws) = triage("pages", Trouble::default());
    let previewed = preview(&ws);
    // Both crashes, the one on the third page too, and not the pull request.
    let acted = acts(&previewed);
    assert_eq!(acted.len(), 4, "{acted:?}");
    assert!(
        acted.iter().any(|a| a.contains("/issues/7/labels")),
        "{acted:?}"
    );
    assert!(
        acted.iter().any(|a| a.contains("/issues/243/labels")),
        "{acted:?}"
    );
    assert!(
        !acted.iter().any(|a| a.contains("/issues/150/")),
        "{acted:?}"
    );
    assert_eq!(returned(&previewed), ("Ok".into(), "labelled 2".into()));
    // One GET for each page of 100, and none after the third, which says none follows.
    assert_eq!(gets(&gh), [1, 2, 3].map(|page| format!("{PAGE}{page}")));
}

#[test]
fn a_get_that_went_unanswered_is_made_again_and_the_execution_follows_the_record() {
    let (gh, ws) = triage(
        "retried",
        Trouble {
            failing_gets: 2,
            ..Trouble::default()
        },
    );
    let previewed = preview(&ws);
    assert_eq!(acts(&previewed).len(), 4, "{previewed}");
    // The first page was asked three times: answered 502 twice, then answered.
    let asked = gets(&gh);
    assert_eq!(
        asked,
        [1, 1, 1, 2, 3].map(|page| format!("{PAGE}{page}")),
        "{asked:?}"
    );

    // Approved and executed: each act made once, and GitHub asked nothing more, since
    // the execution's reads, the 502s among them, are answered from the preview.
    let approved = reeve(&ws, &["approve", "triage", "--accept-flows"], &[]);
    assert!(approved.status.success(), "{}", printed(&approved).0);
    let done = json_of(&reeve(&ws, &["execute", "triage", "--json"], &[AUTH]));
    assert_eq!(done["execution"]["complete"], true, "{done}");
    assert_eq!(gh.acts().len(), 4, "{:?}", gh.acts());
    assert_eq!(gets(&gh).len(), 5);
}

#[test]
fn a_get_unanswered_three_times_is_an_error_the_preview_says() {
    // Two previews, three 502s for each.
    let (gh, ws) = triage(
        "unanswered",
        Trouble {
            failing_gets: 6,
            ..Trouble::default()
        },
    );
    let previewed = preview(&ws);
    assert!(acts(&previewed).is_empty(), "{previewed}");
    let (kind, why) = returned(&previewed);
    assert_eq!(kind, "Err", "{previewed}");
    assert!(why.starts_with("GitHub answered 502"), "{why}");
    assert_eq!(gets(&gh).len(), 3, "made three times, and no more");

    // As text, the preview says the plan failed, not only that it would change nothing.
    let (text, code) = printed(&reeve(&ws, &["preview", "triage"], &[AUTH]));
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("it would change nothing"), "{text}");
    assert!(
        text.contains("\nthe plan returned an error: GitHub answered 502"),
        "{text}"
    );
}

#[test]
fn a_list_longer_than_reeve_reads_is_refused_not_cut_short() {
    let (gh, ws) = triage(
        "endless",
        Trouble {
            endless: true,
            ..Trouble::default()
        },
    );
    let previewed = preview(&ws);
    assert!(acts(&previewed).is_empty(), "{previewed}");
    let (kind, why) = returned(&previewed);
    assert_eq!(kind, "Err", "{previewed}");
    assert!(
        why.starts_with("GitHub lists more than 10000 at ")
            && why.ends_with(
                "/repos/satchmakua/Wyrd/issues?state=open, and Reeve reads at most 10000"
            ),
        "{why}"
    );
    assert_eq!(
        gets(&gh).len(),
        100,
        "the most pages Reeve reads, and no more"
    );
}

#[test]
fn an_act_github_could_not_answer_is_not_made_again() {
    let (gh, ws) = triage(
        "act",
        Trouble {
            failing_acts: 1,
            ..Trouble::default()
        },
    );
    assert_eq!(acts(&preview(&ws)).len(), 4);
    let approved = reeve(&ws, &["approve", "triage", "--accept-flows"], &[]);
    assert!(approved.status.success(), "{}", printed(&approved).0);
    let out = reeve(&ws, &["execute", "triage", "--json"], &[AUTH]);
    let done = json_of(&out);
    // The first act was answered 502. It was made once; the plan saw the error and
    // stopped, so the rest were never made.
    assert_eq!(
        gh.acts(),
        ["POST /repos/satchmakua/Wyrd/issues/7/labels"],
        "{done}"
    );
    assert_ne!(done["execution"]["complete"], true, "{done}");
}
