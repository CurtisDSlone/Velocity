# Specs: the contributor's page

`cargo velocity spec` reads what an application says it will do, checks that it holds together,
and compares it with what the application does. The format and the working loop are in the
skill's page, [skills/velocity/references/specs.md](../skills/velocity/references/specs.md).
This page is about how the command is built and what must stay true of it.

## What must stay true

- **`check` does not know about specs.** It does not read `velocity/specs/`, and no field of
  its report mentions one. A spec is a step someone chooses, by hand or in a recipe.
- **The judge is the monitor.** A spec's rules are searched by the same explorer as
  `[[invariants]]`, and an example is shown only by a trace the monitor recorded in a passing
  test. No model is asked whether code meets a spec.
- **Words are not compared.** `intent` and `does` are for whoever writes the code. The output
  says so, so nobody takes `matches` for more than it is.
- **Nothing a person set is moved.** `--build` refuses a policy that exists, and everything
  else in the list below.

## Where it lives

| Part | File |
|---|---|
| the types, and `design` and `compare`, which touch no file | `crates/velocity-core/src/spec.rs` |
| the command: reading the directory, drafts, the output | `crates/cargo-velocity/src/spec.rs` |
| `--context` | `crates/cargo-velocity/src/spec/context.rs` |
| `--build` | `crates/cargo-velocity/src/spec/build.rs` |
| tests | `crates/velocity-core/tests/spec.rs`, `crates/cargo-velocity/tests/spec.rs` |

## The stages

```mermaid
flowchart LR
  Y["velocity/specs/*.yaml"] --> D{"design: do the<br/>specs hold?"}
  D -->|no| P["problems, each with the<br/>shortest path that breaks it"]
  D -->|"yes, and --design"| S[sound]
  D -->|yes| C{"compare with the<br/>composition and policies"}
  C -->|no| X[differs]
  C -->|yes| E{"does a passing test's trace<br/>show each example?"}
  E -->|no| N[not_shown]
  E -->|yes| M[matches]
```

`--design` builds nothing and runs nothing: it reads YAML. The comparison asks the application
for its composition, as `check` does, and reads the traces of the last check from the store. It
starts no test, so run `check` first.

| Option | Does |
|---|---|
| `<component>` or `app` | that spec only, with the others read for what they say of it |
| `--design` | stops after the first stage |
| `--draft=<name>` | the spec on standard input stands in for `<name>.yaml` |
| `--draft=<name> --save` | and is written there if it is sound |
| `--context` | prints the specs, policies, source and composition that touch a component |
| `--build` | reads files on standard input and keeps them only if `check` and the comparison pass |
| `--dot` | the specs' graph as Graphviz |

It exits with 0 for `sound` and `matches`, 1 for `problems`, `differs` and `not_shown`, and 2
for a command line that is wrong.

## `--build`

It exists for a caller that gets one reply and has no tools, such as one step of a
fixed recipe. Standard input is a list of whole files, each after a line
`=== <path>`. Before any is written it refuses:

- a path other than `src/**.rs`, `tests/**.rs` or a policy file, and a path through a link
- a change to a policy that exists, or a policy for a transition no spec names
- `todo!`, `TODO` or `FIXME`, a test that was there and is gone, and `#[ignore]`
- a new `outside_monitor`, a new `disallowed_methods`, and an effect with no port

Then it writes them, formats them, runs `check` and the comparison, and puts every file back if
either fails. A compiler error is passed on whole from its first `error` line, because the next
attempt has nothing else to go by. What it is about to replace is kept in
`target/velocity-spec-build.json` until it ends, so a run that was killed is undone by the next.

These refusals catch a careless reply. They are not a boundary against hostile code: the
application's tests run whatever the files hold.
