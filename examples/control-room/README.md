# Agent control room

An AI agent proposes shell commands, file edits and web requests. Every one of them is a Velocity transition, so a policy decides whether it runs, and the outcome is written to a hash-linked ledger either way.

![The ledger of a session, drawn in 3D](ledger.svg)

Each block is one ledger entry. The rows are the ports: model, terminal, files, web. Tall blocks ran, the flat red one was declined by the operator, and the translucent one is waiting for a decision.

## What the policies do

| Action | Needs your approval | Budget per session |
|---|---|---|
| Ask the model for its next step | no | 12 |
| Run a shell command | yes | 3 |
| Write a file | yes | 5 |
| Read a file | no | 20 |
| Fetch an `https://` address | no | 2 |

The rules for these five actions are the five `agent.*.yaml` files in [velocity/policies/](velocity/policies/); two more, `session.load.yaml` and `session.save.yaml`, govern the files the command line names (see below). The app reads them; nothing about approvals or budgets is written in the app's code.

- Declining an action records the refusal and tells the agent, which can adjust.
- A budget holds even when you approve: in the bundled session the operator approves `cargo publish`, and the monitor still refuses it because the shell budget is spent.
- When the thinking budget runs out, the session halts.

## Run the recorded session

No model, shell or network is used. The model and the three tools are ports, and this run binds their replay implementations to [sessions/fix-the-build.json](sessions/fix-the-build.json).

```text
cargo run -p velocity-control-room --features window -- --store=/tmp/control-room-store
```

Click **Run agent**, then **Approve** or **Deny** as actions come up. Drag the scene to orbit, scroll to zoom, and click a block to see its ledger entry.

Without a window, give the clicks as paths:

```text
cargo run -p velocity-control-room -- --store=/tmp/control-room-store \
  --snapshot=/tmp/ledger.svg \
  --clicks=root/decision/run,root/decision/buttons/approve,root/decision/buttons/deny
```

This prints the view as text and saves the 3D scene as a picture, which is how a test or a coding agent sees the app.

## Run a live agent

```text
cargo +stable run -p velocity-control-room --features live,window -- \
  --live --workspace=/path/to/project --task="Find out why the tests fail and fix it" \
  --record=/tmp/session.json
```

- `live` uses the official `anthropic` SDK, which needs Rust 1.94.1 or later.
- Sign in with `ant auth login`, or set `ANTHROPIC_API_KEY`. The `ant` CLI is at https://platform.claude.com/docs/en/cli-sdks-libraries/cli/quickstart.
- The model is `claude-opus-5-6` unless `--model` says otherwise. It requires 30-day data retention on your organization.
- If a safety classifier declines a request, the API retries on its default fallback model.
- The shell and files work inside `--workspace` only. File paths that leave it are refused.
- `--record` saves the session, which then replays with `--session=<file>`.

The window does not redraw while the model or a command is running.

## How it is built

| Port | Replay binding | Production binding |
|---|---|---|
| `agent.model` | `ScriptedModel` | `ClaudeModel` (`anthropic`) |
| `tools.terminal` | `ReplayTerminal` | `ProcessTerminal` (`sh -c`) |
| `tools.files` | `ReplayFiles` | `DiskFiles` |
| `tools.web` | `ReplayWeb` | `UreqWeb` (`ureq`) |
| `ui.host` | `HeadlessHost` | `EguiHost` (`eframe`) |

The files the command line names (`--session`, `--record`, `--snapshot`) are read and written through a sixth port, `session.files`, by the `Archive` component in [src/archive.rs](src/archive.rs): `DiskArchive` on disk, `MemoryArchive` in tests. A monitor held in memory governs it, since a session is read before the run's own monitor opens.

`Operator` in [src/lib.rs](src/lib.rs) is the component: five `#[transition]` methods, one per governed action. `ControlRoom` in [src/app.rs](src/app.rs) is the app. A replayed session that asks a tool for something it did not ask when recorded fails with `replay diverged`.

`cargo velocity check` reads the composition from the library's test binary: `tracked()` in [src/lib.rs](src/lib.rs), marked `#[velocity::composition]`, which is the replayed app plus the archive held in memory. `--composition` prints the same thing as JSON for a person to read; `check` does not call it.

## Check it

```text
cargo test -p velocity-control-room
cargo +stable test -p velocity-control-room --features live-test

cargo run -q -p cargo-velocity -- check --config=examples/control-room/Velocity.toml
cargo run -p cargo-velocity -- bootstrap /tmp/cr-store examples/control-room/Velocity.toml
cargo run -p cargo-velocity -- test /tmp/cr-store --affected policy:agent.shell examples/control-room/Velocity.toml
cargo run -p cargo-velocity -- approve /tmp/cr-store control-room-session --by you
```

The tests export two traces, a full session and one where everything is declined. Once approved, any change to what the app shows or does at any step is reported with a diff, and fails `verify <store> --full`. Changing the shell budget from 3 to 4, for example, reports the changed budget line at every step. `bootstrap` over an accepted composition and `approve` are a person's commands and need a terminal.

`live-test` runs the Claude binding against the SDK's mock transport. It checks the requests the binding sends; it does not call the API.
