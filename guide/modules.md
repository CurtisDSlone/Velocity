# Module boundaries

A design often says something like "only the mailer talks to the mail crate" or "the parser knows
nothing about the screen". In Rust that is a habit: any file may write `use crate::anything`, and
the line looks harmless in a review. With `[[modules]]` in `Velocity.toml` you write the habit
down, and `cargo velocity check` fails on the line that breaks it.

After this page you can turn it on for a project, and read what it says.

![A table of which module may name which, with one place where the code names a module the table does not allow](art/modules-matrix.svg)
*The project from the [examples](../skills/velocity/examples/src/main.rs). The tests all pass.
The check fails, because the mailer now knows about the notes.*

## Turn it on

`cargo velocity modules` prints the entries that describe the code as it stands today:

```sh
cargo velocity modules
```

```text
[[modules]]
name = "composition"
uses = ["mailer", "notes", "task"]

[[modules]]
name = "crate"
uses = ["composition", "mailer", "notes", "task"]

[[modules]]
name = "mailer"

[[modules]]
name = "notes"

[[modules]]
name = "task"
uses = ["notes"]
```

Read it before you keep it: this is what the modules depend on now, whatever the design says. Add
it to the end of `Velocity.toml`. Where a list holds a name that should not be there, take the name
out and change the code.

| Key | Means |
|---|---|
| `name` | a module: a file or a directory directly under `src/`. All of a directory is one module. `crate` is the root, `main.rs` or `lib.rs`. `*` is what every module may name |
| `uses` | other modules of this crate it may name |
| `crates` | crates from `Cargo.toml` it may name, written as in Rust: `serde_json` |

Without any entry nothing is checked. With one, every module needs its own. `std`, `core`,
`alloc` and `velocity` need no listing. Code under `#[cfg(test)]` is not held to the lists, so a
test may use what it likes.

To say that only one module may talk to a crate, list the crate there and nowhere else:

```toml
[[modules]]
name = "mailer"
crates = ["serde_json"]
```

## What a violation looks like

Someone wants the name of a transition in the mailer and writes `use crate::notes::SAVE;`:

```text
verification=failed review=clear
ran=1 reused=0 failed=0
next: repair
...
next: a module names something [[modules]] in Velocity.toml does not list for it: velocity-skill-examples/src/mailer.rs:3 mailer names the module notes, which its `uses` does not list. Use what the module already may, or move the code to a module that may name it. Adding to a module's list changes the design: do it only when asked, and say so
```

`failed=0`: no test broke. The behavior is the same, and the design is not.

| In `check --json`, under `modules` | Holds | Fails the check |
|---|---|---|
| `violations` | a module names something its entry does not list, with file and line | yes |
| `undeclared` | a module has no entry, as a new file has | yes |
| `unknown` | an entry, or a name in one, that matches nothing | yes |
| `unused` | something allowed that nothing uses | no |

## What it is worth

- **You can read less.** When `mailer` names nothing but `velocity`, it cannot call
  into the rest of the program. Other modules may use it, and the table says which. You know that
  without opening the files.
- **A new dependency is a line in a file about design.** It shows in the diff of `Velocity.toml`,
  in words, beside the code that wanted it.
- **An agent has a limit it can see.** It often finds the short way: take the constant from the
  module next door. The check names the line and two ways to do it properly.

> **Agent:** Adding a name to a list is a change of design. Do it when you were asked to, and say
> that you did.

## What it does not do

- **It does not stop anyone from editing a file.** It says what the code in a module may name, not
  who may change it or which files a task may touch.
- **It does not make a check run fewer tests.** Which tests run follows from the files the test
  binary was built from: see [Checking](checking.md). An edit to one module runs the test group of
  its package, with or without entries.
- **It does not look everywhere.** Files under `src/bin/` are programs of their own, and files that
  are only test code are not modules. Neither is held to the lists.
- **It reads text.** It sees `use` lines, paths in code and attributes, and `name::` inside the
  arguments of a macro. It does not see a name that arrives through a glob import from another
  module, or one that another crate's macro writes out.
- **It is not about the outside world.** A module may name `std::fs`. What may reach files, the
  network or the clock is the business of [ports](pieces.md) and of
  [the check](checking.md).

*More: [check.md](../docs/check.md#module-dependencies), the page for people who change Velocity itself.*
