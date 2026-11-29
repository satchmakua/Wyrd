'use strict';
// The programs the client's tests open, what the server makes of them, and a wait.

/** A program with a `let mut`, which Wyrd writes `var`. */
const MUTABLE = 'module m\nfn f() -> Int {\n    let mut total = 0\n    total\n}\n';

/** A program out of canonical form, with comments to keep. */
const MESSY = 'module m\n// Why.\nfn f() -> Int {   let x = 1 // the start\n    x }\n';

/** `MESSY` in canonical form, its comments where they were. */
const FORMATTED = 'module m\n\n// Why.\nfn f() -> Int {\n    let x = 1 // the start\n    x\n}\n';

/** Functions that say what they perform: one inferred to print, one inferred pure. */
const PERFORMING = [
  'module m',
  'struct Point { x: Int, y: Int }',
  'fn greet(name: Str) {',
  '    io.print("hello, " ++ name)',
  '}',
  'fn twice(n: Int) -> Int = n * 2',
  'fn main() uses { io.print } {',
  '    greet("you")',
  '    io.print(twice(2).to_str())',
  '}',
  '',
].join('\n');

/** The hover over `greet` where `main` calls it (line 7, from 0). */
const GREET = '```wyrd\nfn greet(name: Str)\n```\n\nperforms `io.print` (inferred)';

/** Wait until `ready()` holds, for at most `ms`. */
async function until(ready, what, ms = 10000) {
  const deadline = Date.now() + ms;
  while (!ready()) {
    if (Date.now() > deadline) throw new Error(`no ${what} within ${ms} ms`);
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
}

module.exports = { MUTABLE, MESSY, FORMATTED, PERFORMING, GREET, until };
