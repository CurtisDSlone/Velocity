# Rust, Velocity, Blood, and Rattle

This reference compares Rust, Velocity, Blood, and Rattle across guarantees, agent feedback loops, runtime boundaries, and architectural fit.

## At A Glance

| Capability | Rust (`rustc` + Cargo) | Velocity (on Rust) | Blood | Rattle |
| --- | --- | --- | --- | --- |
| Role | Production systems language | Incremental verifier and runtime policy monitor | Memory-safe systems language oriented around rapid agent feedback | Proof-oriented systems language research preview |
| Memory and thread safety | Ownership, lifetimes, `Send`/`Sync`, outside `unsafe` | Inherited from Rust | Ownership checking without GC or lifetime parameters; checker has known pre-alpha gaps | Ownership plus proof obligations where static typing is insufficient |
| Functional correctness proofs | Not supplied by standard Rust; external tools exist | Bounded state checks and deterministic simulation, not universal proofs | No general theorem-proving model; compiler proves selected internal safety/bounds claims | `requires`/`ensures`, invariants, and lemmas checked by AnTT |
| Panic and overflow freedom | Safe code may panic; arithmetic behavior depends on operation and build configuration | Detected only on exercised test/simulation paths unless separately constrained | Checked arithmetic/bounds and selected BIR proof claims; runtime contracts and checks remain | Can be proven from contracts and caller obligations for verified code |
| Side-effect control | Ambient I/O is generally available to the process | Explicit DI bindings plus a local AOP-style transition monitor; a source scan fails the check on a direct file, network, process, clock, random-number, environment or standard-input use outside a binding; optional isolation later | Signature-level `needs`/`provide`, package caps, and FFI grants; primarily compile/load-time wiring, not a universal monitor | Contracts can describe I/O, locks, cancellation, panic, and termination; unified surface effect system remains an open question |
| Compiler / trust boundary | Trusts `rustc`, LLVM, linker, runtime, and dependencies | Adds trust in the monitor, canonicalization, ledger, and isolation boundary | Trusts Blood compiler, runtime, LLVM, and allowed native code | Verified lowering from defined MIR toward x86/Linux executable behavior, subject to stated frontend, bootstrap, kernel, and processor assumptions |
| Agent feedback loop | Incremental crate builds and ordinary test/tool feedback | Content-addressed affected slices, simulations, and counterexample paths | Incremental checks and reaching-test selection; project claims about 0.2 s for a one-line compiler change in its 3.6M-line codebase | MIR proof obligations and proof diagnostics |
| Current status | Production-ready | Early release | Early pre-alpha; no stability before 1.0; TLS/crypto unaudited | Research preview; not maintained, not security-audited, and focused on x86-64 Linux processes |

## Four Gaps Beyond Rust Plus Velocity

### Functional Correctness Proofs

Rattle's central additional capability is general functional correctness proofs. AnTT can prove `requires` and `ensures` obligations over the formal model rather than relying on finite tests or bounded exploration.

Velocity intentionally does not claim this. It checks finite, policy-relevant state spaces and deterministic simulations, which are practical for runtime governance but cannot establish arbitrary-program correctness.

### Compile-Time Panic And Overflow Freedom

Rattle can require callers to prove a precondition such as `index < length self.now`, allowing verified code to eliminate a bounds check. This is a proof-backed claim for code built with the required proofs.

Blood performs compile-time ownership and selected BIR numeric/bounds verification, while retaining runtime checks and runtime `requires`/`ensures` contracts. It should not be described as providing Rattle-style all-input functional proofs.

### Language-Enforced Effect Signatures

Blood functions can declare services in `needs` and roots choose implementations through `provide`. This makes dependencies and test substitutions first-class and supports package-level capability grants.

Velocity should consume equivalent declarations where available, but its independent contribution is different: it makes privileged operations subject to live policy and brokered runtime authority. Blood's effect model is not itself a universal runtime reference monitor.

### Verified Machine-Code Lowering

Rattle defines semantics at MIR and seeks to prove lowering through its backend preserves those semantics down to x86/Linux execution. This reduces reliance on LLVM for that path.

The boundary matters: Rattle documents trusted frontend/bootstrap components and assumptions about the actual processor and kernel. It does not prove those real-world assumptions at runtime.

## Where Each Fits

- **Rust:** Default choice for application logic, HTTP services, serialization, mature ecosystem integrations, and production systems work.
- **Velocity:** A Rust-first DI/composition and local contract-monitor layer for AI-assisted systems. It pairs explicit crate bindings, incremental verification slices, deterministic transition monitoring, and hash-linked evidence.
- **Blood:** Worth watching for greenfield systems code that benefits from signature-level dependency isolation and fast incremental checks, once its pre-1.0 churn, ownership-checker gaps, and unaudited TLS/crypto concerns are resolved.
- **Rattle:** Relevant for narrow, high-assurance components such as parsers, sandboxes, codecs, or policy evaluators where formal functional proofs and a reduced compiler trusted base justify its research-stage constraints.

## Shared Blind Spots

### Wrong Specifications

Proofs, type bounds, tests, and policy monitors enforce the specification they receive. They do not establish that the specification captures the intended business or safety rule.

An AI agent can still implement or preserve a wrong requirement, or weaken a rule. Specifications, policy definitions, and approval rules need independent ownership and review rather than being silently changed with the implementation.

### External World Behavior

None of these systems can formally prove what a remote API, cloud provider, human operator, or database does after a request crosses the boundary.

Boundary design still needs idempotency keys, provider receipts, signatures where available, reconciliation, conflict handling, and replayable audit evidence. Velocity's ledger records what its monitor authorized and observed; an independently retained or signed checkpoint is needed to detect ledger tail deletion. It does not turn an untrusted external response into a theorem.
