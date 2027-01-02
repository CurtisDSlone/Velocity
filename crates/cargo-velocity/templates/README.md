# Templates

What `cargo velocity new`, `cargo velocity add component` and `cargo velocity add transition`
create. Each file here is copied with its placeholders replaced. The scaffolder only creates files: it never builds, runs or edits
anything, and it refuses to write over a file that exists. To change what a project starts as,
edit these files.

| Directory | Used by | Creates |
|---|---|---|
| `app/` | `new` | the project around its first component |
| `component/` | `new` and `add component` | one component file and its policy |

`src/scaffold.rs` lists each template file and where it goes. The agent skill a new project
gets is not here: it is copied from `skills/velocity/`, by the list in `src/scaffold.rs`.

## Placeholders

| Placeholder | Example | Meaning |
|---|---|---|
| `{{name}}` | `mailer` | the cargo package name |
| `{{velocity}}` | `/src/velocity/crates/velocity` | path to the `velocity` crate |
| `{{Component}}` | `Mailer` | the component's type and ID |
| `{{module}}` | `mailer` | its file and module name |
| `{{Port}}` | `MailerPort` | the port trait |
| `{{port}}` | `mail.out` | the port ID |
| `{{transition}}` | `mail.send.v1` | the transition ID |
| `{{method}}` | `mail_send` | the transition method |
| `{{CONST}}` | `MAIL_SEND` | the constant that holds the transition ID |
| `{{policy}}` | `mail.send` | the policy ID and file name |
| `{{capability}}` | `mail.send` | the capability the policy grants |
| `{{approvals}}` | `editor` | the approval the policy requires; written only with `--approval` |
| `{{approved}}` | `.approved_by("editor")` or empty | how a call presents it |
| `{{limit}}` | `5` | calls allowed per run; written only with `--limit` |
| `{{over}}` | `6` | one more than the limit; used by the spent-budget test, generated only with `--limit` |

A block between `velocity:if <name>` and `velocity:end <name>` is kept only when that holds:
`approval` (with `--approval`), `budget` (with `--limit`), `named` (the policy or capability
differs from the transition's ID without its version) and `unnamed` (it does not). The marker
lines are dropped.
