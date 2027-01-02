# Specs

A spec says what a component is meant to do, in YAML, before its code or beside it. Use one when the order of things matters, when two components depend on each other, or when a person wants to agree on behavior before you write it. Specs are optional: `check` never reads them, and a small stateless component seldom needs one.

Examples that match their code: [Task](../examples/velocity/specs/Task.yaml), [Mailer](../examples/velocity/specs/Mailer.yaml) and [app](../examples/velocity/specs/app.yaml).

## The loop

```text
cargo velocity spec Task --context     # everything known of Task: specs, policies, source, composition
cargo velocity spec --design --json    # do the specs hold together? Builds nothing
cargo velocity check --json            # after writing the code
cargo velocity spec --json             # is the app what the specs say, and do tests show the examples?
```

1. Read `--context`. Write or change the spec. When a person asked for the spec, stop there and let them read it.
2. Run `--design` until `ok` is true. A rule that does not hold comes with the shortest path that breaks it.
3. Write the code and a test for each example, then `check`, then `spec`.
4. When the app and the spec differ, decide which is wrong. Do not change a spec to quiet a difference: say what you found and ask.

## The format

`velocity/specs/<Component>.yaml`. The file's name is the component's id.

```yaml
name: Task
intent: Work that can only be completed once its latest change is verified.
ports: [notes.files]
states: {initial: Ready, others: [Modified, Verified], terminal: [Completed]}
transitions:
  task.edit.v1: {from: [Ready, Modified, Verified], to: Modified}
  task.verify.v1: {from: [Modified], to: Verified, does: Refuses when the check did not pass.}
  task.complete.v1: {from: [Verified], to: Completed}
always:
  - {kind: requires, transition: task.complete.v1, prerequisite: task.verify.v1, invalidated_by: [task.edit.v1]}
examples:
  - name: a change after verification must be verified again
    steps:
      - task.edit.v1: applied
      - task.verify.v1: applied
      - task.edit.v1: applied
      - task.complete.v1: denied
```

| Key | Means | Compared with |
|---|---|---|
| `intent`, `does` | what it is for, when it refuses | nothing: words for whoever writes the code |
| `ports`, `states`, `from`, `to` | as in the code. Leave `states` out for a component that keeps none | the composition |
| `reads: true` | it only reads, so it has no `from` or `to` | the composition |
| `approval`, `limit` | what its policy must say. `approval: none` for a policy that must ask for none. Left out, not compared | the policy file |
| `always` | `requires`, `forbid_state`, `no_dead_ends`, `can_finish`, as in `[[invariants]]` | every path of the spec. A note says when `Velocity.toml` has no such invariant, so that `check` does not hold it |
| `examples` | calls from a fresh start and how each is settled: `applied`, `denied`, `rejected` | the spec itself, and the traces of the last check |

`app.yaml` holds what is between components:

```yaml
guards:
  - {on: mail.send.v1, while: {Task: [Verified, Completed]}}
always:
  - {kind: requires, transition: mail.send.v1, prerequisite: task.verify.v1, invalidated_by: [task.edit.v1]}
```

`on_component: Mailer` guards every transition of one. Each entry of `or_while` is another way to meet the guard. Two conditions that must both hold are two guards. With an `app.yaml`, a guard in the app that is not in it is a difference.

## An example and the test that shows it

An example is shown by a passing test whose trace starts with the same calls, settled the same way, on the components the example names. A read the example leaves out is passed over, other components may do anything, and the test may go on afterwards. So give an example a test of its own, and begin it from a new monitor.

## All or nothing

`cargo velocity spec <Component> --build` reads files on standard input, puts them in place, runs the check and the comparison, and puts every file back if either fails:

```text
=== src/task.rs
the whole file
=== velocity/policies/task.edit.yaml
the whole file
```

It writes only `src/**.rs`, `tests/**.rs` and policies for transitions that have none. It refuses a changed policy, a lost test, `todo!()`, an effect with no port and a new `outside_monitor`, before anything runs. You do not need it when you edit files yourself and can run the check after each edit. It is for a step that gets one reply and no tools.

## What it does not show

That a body does what `does` says, that a production binding works, or anything no example or test covers.
