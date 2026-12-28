# Learning Rust from this code
A path through the launcher in 13 stops, from small to hard. Each stop is one file or a few functions, with the idea they show, why they are written
that way, and one exercise. It is for people who can program, but not in Rust yet. What the parts are for is in [ARCHITECTURE.md](ARCHITECTURE.md),
and [PLAN.md](PLAN.md) says what the program is.

"Book" at the end of a stop is a chapter of [The Rust Programming Language](https://doc.rust-lang.org/book/), which is free.

## Before you start
**Nothing to install.** `nix develop` in this folder opens a shell with the right compiler and libraries. All commands below start with
`nix develop -c`, which runs one command in that shell. Inside the shell, leave that part out.

**A place for the exercises:** a second checkout on a branch of its own, so that the real one stays as it is. `.worktrees/` is ignored by Git.
```sh
git worktree add -b learn .worktrees/learn && cd .worktrees/learn
```
`git add -A && git commit -m "stop 1"` keeps what you have done after a stop, on your own branch and only on this computer. `git diff` shows what is
new since then, and `git restore .` throws that away. When you are through with everything, go back to the first checkout and remove yours:
`git worktree remove --force .worktrees/learn && git branch -D learn`. Questions without an answer in a stop have one [at the end](#answers).

**Never call `cargo` directly, always `tools/build`**, with the same words behind it. All checkouts share one folder for what is compiled, and cargo
could take what another checkout has built for yours. The script lets one build run at a time, and compiles our own crates again when the last build
came from another checkout.
```sh
nix develop -c tools/build test -p launcher-core --lib turn::
```
- `-p` chooses the crate. A crate is one library or program, and each folder in `crates/` is one.
- `--lib` runs only the tests that stand in the source files, not those in the folder `tests/`.
- The last word is a filter: only tests with `turn::` in their path.

The first run of a crate compiles its libraries, which can take some minutes. After that it takes seconds. **`crates/ui` is different:** it compiles
GPUI the first time, which takes many minutes, and so does `tools/build` without any words. No exercise here needs that.

**To look things up:**
- `nix develop -c tools/build doc -p launcher-core --no-deps --document-private-items` makes web pages from the comments and types of one crate. It
  also warns about a few links in comments, which does no harm. The pages are in `target/doc/launcher_core/index.html` of the first checkout, so in
  `../../target/doc/` seen from `.worktrees/learn`.
- `nix develop -c rustc --explain E0382` explains an error by its number. Rust's messages are long, but they are worth reading to the end.
- rust-analyzer shows types and errors in your editor. It isn't part of the shell above. It calls cargo by itself, so set
  `rust-analyzer.cargo.targetDir` to `true`: then it uses a folder of its own. Its first start takes long.
- Without any tool: write `let x: () = something;`. The error says which type `something` really has.

**Small things that no stop explains:**

| You see | It means |
|---|---|
| `let x = 1;`, `let mut x = 1;` | A variable. Without `mut` it can't change |
| `fn f(a: u8) -> String` | A function that takes a `u8` (a number from 0 to 255) and returns a `String` |
| `x.len()`, `Vec::new()`, `launcher_core::NAME` | A method of a value. A function that belongs to a type. A name inside a crate or module |
| `println!(…)`, `vec![1, 2]` | The `!` says that it is a macro: it writes code before it is compiled |
| `impl Turn { … }` | The methods of the type `Turn` |
| `struct Place(Arc<Places>, For)` | A struct whose fields have no names. They are called `self.0` and `self.1` |
| `x.unwrap()` | "Give me the value. If there is none, crash (panic)." Fine in tests, and in the program only where it can't happen |
| `if let Some(x) = …`, `while let Some(x) = …` | Only if there is a value, or as long as there is one. It is called `x` then |
| `#[cfg(test)] mod tests { use super::*; … }` | A part that is only compiled for tests. The `use` line lets it see everything of the file around it |
| stack, heap | Two kinds of memory: that of a function that runs, gone at its end, and that for things that grow or live longer |
| `x.into()` | "Turn this into the type that is expected here", often a `&str` into a `String` |
| `Default::default()` | The usual starting value of the type that is expected here: 0, an empty list, `None` |
| `_` | Something that isn't needed, or in a `match` "everything else" |
| `//!`, `///` | Comments about the file, and about what comes next. `tools/build doc` makes web pages from them |

## 1. Bytes for the other side: `crates/wire/src/lib.rs`
Read `frame` and `Start`, and skip the part `pub mod pages`. This is what the launcher and the process of a plugin have in common.

```rust
pub fn frame(kind: u8, parts: &[&[u8]], max: usize) -> Result<Vec<u8>, String>
```
It joins several pieces of bytes and writes the length in front.
- `&[u8]` is a **slice**: a view of bytes that belong to somebody else, stored as an address and a length. `&[&[u8]]` is a view of a list of such
  views. The caller can hand over several pieces without joining them first.
- `Vec<u8>` is a list that owns its bytes. `Ok(out)` hands it to the caller. The bytes on the heap stay where they are, only the owner changes.
- The line with `sum` adds up the lengths of all pieces. How it works comes in stop 5.
- A last line without `;` is the value of the function. `return` is only needed to leave earlier.
- `#[derive(Serialize, Deserialize)]` above `Start` lets the library serde write the code that turns this struct into JSON and back.

**Why like this:** `len as u32` would silently cut off a number that is too large. Here it is fine, because `len` was compared with `max` before, and
both limits in this file are small enough.

**Exercise (15 min):** This crate has no tests. Write the first one, at the end of the file:
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_begins_with_its_length() {
        assert_eq!(frame(DONE, &[&[DONE_OK], b"hi"], 100).unwrap(), [/* fill in the bytes, worked out by hand */]);
    }
}
```
`nix develop -c tools/build test -p launcher-wire --lib` says `1 passed`, or shows both lists when you were wrong: first the length in four
bytes, the smallest first, then the letter `D`, the zero, and `hi`. Then add one for a message that is longer than `max`,
`assert!(frame(…).is_err())`, and one that fits exactly.

**Book:** "The Slice Type", "Defining and Instantiating Structs", "How to Write Tests"

## 2. What can go wrong: `crates/cli/src/main.rs`
Open `End`, `main`, `failed`, `check`, `ask` and `unless_gone`. This is the command `launcher`.

```rust
enum End {
    /// Say this and end with 1.
    Failed(String),
    /// Say this and end with 2.
    Usage(String),
}
```
- An **enum** is one of several cases, and each case can carry data. `match` looks at which one it is and takes the data out. It must cover all cases,
  or the program doesn't compile.
- There are no exceptions. A function that can fail returns `Result<T, E>`: `Ok(value)` or `Err(error)`. What may be missing is an `Option<T>`:
  `Some(value)` or `None`. There is no null.
- `connect()?` means: with an error, leave this function at once and return that error. Otherwise go on with the value. On the way out `?` also turns
  the error into the type that the function returns, if Rust knows how: that is why `.ok_or("not found")?` works in a function whose error is a
  `String`.
- `.map_err(failed)` turns one kind of error into another. `failed` is an ordinary function, handed over like a value.

**Why like this:** The two cases exist because they end with different exit codes. `unless_gone` isn't nice, though: it recognises "it isn't running"
by the beginning of the text. The type `Failure` in `crates/core/src/ipc.rs` has a case for it, and `failed` threw that away.

The line `use End::*;` lets the code say `Failed(…)` instead of `End::Failed(…)`.

**Exercise (30 min):** Repair that. Add a third case `NotRunning` to `End` and run `nix develop -c tools/build test -p launcher-cli`. The error E0004
leads you to `main`, which doesn't cover it. Print the same text there as before, with exit code 1. Then let `failed` return the new case, and let
`unless_gone` match it instead of the text. All 3 tests have to pass again. They use a stand-in for the window, in folders of their own. Notice where
the compiler did *not* lead you: `unless_gone` ends with `Err(e) => Err(e)`, which takes every case, also new ones.

**Book:** "Defining an Enum", "The `match` Control Flow Construct", "Recoverable Errors with `Result`"

## 3. Text that is owned, and text that is only looked at: `crates/core/src/parse.rs`
Open `first_word`, `words`, `closest` and the tests at the end. Leave `word` and `pipes` for later.

```rust
while let Some(w) = word(text, at)? {
    at = w.end;
    out.push(w.text);
}
```
- `String` owns its text and can grow. `&str` is a slice of a text that somebody else owns. `first_word` returns two `&str`: views into the line it
  was given, and nothing is copied. `words` has to return `String`s, because without the quotes and backslashes it is another text.
- `out.push(w.text)` **moves** the text: the list owns it now, and `w.text` can't be used any more. `at = w.end` copies, because a plain number is
  `Copy`. A small type of our own can be that too, such as `Number` in `crates/tools/src/number.rs`. One with a `String` in it can't: it has to be
  moved, or copied with `.clone()`, where you can see it.
- `closest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str>`: the **lifetime** `'a` says where the result comes from: from
  the known names, never from `name`. It changes nothing while the program runs. It only tells the compiler how long the result can be used.
  `first_word` needs none: with one reference in, the compiler assumes that the result comes from there.
- Places in a text are counted in bytes, and "é" has two. Cutting one in half is a panic, Rust's word for a crash, so the code gets its places from
  functions such as `find` and `char_indices`.

**Why like this:** Views are quick and need no memory, and a line is short-lived anyway. The test `random_text` puts 200,000 random lines through
`first_word`, `words` and `pipes`, which finds places that nobody thinks of.

**Exercise (15 min):** Break a borrow on purpose. Put this into the tests:
```rust
#[test]
fn who_owns_it() {
    let first;
    {
        let line = String::from("theme gruvbox");
        first = first_word(&line).0;
    }
    assert_eq!(first, "theme");
}
```
`nix develop -c tools/build test -p launcher-core --lib parse::` answers with E0597: `line` does not live long enough. The text is gone at the inner
`}`, and `first` would look at nothing. Repair it once by moving a line of code, and once with `.to_string()`. Then try
`words(&line).unwrap().remove(0)` in the broken version. It compiles. Why? At the end it says `4 passed`.

**Book:** "What is Ownership?", "References and Borrowing", "Storing UTF-8 Encoded Text with Strings"

## 4. A small state with a guard around it: `crates/core/src/turn.rs`
Read the whole file, then the list of modules at the top of `crates/core/src/lib.rs`. `Turn` decides whether a page may take the keyboard.

```rust
pub fn takes(&mut self, press: u64, now: Instant) -> bool {
    self.last.take_if(|(last, at)| *last == press && now.duration_since(*at) < SOON).is_some()
}
```
- `&mut self` means that the method may change the value. While it does, nobody else can even read it: the compiler sees to that. `&self` only reads
  (stop 9 has the exception).
- `take_if` asks a question about what is in the `Option`. If the answer is yes, it takes the value out and leaves `None`. So asking and using up are
  one step, and a press can't count twice.
- `|(last, at)| …` is a **closure**, a function without a name. It gets a reference to the pair, so `last` and `at` are references too, and `*` reads
  what they point to.
- Each file is a **module**, named in `lib.rs`. `mod turn;` is private, `pub mod item;` is open to other crates, and `pub(crate)` means this crate
  only. The fields of `Turn` have no `pub` at all, so only this file can change the count.

**Why like this:** `now` is an argument, although the function could look at the clock itself. So the tests can say `now + SOON` instead of waiting.

**Exercise (15 min):** Write `takes` in several lines, without `take_if`. Begin with `let Some((last, at)) = self.last else { return false };`: it
copies the pair out, or leaves the function when there is none. The pair stays in `self.last`, which is the difference to `take_if`. Then a variable
for the comparison, and an `if` that sets `self.last = None`. Then leave out that `None` on purpose.
`nix develop -c tools/build test -p launcher-core --lib turn::` first says `2 passed`. With the mistake, `once_in_time_and_with_nothing_typed_since`
fails and says "closed and opened again".

**Book:** "Methods", "Concise Control Flow with `if let` and `let...else`", "Control Scope and Privacy with Modules"

## 5. Loops without loops: `crates/core/src/matching.rs`
Open `fold`, `word_starts` and `Search::hit`, and then the first lines of `Index::find` in `crates/files/src/search.rs`.

```rust
text.chars().map(|c| to_lower_case(normalize(c))).collect()
```
- An **iterator** hands out one value after the other. `map`, `filter` and `enumerate` make a new iterator from one and do no work yet. It starts with
  `collect`, `any`, `fold`, or a `for` loop. `collect` makes what the type asks for, here a `Vec<char>`.
- `word_starts` goes through the letters with a loop, because it has to remember the one before. Both are good Rust. The better one is the one you can
  read.
- `Search::hit` counts `for i in 0..self.words.len()`, where you would expect `for word in &self.words`. That wouldn't compile: the loop would borrow
  `self.words` for reading, while `self.word(…)` borrows all of `self` for changing.

And one statement that is too dense:
```rust
let within =
    |name: &[u8]| finders.iter().enumerate().filter(|(_, f)| f.find(name).is_some()).fold(0u32, |all, (i, _)| all | 1 << i);
```
This `fold` is the iterator's method, not the function of that name above. It starts with 0 and combines it with each value in turn. This puts one bit
for each word that is in the name into a number, so that `find` can later ask with one comparison whether all words were there, in the name or in the
folders above it.

**Why like this:** The bits are for speed, because this runs for each of up to 200,000 names.

**Exercise (15 min):** Take that statement apart: a variable `all`, a `for` loop over `finders.iter().enumerate()`, an `if`, and `|=`.
`nix develop -c tools/build test -p launcher-files --lib search::` has to say `2 passed`, as before.

**Book:** "Closures", "Processing a Series of Items with Iterators", "Performance in Loops vs. Iterators"

## 6. One interface, many parts: `crates/core/src/provider.rs`
Open the trait `Provider` and read it down to `run`. Then `start` in `crates/assembly/src/lib.rs`, and in `crates/desktop/src/controls.rs` the trait
`Group`, `called` and `Controls`.

```rust
let mut providers: Vec<Arc<dyn Provider>> = vec![Arc::new(commands), Arc::new(launcher_tools::Tools::default()), apps.clone()];
```
- A **trait** is a list of functions that a type can have, like an interface. A function with a body is a default. So a provider only has to write
  `id`, and whatever else it needs.
- `dyn Provider` is "some type with this trait". Which one is only known while the program runs, so a list can hold different ones. That needs a
  pointer: `Box` has one owner, `Arc` counts several. `apps.clone()` copies only the pointer. The apps themselves are there once.
- `Send + Sync + 'static` behind the name are conditions: it may move to other threads, be used by several at once, and must not hold borrowed data.
- `called<'a, T>(all: &'a [T], name: impl Fn(&T) -> &str, text: &str)` is **generic**: it works for any `T`, and the caller brings a closure that says
  where the name is. The compiler makes a version for each type it is used with: sound devices, networks, VPNs. `dyn` is one version for all, looked
  up at each call.

**Why like this:** The engine knows only the trait, so apps, tools and plugins can be added without changing it. `Group` is the same idea once more,
smaller, because each provider costs a thread. The method `start` of the trait gets a `Weak` pointer to the engine: the engine owns the providers, and
if they owned the engine too, neither would ever be freed.

**Exercise (30 min):** Write a provider of your own. The new file `crates/core/tests/hello.rs` counts as another crate, so it sees only what is `pub`:
```rust
use launcher_core::{Call, CommandInfo, Engine, Output, Provider, store::Memory};
use std::sync::Arc;

struct Hello;
impl Provider for Hello {}

#[test]
fn says_hello() {
    let (engine, _events) = Engine::new(Default::default(), Arc::new(Memory::default()), vec![Arc::new(Hello)]);
    let id = engine.submit("hello Ada").unwrap();
    while engine.running().contains(&id) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(engine.log(None, 1)[0].text(), "Hello Ada");
}
```
`nix develop -c tools/build test -p launcher-core --test hello` first gives E0046: `id` is missing. With `id` it compiles, but the test fails with
"index out of bounds": nobody knows the command, and such a line isn't saved, because it could be a password meant for another window. So the log is
empty. Copy the first lines of `commands` and `run` from `provider.rs`, without the `_` in front of `call` and `out`. `commands` returns a `vec![…]`
with one `CommandInfo`. `run` calls `out.text(&format!("Hello {}", call.rest))` and ends with `Ok(())`. Then it says `1 passed`.

**Book:** "Defining Shared Behavior with Traits", "Using Trait Objects to Abstract over Shared Behavior", "Generic Data Types"

## 7. A type that keeps a promise: `Secret` in `crates/core/src/secrets.rs`
Read only the first 29 lines, to the end of `impl Drop`. A `Secret` is a key or a password.

```rust
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);
```
- A struct around one value costs nothing while the program runs, but for the compiler it is another type. Nobody can put a `Secret` where a text for
  the log is expected. And since the field has no `pub`, only this file gets at the `String`. All others have to call `reveal`, and one search for
  `.reveal()` finds every place where a secret is laid open.
- `derive` writes the code of a trait for this type, the usual way. For `Debug`, which `{:?}` uses in messages for programmers, the usual way would
  print the password. So that one is written by hand and prints `Secret(…)`.
- **`Drop`** is a trait with one function, which Rust calls at the end of a value's life. Here it overwrites the text in memory, with the library
  zeroize: the compiler could leave out a plain write that nobody reads again. More in stop 9.

**Why like this:** "Never write a password into a log" is a rule that somebody forgets one day. Here nobody has to remember it. What it can't do:
`reveal` returns a plain `&str`, and whoever copies that has a copy that nobody wipes.

**Exercise (15 min):** Add a test to the `mod tests` in this file: `format!("{:?}", Secret::new("hunter2".into()))` has to be `"Secret(…)"`.
`nix develop -c tools/build test -p launcher-core --lib secrets::` says `5 passed`. Then delete the `impl` of `Debug`, write `Debug` into the
`derive`, and read what your test says now. A second one fails too: `a_secret_stays_one` has guarded the same thing all along. Put it back, and try to
let `reveal` give the text away: `pub fn reveal(self) -> String { self.0 }`. E0509 says that a type with `Drop` can't be taken apart. The compiler
proposes `.clone()`. Why is that no good answer here?

**Book:** "Type Safety and Abstraction with the Newtype Pattern", "Adding Functionality with Derived Traits"

## 8. Waiting, but not for ever: `crates/desktop/src/program.rs`
Read the whole file. `run` starts a small program and waits for its output, with a time limit.

```rust
let (send, receive) = channel();
std::thread::spawn(move || {
```
- A **channel** has two ends: what one thread puts into `send` comes out of `receive` in another. The value moves over, so both never have it at once.
- `move` gives the closure everything it uses: `out`, `err` and `send` belong to the thread now. It could go on longer than `run`, so it can't borrow
  from it.
- `child.stdout.take().unwrap()` takes the pipe out of `child` and leaves `None`. So the thread has the pipe, and `run` keeps `child` to be able to
  end it.
- `let Ok([text, errors]) = … else { … }` takes the answer apart, or does something else and leaves.

**Why like this:** Reading from a pipe has no time limit, but `recv_timeout` has one. Nobody waits for the thread after a timeout: when the program
was ended and its pipes are closed, the thread finds the end and ends too. It then sends into a channel that nobody reads, which is only an ignored
error.

**Exercise (20 min):** First delete the word `move`, and read E0373. It comes three times: for `out`, `err` and `send`. Put it back, and write tests
at the end of the file, as in stop 1: `["echo", "hi"]` gives `Ok` with "hi" and a line break, a program that doesn't exist gives `Failed::Missing`,
and `["false"]` gives `Failed::Said` with "it gives no reason". `nix develop -c tools/build test -p launcher-desktop --lib program::` runs only yours.
Use `assert!(matches!(…))`. With `assert_eq!` the compiler tells you what `Failed` doesn't have: a way to compare it and to print it.

**Book:** "Using Threads to Run Code Simultaneously", "Transfer Data Between Threads with Message Passing"

## 9. Giving back by itself: `crates/plugins/src/places.rs`
Read down to the end of `impl Drop for Place`, without `want` and `give_way`. This limits how many plugin processes run at once.

```rust
let mut used = self.used.lock().unwrap();
let used = &mut used[what as usize];
(*used < what.places()).then(|| {
    *used += 1;
    Place(self.clone(), what)
})
```
- The numbers are *inside* the **`Mutex`**, so nobody can get at them without locking. `lock()` returns a guard, and the lock ends when the guard is
  gone: at the end of the function, or of the line if it has no name, as in `drop`. There is no unlock that somebody could forget. `lock()` gives an
  error if another thread panicked while it had the lock. With `.unwrap()` this one then panics too, instead of using what may be half changed.
- The second `used` hides the first one, but doesn't end it. The guard lives until the end of the function, so comparing and counting are one step for
  all others.
- `Arc` is a pointer that several threads can own together. `self: &Arc<Self>` is there because each `Place` keeps a share: `self.clone()` copies that
  pointer.
- **`Drop`** runs when a value goes away: at the end of a block, with an early `?`, and also when the function panics. A `Place` counts down there,
  and the `Secret` of stop 7 wipes itself. It doesn't run when the process is ended with `_exit`. `leave` in `crates/ui/src/main.rs` does that, so
  `Engine::end` cleans up by hand before.
- A **`Condvar`** is a bell that goes with a lock. `wait_timeout` lets go of the lock and sleeps until somebody rings or the time is over. Then it
  takes the lock again. It may also wake up for no reason, so whoever calls it looks again in a loop (in `host.rs`). `notify_all` in `drop` rings.

**Why like this:** Whoever has a `Place` can't forget to give it back. The closure in `then` matters: `then_some(Place(…))` would make a place even
when none is free and drop it at once. Its `drop` would then wait for the lock that this very function holds, for ever. Less nice: `what as usize`
makes a number out of the case, and nothing ties the 3 in `[usize; 3]` to the enum.

**Exercise (25 min):** There is no test here either. Write one: with `Arc::new(Places::default())`, take six places `For::User` into a `Vec`. The
seventh is `None` (`assert!(….is_none())`: a `Place` can't be compared with `==`), one `For::Search` is still free, and after `pop()` on the list
there is room again. `nix develop -c tools/build test -p launcher-plugins --lib places::` says `1 passed`. Then add `Preview` as the last case of
`For`. The compiler leads you to `places`: give it one place there. Take one in a second test, which takes nothing else, and see what the compiler
could *not* know: "index out of bounds: the len is 3 but the index is 3".

**Book:** "Shared-State Concurrency", "Running Code on Cleanup with the `Drop` Trait"

## 10. A reader that borrows: `crates/tools/src/calc.rs`
Open `sum` at the top, then `Parser` with `run`, `take`, `sum`, `value` and `deeper`. Skip `number` and `function`.

```rust
struct Parser<'a> {
    tokens: &'a [Token],
```
- A struct that holds a reference must say so with a lifetime. `Parser<'a>` can't be used longer than the list it reads.
- `self.tokens = rest` doesn't change the list. It only makes the view shorter: that is how the parser moves on. In `take`, `found as usize` is 0 or
  1, so the view is cut by nothing or by one. Short, but an `if` would be easier to read.
- `value` takes `first` out of the view and still uses it after `self.tokens` has changed. That works because `first` borrows from the *list*, not
  from the parser.
- `sum` calls `product`, that calls `signed`, and so on down to `value`, which calls `sum` for a bracket. The order of the calls is why `*` comes
  before `+`.

**Why like this:** The function `sum` outside owns the list. When the line isn't finished ("12 * 7 +"), it takes the last token off and tries again.
It can do that because the result has no reference to the list in it, so the parser's borrow is over by then. `deeper` stops after 60 brackets in each
other, because each needs room on the stack.

**Exercise (30 min):** Add `fn next(&self) -> Option<&Token> { self.tokens.first() }` to the `impl` of `Parser`. In `value`, use it instead of
`split_first`: get `first`, or return `Err(NotASum)`, and then write `self.tokens = &self.tokens[1..];`. Run
`nix develop -c tools/build test -p launcher-tools --lib calc::`. E0506 says that `self.tokens` is borrowed: without a name, the compiler ties the
result to `&self`. Now say what is true: `impl<'a> Parser<'a>` and `Option<&'a Token>`. It compiles, and says `4 passed`.

**Book:** "Validating References with Lifetimes"

## 11. Types that say what comes next: `crates/http/src/web.rs`
Open `Timed`, `Stream`, the end of `connect`, and `ask` down to the first `while` loop. This asks one question on the web, with a time limit for
everything together. `Result<Duration>` has only one type here, because it is the one of `std::io`: its error is always an `io::Error`.

```rust
let mut call = call.proceed();
```
- `Timed(TcpStream, Instant)` is a connection with an end. It has the traits `Read` and `Write` of the standard library, so whoever can work with a
  connection can work with it, also the library for encryption, which knows nothing about our limit. Before each read and write it allows only the
  time that is left.
- `trait Stream: Read + Write {}` has no function of its own. It is a name for "both", because `Box<dyn Read + Write>` isn't allowed. The line below
  it gives the trait to every type that has both. So `connect` can return an encrypted connection or, in tests, a plain one.
- `call` is a `Call<Prepare>` first. `proceed()` takes `self` and not `&self`: it **uses the old value up** and returns a `Call<SendRequest>`, another
  type with other functions. The new `call` hides the old one, which nobody could use any more anyway. So the compiler makes sure that no step of the
  conversation is left out. Whether a step is *finished* is still asked while the program runs, with `can_proceed`.
- After the loop, `proceed()` can lead to two different steps: a question with a body has to send that first. So it returns an enum, and a `match`
  goes on from there. You don't need the rest of the function.

**Why like this:** A limit for each single read isn't enough. A server that sends one byte every ten seconds would keep us for ever.

**Exercise (30 min):** Write `let mut sending = call.proceed();` instead of the line above, change nothing else, and run
`nix develop -c tools/build test -p launcher-http --lib web::`. The first run compiles much, SQLite too. E0599 comes three times: `call` is still in
the first step. That one has no `can_proceed` and no `write`, and its `proceed` can't fail, so there is no `Result` with a `map_err`. Now write
`sending` in the loop and in the `match` after it, and add the line `call.method();` before the loop. E0382 says that `call` was moved. Put it all
back, and write a test with a server that never says anything:
```rust
let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
let mut timed = Timed(tcp, Instant::now() + Duration::from_millis(50));
```
What does `timed.read(&mut [0; 8]).unwrap_err().kind()` say the first time, and what the second time? Compare both with `ErrorKind::Other` in an
`assert_eq!`: the message shows the true one as `left`. One comes from Linux, the other from the function `left`. With the right ones it says
`3 passed`.

**Book:** "Encoding States and Behavior as Types", "Using Supertraits"

## 12. Where the compiler can't help: `crates/worker/src/io.rs`
Read the whole file. It is the plugin process's end of the socket, with the C functions `read`, `write` and `_exit`.

```rust
match unsafe { libc::write(FD, data.as_ptr().cast(), data.len()) } {
    n if n > 0 => data = &data[n as usize..],
```
- C wants an address and a length. `as_ptr` gives a plain address without any promise, and `cast` changes the type it points to. The compiler can't
  know that `write` reads exactly that many bytes, and doesn't keep the address for later.
- **`unsafe`** doesn't switch the rules off. It allows a few more things, such as calling a C function, and says: here a human has checked it.
- `mut data: &[u8]` lets the *variable* change, not the bytes. After each call it points to the rest, because `write` may take less than all.

**Why like this:** The sandbox ends the process at any system call that isn't on a short list (`seccomp` in `sandbox.rs`), and here one sees exactly
which are made. That is a choice: the standard library can read and write too. The custom in Rust is a comment `// SAFETY:` above every `unsafe`,
which says why it is right. `sandbox.rs` beside it has many, and you can see there how they are written. This file has none, and it should.

**Exercise (20 min):** Write the three comments. A checker finds what is missing:
`nix develop -c tools/build clippy -p launcher-worker -- -W clippy::undocumented_unsafe_blocks`. The first run also compiles Lua, QuickJS and SQLite.
It warns about each block without a comment. There are three, all in `io.rs`, and no warning is left when you have written them. For `write` it could
be: "`data` is valid for `data.len()` bytes, and the call only reads them". What is different for `read`? These comments are worth keeping.

**Book:** "Unsafe Rust"

## 13. The window: `crates/ui/src/menu.rs`
Read the whole file, and the end of `main` in `crates/ui/src/main.rs`. **Only reading here:** compiling this crate takes long.

```rust
.on_click(cx.listener(move |this, _, window, cx| this.menu_do(i, window, cx)))
```
- A window is hard for the rules so far: a button has to change the panel later, but a closure that is kept can't hold a `&mut Panel`.
  `Arc<Mutex<Panel>>` would be one way. The library GPUI has another: **the app owns everything.**
- `cx.new(…)` in `main` gives the panel to the app and returns an `Entity<Panel>`: a handle, not the panel. `panel.read(cx)` lends it for reading, and
  `panel.update(cx, |panel, cx| …)` for changing. The context `cx` is the way to the app, and all of it happens on one thread, so there is no lock.
- `cx.listener` keeps a handle inside the closure. When the click comes, GPUI looks the panel up and hands it over as `this`, which stands for `self`.
- `cx.notify()` says that something has changed, so the window is drawn again. Forget it, and the data is right but the picture is old.
- `menu_do` begins with `self.menu.take()`. That closes the menu and makes its item ours, so that `self.activate(menu.item, …)` can have the item and
  all of `self`.

**Why like this:** It is how GPUI works, so `crates/ui` follows it. The price is that one rule is only checked while the program runs: to update a
panel inside its own update ends in a panic, "while it is already being updated", where Rust otherwise says no before.

**Exercise (15 min, without a compiler):** `menu_key` changes `menu.at`, but there is no `cx.notify()` in it. In `open_menu` and `on_mouse_move` there
is. Who says it for the keys? Think first about who calls it and what the returned `bool` is for, then look:
`grep -n -A3 "self.menu_key" crates/ui/src/panel/key.rs`.

**Book:** nothing about GPUI, but "`RefCell<T>` and the Interior Mutability Pattern" is about rules that are checked at run time, and "Futures and the
Async Syntax" helps with the `cx.spawn(async move |cx| …)` in `main`

## Where to go from here
- **A macro:** `builtin!` in `crates/shader/src/gallery.rs`. A macro writes code before it is compiled: this one makes a pair of name and text from
  each word in the list, and puts the shader files into the program. A function couldn't do that, because `include_str!` needs a fixed text.
- **Threads for real:** `crates/core/src/running.rs`, where a command writes, the window reads and somebody presses stop, all at once.
- **Large files last:** `core/engine.rs`, `apps/lib.rs`, `ui/panel.rs`. Go in with a question and follow only that. "What happens when I press Enter?"
  begins in `ui/panel/key.rs` and goes on in `core/engine/lines.rs`.

## Answers
- **Stop 1:** `4, 0, 0, 0, 68, 0, 104, 105`.
- **Stop 3:** `words` returns `String`s of its own. The one you take out borrows nothing from `line`, so `line` may go.
- **Stop 7:** `.clone()` makes a second text without a `Secret` around it. It can be printed, and nobody wipes it.
- **Stop 11:** first `WouldBlock`, which is how Linux says that the time for this read is over. Then `TimedOut`, because `left` finds no time any
  more.
- **Stop 12:** `read` writes into the memory. So the bytes must also be ours to change, and nobody else may look at them meanwhile. `&mut` promises
  both.
