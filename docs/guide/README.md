# Velocity user guide

![Many tangled lines reach one gate. Most leave it in order, some stop at it, and a strip under it records both](art/cover-front.svg)

## What it is for

An agent can write a page of code in seconds, and then someone has to find out whether it is
right. Reading it takes longer than writing it did, and asking another model gives a second
opinion, not an answer.

**Velocity is an agent-first framework for building Rust programs. AI writes the code. Velocity gets
it to software you can trust, faster.**

It answers with a record of what the program did. Everything the program does to the outside world,
such as writing a file or calling a service, goes through a **monitor**, which decides whether it
may happen and writes down what did. This is one call in a test, as the monitor wrote it down:

```text
#1 notice.post.v1 on Notifier.notice.out [FakeNotices Fake] capability=notice.post approval=none -> denied: Approval
    in  {"text":"Free lunch"}
```

It says what was asked, with what input, on whose approval, and how it ended. When an edit
changes that, the check shows the difference, whether or not any test asserts it:

```text
- ... capability=notice.post approval=none -> denied: Approval
+ ... capability=notice.post approval=none -> applied
```

Someone who never reads the code can see that the program now does something it used to refuse.
That line is the thing to review.

## What changes in how you write Rust

![A call goes through the monitor, which lets it through to the port or refuses it](art/monitor.svg)
*A call that is allowed reaches the real effect. One that is not never starts. Both are written down.*

- An effect gets a name, such as `mail.send.v1`, and is called a **transition**.
- Its rules, such as who must approve and how often it may run, are in a short YAML file that is
  read apart from the code: a **policy**.
- The code that touches the world, often one call to a crate, sits behind a trait, a **port**.
  Tests put a fake there.

Calculations, parsing, data types and everything else stay as they are. It is the same compiler,
the same crates and the same `cargo`, and the result is an ordinary binary.

## Start here

1. [Install and create a project](install.md): a project that builds and passes its first check.
2. [Your first program](first-program.md): rules, tests, and an effect on a real file.
3. [Change it, and accept what it does](change-and-accept.md): see a difference, and settle on a
   behavior.
4. [Work with an agent](with-an-agent.md): the same loop run by an agent, and what stays yours.
5. [Walk through a real app](walkthrough.md): check a finished app, look at its parts, loosen a rule,
   go back, and accept it.

## Pick by what you want to do

### Understand it

| You want to | Read |
|---|---|
| know what happens to a call, step by step | [The monitor](monitor.md) |
| see how ports, bindings, components and the composition fit | [The pieces](pieces.md) |
| decide who may do what, and how often | [Policies](policies.md) |
| read a trace, and know when one changes | [Traces](traces.md) |
| know what the check runs, skips and compares | [The check](checking.md) |
| allow steps only in a certain order | [State](state.md), then [rules between components](rules-between-components.md) |
| know what is kept, where, and why it can be trusted | [The store](store.md) |
| divide a large program so that one part cannot reach another | [Modules](modules.md) |
| say what the program must do before it is written | [Specs](specs.md) |

### Do something

| You want to | Read |
|---|---|
| use a crate from crates.io for a real effect | [Use a crate](use-a-crate.md) |
| write tests, fakes and replays | [Test it](test-it.md) |
| allow a component's steps only in order | [Keep state](keep-state.md) |
| stream, or stop a call half way | [Stream and cancel](stream-and-cancel.md) |
| find out what went wrong | [Investigate](investigate.md) |
| review and approve a change | [Review and approve](review-and-approve.md) |
| go back to source that passed | [Recover](recover.md) |
| run it for real, and remember between runs | [Go to production](go-to-production.md) |
| write a spec for a feature | [Write a spec](write-a-spec.md) |
| check security and ship | [Release](release.md) |

### Look something up

| You need | Read |
|---|---|
| a command and its options | [Commands](commands.md) |
| a setting in `Velocity.toml` | [Configuration](configuration.md) |
| what a policy file can say | [Policy files](policy-files.md) |
| an attribute such as `#[transition]` | [Attributes](attributes.md) |
| a field of the check's report | [The check report](check-report.md) |
| an error, a denial or a panic | [Refusals](refusals.md) |
| a word | [Glossary](glossary.md) |

## What it does not prove

- **That your real bindings work.** Tests use fakes. A program can pass every check while the
  code that calls the real service is wrong. [Go to production](go-to-production.md) is about
  that gap.
- **That the behavior is what you wanted.** The record is exact about what happened. Whether that
  is right is for a person to say.
- **Anything about inputs nobody tried.** Rules are applied to every call the program makes, but
  a trace shows only the calls that were made.
- **That code cannot go around it.** Velocity is not a sandbox. The check finds the usual ways of
  reaching the outside world directly and fails on them. It does not contain code that sets out
  to avoid it, and it does not see inside your dependencies.

Until 1.0 a new minor version of Velocity may change anything. It is tested on Linux.

*More: [Shipyard](walkthrough.md), a whole program built this way, and the other
[examples](../../README.md#examples).*
