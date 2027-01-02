# Policy files

A policy file holds the rules for one action: who must approve it, what it may never be given and
how often it may run. This page is every key such a file can have, and every message you get when
one is wrong. [Policies](policies.md) explains what the rules are for and how to choose them.

![A policy file with every key, its parts marked, and below it six calls with the part of the file that decided each](art/policy-file.svg)
*Six calls through one monitor, and the part of the file that settled each. The last address is
fine. It comes too late.*

The smallest file that works has three lines. It lets the action run, without approval and without
a limit:

```yaml
version: v1
policies:
  - transition: mail.send.v1
```

## Where it goes

Put the file in `velocity/policies/`, with the ending `.yaml` or `.yml`. Its name is free; the
usual one is the action without its version, `mail.send.yaml`. Each file governs one action, and
each action needs exactly one file.

The file is built into the program, so a change takes effect the next time you build.

## Every key

| Key | Needed | Default | Value |
|---|---|---|---|
| `version` | yes | | `v1` |
| `policies` | yes | | a list with exactly one entry, holding the keys below |
| `transition` | yes | | the action: `mail.send.v1` |
| `id` | no | the action without its version: `mail.send` | the policy's name |
| `capabilities` | no | the same | a list with exactly one name |
| `denies` | no | nothing | a list of [conditions](#conditions). If any one matches, the call is refused |
| `requires.approvals` | no | none needed | a list with at most one role |
| `requires.unless` | no | no exception | a list of conditions. If **all** match, no approval is needed |
| `budgets.requests.limit` | no | no limit | a whole number above 0 |
| `budgets.requests.window` | with `limit` | | `run`, the only value |
| `trace` | no | `values` | `values` or `hashes` |

A key that is not in this table is refused.

`id` and `capabilities` must equal what the [`#[transition]`](attributes.md#transition) says. Both
have the same default on both sides, so leave them out on both.

### denies

Looked at before approval. An approval does not lift it.

```yaml
    denies:
      - input: to
        equals: everyone@example.test
      - input: to
        starts_with: "no-reply@"
```

> **Warning:** A `denies` on an input the action does not have refuses **every** call, and the
> message names the condition. Check the spelling against the method's parameter names. A mistake
> after the first dot of a path does the opposite: it matches nothing, and the call goes through.

### requires

```yaml
    requires:
      approvals: [editor]
      unless:
        - input: to
          starts_with: team-
```

The role is a word. The call carries one, given with `approved_by("editor")`, and the two must be
equal. Whether a person really said yes is your program's business.

An `unless` on an input the action does not have waives nothing, so approval stays needed.

### budgets

```yaml
    budgets:
      requests:
        limit: 3
        window: run
```

Calls that ran are counted, also those your code answered with an error. Refused calls are not.
`run` means the life of the monitor's record: one run for a monitor in memory, and for one over a
store as long as the store lives. See
[Go to production](go-to-production.md#2-give-it-a-ledger).

### trace

`hashes` keeps the inputs, the output and the text of an error out of the trace. In their place
stands the start of a digest, so a change still shows:

```text
#3 mail.send.v1 on Mailer.mail.out [FakeMail Fake] capability=mail.send approval=editor -> applied
    in  sha256:483fb98b21bf
    out sha256:77e2d78f251d
```

A call that failed ends in `-> rejected: sha256:` and the start of the digest. Names, roles and the
reason for a refusal stay readable, and a `denies` reason quotes the value
in the policy file. A value that is easy to guess can be guessed from its digest.

## Conditions

A condition names an input and tests it in one way.

| Key | Value | Matches when the input |
|---|---|---|
| `input` | a parameter's name, or a path into it | (says where to look) |
| `equals` | one value | is that value |
| `one_of` | a list | is one of them |
| `starts_with` | text | is text that begins so |

`input` plus exactly one of the other three. A path uses dots, with a number for a place in a
list: `letter.to.0` is the first entry of `to` in the parameter `letter`.

## When the file is wrong

A file that is no valid policy stops the build, like a mistake in the Rust code, and stops
`cargo velocity check` before it builds anything. Both name the file:

```text
error: policy file velocity/policies/mail.send.yaml does not compile: invalid policy YAML: policies[0]: unknown field `limit`, expected one of `id`, `transition`, `capabilities`, `requires`, `budgets`, `trace`, `denies` at line 4 column 5
```

After `does not compile:` comes one of these:

| You see | The mistake |
|---|---|
| ``unknown field `limit`, expected one of ...`` | a key in the wrong place or misspelt. `limit` goes under `budgets`, `requests` |
| ``missing field `transition` `` | the one key an entry cannot do without |
| ``missing field `window` `` | a `limit` needs `window: run` beside it |
| `unsupported policy version "v2"` | write `version: v1` |
| `a policy file holds exactly one policy entry, found 2` | one action to a file. Make a second file |
| `policy mail.send requires exactly one capability, found 2` | keep one |
| `policy mail.send allows at most one approval, found 2` | one role. Ask for the second in your program |
| `` policy mail.send has `unless` with no approval for it to waive `` | add `approvals`, or remove `unless` |
| `` policy mail.send only supports the request window `run` `` | `window: run` |
| `policy mail.send request limit must be greater than zero` | to forbid an action, use `denies` or remove the action |
| `` policy mail.send trace must be `values` or `hashes`, found "none" `` | a trace cannot be switched off |
| `policy mail.send condition on input needs exactly one of equals, one_of, starts_with` | none given, or two |
| `policy transition must not be empty`, or `id`, `capability`, `approval` | an empty text where a name belongs |
| `policy mail.send has a condition with a malformed input path "input..0"` | names and numbers, one dot between |

These come once the file is read and compared with the rest of the program:

| You see | The mistake |
|---|---|
| `policy mail.sent governs mail.sent.v1, which no component declares` | `transition` is misspelt, or its component is not in the composition |
| `more than one policy for transition greeting.send.v1` | two files govern one action, or one of yours and one of a project whose `policies()` you add |
| `no policy file governs transition mail.send.v1` | an action with no file. The monitor refuses it |

## Who may change one

Changing a policy changes what the program is allowed to do. `check` runs the tests it governs
again, and reports the composition as changed until a person accepts it.

> **Agent:** When a policy refuses a call, the call is the first thing to look at. Do not raise a
> limit, drop an approval or remove a `denies` to make a test pass. Name the change to the person
> instead.

*More: [Policies](policies.md), [Configuration](configuration.md#policies), and what each refusal
means in [Refusals](refusals.md).*
