# Wyrd in one page

A module starts with `module name`. Statements end at the end of a line; there are no
semicolons. `//` starts a comment.

**Functions.** `fn name(a: Int, b: Str) -> Int { body }`. The last expression of a
block is its value; `return value` leaves early. A function that is declared but not
written yet is a hole: `fn name(a: Int) -> Int = ???`. So is `???` in a body, such as
the arm a repair adds for a case a `match` lacks: `Shape.Square(_) -> ???`.

**Bindings.** `let x = 1` cannot be reassigned; `var x = 1` can: `x = 2`, `x += 1`,
`x -= 1`. Either may state its type: `var best: Point = first`. Values are copied on assignment, so a function never changes its caller's
variables.

**Control flow.** `if c { a } else { b }` is an expression. `while c { … }`,
`for x in xs { … }`, `break`, `continue`. `range(n)` counts from 0 to n − 1, and
`range(a, b)` from a to b − 1: `for i in range(1, n + 1) { … }`.
`match v { Some(x) -> a, None -> b, }` — arms use `->` and are separated by commas.
A `match` covers every case of what it matches, or ends with a catch-all: `_ -> c`.

**Values.** `Int`, `Float`, `Bool`, `Str`, `List` (`[1, 2]`), `Map`
(`Map.new()`, `Map.from([["k", 1]])`), `Option` (`Some(x)`, `None`), `Result` (`Ok(x)`,
`Err(why)`). `a ++ b` joins text, and renders any value on either side as text.
`json.parse(text)` reads JSON, and `json.stringify(value)` writes it.
Function literals: `fn(x) { x * 2 }`.

**Records and enums.**
`struct Point { x: Int, y: Int }`, made as `Point { x: 1, y: 2 }`, read as `p.x`.
`enum Shape { Circle(Int), Square(Int) }`, made as `Shape.Circle(2)`, matched as
`Shape.Circle(r) -> …`.

**Errors.** `expr?` returns early with the `Err` (or `None`) and otherwise gives the
value inside.

**Methods.** Any value: `to_str`. Text: `len`, `is_empty`, `split`, `trim`, `lines`,
`words`, `contains`, `starts_with`, `ends_with`, `find`, `slice`, `upper`, `lower`,
`replace`, `to_int`, `to_float`. Lists: `len`, `is_empty`, `get`, `first`, `last`,
`index_of`, `skip`, `take`, `map`, `filter`, `sorted`, `sorted_by`, `reversed`, `join`,
`contains`, `sum`, `min`, `max`, and, on a `var`, `push`, `pop`, `set`, `remove`. Maps:
`len`, `is_empty`, `get`, `get_or`, `contains`, `keys`, `values`, `entries`, and, on a
`var`, `set`, `remove`. Option and Result: `unwrap`, `unwrap_or`, `is_some`, `is_none`,
`is_ok`, `is_err`. Numbers: `abs`, `min`, `max`, `to_float`, and, on a `Float`, `floor`,
`ceil`, `round`, `sqrt`.

**Effects.** A function that prints (`io.print(text)`), draws randomness
(`random.next_int(n)`, 0 to n − 1), or reads the clock (`clock.now()`) says so in its
signature — `fn f() -> Int uses { io.print, random } { … }` — and so does every
function that calls it.

**Handlers.** `handle body() { random.next_int(n) -> resume(4) }` runs `body()` with
each `random.next_int` answered by the arm, which resumes the computation once.

**Capabilities.** Authority is a value passed in, never a global: a function that reads
files takes `fs: Fs` and declares `uses { io.fs.read }`; one that makes requests takes
`net: Net` and declares `uses { io.net }`. A module can declare its own:
`capability Weather { fn temperature(self, site: Str) -> Int uses { io.net } }`, used
as `weather.temperature("PDX")`, and a handler can answer its operations:
`Weather.temperature(site) -> resume(5)`.
