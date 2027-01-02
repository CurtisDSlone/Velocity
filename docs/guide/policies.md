# Policies

A policy says under which conditions one action may run: with whose approval, with what input
and how many times. It is a small file beside the code, and the monitor enforces it on every
call. This page explains what each part is for, how the parts work together, and what happens
when somebody loosens one. Every field and its exact form is in [Policy files](policy-files.md).

## Why a file and not an `if`

You could write `if approved { send() }`. The rule would then live in one caller, and the next
caller would have to know about it. A policy belongs to the action instead. Whoever calls
`mail.send.v1`, from wherever, meets the same rule.

Being a file also makes a rule something you can look at. A reviewer reads ten lines of YAML
instead of the code around every call, and a change to a rule shows up as a change to a rule.

There is one file for each transition, in `velocity/policies/`. Every file there is loaded and
nothing lists them. The smallest names its transition and asks for nothing:

```yaml
version: v1
policies:
  - transition: letter.check.v1
```

That is a decision too: this action may run as often as the program likes, with nobody asked.

## A policy that says more

![A policy file with each part tied to the question it answers, and three letters that meet those questions in order](art/policies-file.svg)
*Each letter goes down its own line until a question stops it.*

The file in full:

```yaml
version: v1
policies:
  - transition: mail.send.v1
    denies:
      - input: to
        equals: everyone@example.test
    requires:
      approvals: [editor]
      unless:
        - input: to
          starts_with: "team-"
    budgets:
      requests:
        limit: 2
        window: run
```

Six calls against it, one after the other, and what came back:

| To | Approval | Answer |
|---|---|---|
| `team-b@example.test` | none | `queued for team-b@example.test` |
| `ada@example.test` | none | `transition denied: Approval` |
| `ada@example.test` | `intern` | `transition denied: Approval` |
| `everyone@example.test` | `editor` | `transition denied: InputDenied { condition: "to equals \"everyone@example.test\"" }` |
| `ada@example.test` | `editor` | `queued for ada@example.test` |
| `gone@example.test` | `editor` | `transition denied: Budget` |

The order in the file does not matter. The monitor always asks about the denied input first, then
the approval, then the budget.

## Approvals

`approvals: [editor]` means the call must carry the word `editor`. Your program puts it there:

```rust
let call = session.invocation(monitor, "send").approved_by("editor");
```

The monitor checks that the word is there and writes it in the record. It does not know who said
yes, or whether anyone was asked. So the line before that one, the one that asks a person, is a
part of your program worth testing. A policy takes at most one approval.

Asking about everything teaches people to say yes without reading. `unless` names the calls that
need no approval, and all of its conditions must hold. Code that is about to ask can put the
same question to the policy, with `Policy::approval_for(&input)`, and stay quiet when the answer
is nobody.

> **Note:** These approvals are for an action while the program runs. Approving a *trace*, which
> says "this is how a test should behave", is another thing with a similar name. See
> [Review and approve](review-and-approve.md).

## Denied input

`denies` lists inputs that are never allowed. One match is enough, and no approval lifts it.

A condition reads the input as the trace shows it: a parameter's name, then a path into the
value, such as `command.0`. It can test that a value equals something, is one of a list or
starts with some text. There are no patterns on purpose. A rule you can misread is a rule you
cannot rely on. What you cannot say this way, such as "any address outside the company",
belongs in the binding.

A misspelt parameter fails on the safe side. If `denies` names a parameter the action does not have,
every call is denied. If `unless` does, no call is excused:

```text
transition denied: InputDenied { condition: "recipient equals \"everyone@example.test\"" }
```

Only the parameter's name is checked in this way. A mistake after the first dot of a path, or in the
value, matches nothing, and under `denies` that lets the call through. So give each `denies` a test
with an input it must stop.

## Budgets

A budget is how many calls the monitor lets through. It stops a loop that has gone wrong, and it
puts a ceiling on what one approval can lead to.

![Four calls and two tokens. A denied call takes no token, a sent letter takes one, a rejected letter takes one, and the last call finds none](art/policies-budget.svg)
*Tokens are spent on attempts. The third letter was refused by the mail system, but the program
did try.*

`window: run` is the only window. A run is the life of the monitor's record. In memory that is
one run of the program. Over a [store](store.md) it is the life of the store: the budget does
not fill up again when the program restarts, and there is no daily or hourly reset.

Leave `budgets` out when there is no limit. An invented large number says something untrue to
the next reader.

## Keep a value out of the record

The monitor writes down what went in and what came out. For an action that handles a password or
a private letter, `trace: hashes` writes a fingerprint instead:

```yaml
version: v1
policies:
  - transition: mail.send.v1
    trace: hashes
```

```text
#1 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
    in  sha256:483fb98b21bf
    out sha256:77e2d78f251d
```

You can still see *that* a value changed. [Traces](traces.md#secrets) says what this does not
cover.

## When there is no policy

Nothing runs without one. The monitor denies a transition it has no policy for, and
`cargo velocity check` fails before you get that far. Here `velocity/policies/letter.check.yaml`
was deleted:

```text
no policy: transition letter.check.v1 is governed by no policy file
...
next: no policy file governs transition letter.check.v1: put one in velocity/policies/ (`cargo velocity add transition letter.check.v1 --port=<id> --capability=<id>` creates it), or list a policy kept elsewhere under [[policies]] in Velocity.toml and have your policies() load that file too
```

The missing file made the monitor answer `UnknownTransition`. A new action is shut until
somebody decides about it.

## When somebody loosens one

A policy is a text file. Anyone who can edit the code can edit it, a coding agent included, and
nothing stops them. What Velocity does is make the edit loud.

![One number changes in a policy. A test fails, its trace is CHANGED, and the composition is no longer the accepted one](art/policies-loosen.svg)
*All three are from one real check, after `limit: 2` became `limit: 99`.*

- The **test** fails because it expected a refusal. This needs a test that goes to the limit, so
  write one for every refusal you care about.
- The **trace** differs from the approved one. This needs an approved trace.
- The **composition** holds a hash of every policy, so any edit changes it. This needs no test at
  all, only a person who accepted the composition once, with `cargo velocity bootstrap`.

The last two are reported again on every check until the edit is undone or a person accepts it
at a terminal. An agent cannot: the commands refuse to run without one. The strict form,
`cargo velocity verify <store> --full`, stops at once:

```text
cargo-velocity: Velocity.toml does not describe the composition selected in this store; run `cargo-velocity bootstrap` to select it
```

> **Agent:** A limit, an approval, an `unless` or a `denies` is a rule a person set. When a call is
> refused, change the caller. If you think the rule is wrong, say so and leave it as it is.

*More: [Policy files](policy-files.md) for every field,
[Review and approve](review-and-approve.md) for the person's side.*
