# Install and create a project

After this page you have the `cargo velocity` command and a small project that builds, passes its
tests and passes its first check.

## What you need

- **Rust 1.92 or later,** with `rustfmt` and `clippy`. `rustc --version` says which you have.
  Both come with a default `rustup` install; `rustup component add rustfmt clippy` adds them to
  one that lacks them.
- **Nothing else.** There is no server, no account and no second build system. Velocity runs
  `cargo` and keeps what it learns in a directory of your project.

`cargo-deny` is optional. It adds the licence and vulnerability part of the
[security gate](release.md).

## Install the command

Velocity is installed from its repository on GitHub. It is not on crates.io. On Linux x86_64:

```sh
curl -fsSL https://github.com/CurtisDSlone/Velocity/releases/latest/download/install.sh | sh
```

The script downloads the program of the latest release, checks it against its checksum, and puts
`cargo-velocity` in cargo's `bin` directory, which makes `cargo velocity` work anywhere. It needs glibc
2.28 or later (Debian 10, Ubuntu 20.04, RHEL 8 and newer have it) and no root. `cargo velocity --version`
says which version you have, and `cargo velocity` alone lists every command.

There are two other ways, with the same result:

- **Build it yourself,** on any processor Rust runs on:

  ```sh
  cargo install --locked --git https://github.com/CurtisDSlone/Velocity --tag v0.2.0 cargo-velocity
  ```

- **Download it yourself.** The [releases page](https://github.com/CurtisDSlone/Velocity/releases) has the
  archive and its checksum:

  ```sh
  sha256sum -c cargo-velocity-v0.2.0-x86_64-linux.tar.gz.sha256
  tar -xzf cargo-velocity-v0.2.0-x86_64-linux.tar.gz
  cp cargo-velocity-v0.2.0-x86_64-linux/cargo-velocity ~/.cargo/bin/
  ```

## Create a project

```sh
cargo velocity new notices
cd notices
cargo fmt
```

```text
created ./notices/Cargo.toml
created ./notices/build.rs
created ./notices/clippy.toml
...
next: cd ./notices
next: cargo fmt (names change line lengths, so generated files may need it)
next: cargo velocity check
```

`new` writes files and does nothing else. The project depends on the `velocity` crate from the same
repository, at the tag of the command you installed, so the two agree. Cargo fetches it at the first
build.

> **Note:** To use a checkout of Velocity instead, name the crate in it:
> `cargo velocity new notices --velocity=<checkout>/crates/velocity`. To install the command from
> one, run `cargo install --locked --path crates/cargo-velocity` there.

Names are lower-case letters, digits, `_` and `-`. If the directory exists, nothing is written.

## What `new` made

![The files of a new project in four groups, with lines to who reads each: cargo, the check, you, a coding agent](art/project-map.svg)
*Four groups of files, four readers. The policies go to two of them: the check applies what you review.*

| File | What it holds | You will |
|---|---|---|
| `src/main.rs` | the program. It builds a monitor and makes one call | rewrite it |
| `src/composition.rs` | the **composition**: each component, and what its ports are connected to | add a line for each component |
| `src/greeter.rs` | a sample component, `Greeter`: a port, a fake, one transition, two tests | read it, then delete it |
| `velocity/policies/` | one **policy** for each transition. Every `.yaml` file here counts | review it whenever it changes |
| `Velocity.toml` | what the check runs: groups of tests, and commands such as clippy | add to it rarely |
| `clippy.toml` | functions your code may not call outside a binding, such as `std::fs::write` | add the crates that reach outside |
| `deny.toml` | the licences your dependencies may have, for the [security gate](release.md) | read it, and change it to what you may distribute |
| `build.rs` | one line, so that a changed policy rebuilds the program | leave it |
| `Cargo.toml` | an ordinary manifest with one dependency | use `cargo add` as always |
| `AGENTS.md`, `CLAUDE.md` | where a coding agent should look for what | add your project's own notes |
| `.claude/skills/velocity/` | the [skill](with-an-agent.md): how to work in this kind of project | leave it |
| `README.md`, `.gitignore` | a page about the project; `target/` and `.velocity-store/` ignored | edit as you like |

Try the program. It greets with a fake, so nothing leaves it:

```sh
cargo run -q
```

```text
fake:world
```

## Run the first check

```sh
cargo velocity check
```

The first one builds the tests too, which takes some seconds (5 on one laptop), and ends like
this:

```text
running 3 tests
test composition::velocity_composition ... ok
test greeter::tests::greeting_send_runs_through_the_monitor ... ok
test greeter::tests::greeting_send_is_refused_once_its_budget_is_spent ... ok
...
check lint: passed
Greeter needs greeting.out
verification=passed review=available
ran=1 reused=0 failed=0
next: continue
next: Review new behavior with `cargo velocity show .velocity-store notices`. No approval is needed to continue development.
```

| Line | Says |
|---|---|
| `check lint: passed` | clippy found nothing. `lint` is an entry in `Velocity.toml` |
| `verification=passed` | the tests and the other commands passed, and no rule was broken |
| `review=available` | there is behavior here that was not there before |
| `ran=1 reused=0` | one group of tests ran; none could be skipped |
| `next: continue` | nothing to repair. `next` always says what to do |

It also made `.velocity-store/`, where results and records are kept. Leave it alone: `git`
ignores it and nothing in it is meant to be edited.

Run it again. Nothing has changed, so there is nothing to do, and it says so:

```text
...
check lint: reused
Greeter needs greeting.out
verification=passed review=clear
ran=0 reused=1 failed=0
next: continue
...
```

That took a tenth of a second on the same laptop. It is meant to be run after every edit.

> **Note:** If you check a new project before anything has built it, the second check runs the
> tests once more, because the first one created `Cargo.lock`.

Next, [build something of your own](first-program.md).

## In a project you already have

- **Inside a cargo workspace,** `new` prints the member to add and the check to run from the
  root. The agent's skill, `AGENTS.md` and `CLAUDE.md` go to the workspace's root, once for all its
  projects. If the workspace has an `AGENTS.md` of its own, `new` leaves it and says what to add.

  ```text
  next: add "notices" to `members` in .../Cargo.toml
  next: cargo velocity check --config=notices/Velocity.toml (from the workspace root)
  ```

- **In a crate that is there already,** `cargo velocity init` writes a `Velocity.toml` with its
  parts explained, and `cargo velocity skill` adds the agent's skill. Both refuse to write over a
  file. The code is yours to bring over, one effect at a time; [Use a crate](use-a-crate.md)
  shows the shape.

## When it goes wrong

| You see | Do this |
|---|---|
| `no such command`, from cargo | cargo's `bin` directory, usually `~/.cargo/bin`, is not on your `PATH` |
| `check lint: failed`, and cargo says clippy is not installed | `rustup component add clippy` |
| `... already exists; nothing was written` | pick another name, or remove the directory |
| the first build cannot fetch `velocity` | cargo needs to reach GitHub once. Without a network, create the project with `--velocity=<checkout>/crates/velocity` |
