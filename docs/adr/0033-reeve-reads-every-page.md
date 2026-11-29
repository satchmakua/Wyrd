# 33. Reeve reads every page, and makes a GET again

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

Reeve's tool library ([ADR-0015](0015-reeve.md)) answered a list, of issues or of
merged pull requests, with one request for the first 100 entries, and nothing was ever
made again. On a repository with more than 100 open issues, a plan saw the first 100
and nothing told it, or the person reading its preview, that the rest were missing. A
GET that GitHub could not answer for a moment, with a 502, ended the plan, and the
preview of a plan that ended with an error said only that it would change nothing.

## Decision

**A list is read to its last page, up to 100 pages of 100. A GET that went unanswered
is made again, twice at most, and no act ever is. A preview says what the plan
returned, and when it was an error, says so.**

- **Pages.** `every_page` asks for each page in turn, `per_page=100&page=N`, until
  GitHub's `link` header no longer names a next page. The URL of every page is built in
  the library, as every other URL is; the link GitHub sends is read only for whether
  `rel="next"` is in it, so an answer cannot point the library anywhere.
- **A limit, refused rather than cut short.** At most 100 pages, 10,000 entries, are
  read. A list longer than that is an error that names the limit, so a plan never
  works from part of a list as if it were the whole.
- **A GET made again.** `fetch` makes a GET again when it never reached GitHub, or
  GitHub answered 502, 503, or 504, up to three tries in all. It tries again at once,
  with no wait: a wait would put `clock` in the library's row, and so in every plan's
  warrant, for a case a moment's delay does not change much. A rate limit (403 or 429)
  is not waited out; GitHub's answer is the plan's error.
- **No act is made twice.** A POST, PATCH, or DELETE goes out once, whatever the
  answer. Making an act again could open a second issue or post a second comment, and
  an execution makes exactly what its preview listed.
- **What a plan returned.** The preview's report carries the plan's returned value
  (`returned` in `reeve.preview.v0`, a field added, so the schema keeps its version).
  When it is an error, the preview's text ends `the plan returned an error: …`.
- **Executions follow the record.** A preview's GETs, the ones answered 502 among them,
  are its record, and an execution answers every read from it. A retried GET in the
  preview is retried the same way in the execution, and GitHub is asked nothing.
- **A plan keeps the library it was made with.** A routine, the library with the plan,
  is written when the plan is made, and its approval binds that code. A plan made
  before this change reads one page until it is planned again, and approved again.

## Alternatives considered

- **Follow the URL in GitHub's `link` header.** It is what GitHub's documentation
  suggests, but it takes a URL from an answer. The broker would still refuse another
  host, but the library's rule is that it builds every URL itself, and `page=N` is a
  documented parameter.
- **No limit.** A run's step budget would bound it in the end, after thousands of
  requests. A stated limit, met with an error, is cheaper and says what happened.
- **Wait between tries** (`clock.sleep` with a backoff). It would make a retry likelier
  to succeed, at the cost of an effect every warrant would show. If retries at once
  turn out not to help on the live API, this is the decision to revisit.

## Consequences

- A plan sees every open issue of a repository with up to 10,000 of them, and a
  repository with more is refused with a message that says why.
- A 502 on a read no longer ends a plan unless it happens three times in a row, and an
  act is never repeated.
- A preview that ended with an error says so, in its text and its JSON.
- **What it is not.**
  - No waiting: a rate limit, or an outage longer than three quick tries, is still the
    plan's error.
  - No retry for an act, even one GitHub never received.
  - The live repository has fewer than 100 issues, so paging has run only against a
    stand-in that answers as GitHub's documentation describes.
