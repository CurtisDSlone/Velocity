//! What a spec says by itself, and how an application is compared with it.
use velocity_core::spec::{Finding, Specs};
use velocity_core::{
    ComponentDescriptor, CompositionDescriptor, Contract, Guard, Policy, Rule, compile_policy_yaml,
};

const TASK: &str = "
name: Task
intent: Work that is completed once its latest change is verified.
ports: [notes]
states: {initial: Ready, others: [Modified, Verified], terminal: [Completed]}
transitions:
  edit: {from: [Ready, Modified, Verified], to: Modified}
  verify: {from: [Modified], to: Verified}
  complete: {from: [Verified], to: Completed}
  look: {reads: true}
always:
  - {kind: requires, transition: complete, prerequisite: verify, invalidated_by: [edit]}
examples:
  - name: in order
    steps: [{edit: applied}, {look: applied}, {verify: rejected}, {verify: applied}, {complete: applied}]
  - name: too early
    steps: [{complete: denied}]
";
const MAILER: &str = "
name: Mailer
intent: Sends mail.
ports: [mail]
transitions:
  send: {approval: editor, limit: 2}
";
const APP: &str = "
guards:
  - {on: send, while: {Task: [Verified, Completed]}}
always:
  - {kind: requires, transition: send, prerequisite: verify, invalidated_by: [edit]}
examples:
  - name: mail waits
    steps: [{send: denied}, {edit: applied}, {verify: applied}, {send: applied}, {send: applied}, {send: denied}]
";

fn specs(files: &[(&str, &str)]) -> Specs {
    let mut specs = Specs::default();
    for (name, source) in files {
        specs.add(name, source).expect(name);
    }
    specs
}

fn all() -> Specs {
    specs(&[("Task", TASK), ("Mailer", MAILER), ("app", APP)])
}

fn texts(findings: &[Finding]) -> Vec<String> {
    findings
        .iter()
        .map(|f| format!("{}: {}", f.spec, f.text))
        .collect()
}

/// The problems of one Task spec with a part of it written another way.
fn task_with(from: &str, to: &str) -> Vec<String> {
    assert!(TASK.contains(from), "{from}");
    texts(
        &specs(&[("Task", &TASK.replace(from, to))])
            .design()
            .problems,
    )
}

#[test]
fn a_sound_set_of_specs_has_no_problems_and_says_what_holds() {
    let design = all().design();
    assert_eq!(texts(&design.problems), Vec::<String>::new());
    assert_eq!(
        texts(&design.holds),
        [
            "Task: complete needs verify since the last edit",
            "app: the guards between Mailer + Task can all be met",
            "app: send needs verify since the last edit",
            "Task: example \"in order\"",
            "Task: example \"too early\"",
            "app: example \"mail waits\"",
        ]
    );
}

/// Fifteen components of two states each have 32,768 joint states, more than are walked.
#[test]
fn guards_over_more_joint_states_than_are_walked_are_no_problem_and_not_called_sound() {
    let ids: Vec<String> = (0..15).map(|n| format!("C{n}")).collect();
    let parts: Vec<String> = ids
        .iter()
        .map(|id| {
            format!(
                "name: {id}\nintent: Runs once.\nports: [p{id}]\nstates: {{initial: Ready, terminal: [Done]}}\ntransitions:\n  go{id}: {{from: [Ready], to: Done}}\n"
            )
        })
        .collect();
    let guards: String = ids[1..]
        .iter()
        .map(|id| format!("  - {{on: go{id}, while: {{C0: [Ready, Done]}}}}\n"))
        .collect();
    let app = format!("guards:\n{guards}");
    let mut files: Vec<(&str, &str)> = ids
        .iter()
        .zip(&parts)
        .map(|(id, part)| (id.as_str(), part.as_str()))
        .collect();
    files.push(("app", &app));
    let design = specs(&files).design();
    assert_eq!(texts(&design.problems), Vec::<String>::new());
    let holds = texts(&design.holds).join("\n");
    assert!(
        holds.contains("leave nothing stuck in the first 20000 joint states"),
        "{holds}"
    );
    assert!(!holds.contains("can all be met"), "{holds}");
}

#[test]
fn a_broken_rule_shows_the_shortest_way_to_break_it() {
    assert_eq!(
        task_with(
            "complete: {from: [Verified]",
            "complete: {from: [Modified, Verified]"
        ),
        [
            "Task: \"complete needs verify since the last edit\" does not hold: \
          Ready --edit--> Modified --complete--> Completed"
        ]
    );
    // Without the guard the same mail rule no longer holds across the two components.
    let open = APP.replace(
        "  - {on: send, while: {Task: [Verified, Completed]}}",
        "  []",
    );
    let problems = texts(
        &specs(&[("Task", TASK), ("Mailer", MAILER), ("app", &open)])
            .design()
            .problems,
    );
    assert!(
        problems[0].starts_with("app: \"send needs verify since the last edit\" does not hold"),
        "{problems:?}"
    );
}

#[test]
fn an_example_must_be_what_the_monitor_would_do() {
    assert_eq!(
        task_with(
            "steps: [{complete: denied}]",
            "steps: [{complete: applied}]"
        ),
        [
            "Task: example \"too early\": step 1: complete would be denied, not applied, because Task is Ready"
        ]
    );
    assert_eq!(
        task_with("steps: [{complete: denied}]", "steps: [{edit: denied}]"),
        [
            "Task: example \"too early\": step 1: edit would not be denied here, because nothing in the specs refuses it"
        ]
    );
    let more = APP.replace(
        "{send: applied}, {send: denied}]",
        "{send: applied}, {send: applied}]",
    );
    assert_eq!(
        texts(
            &specs(&[("Task", TASK), ("Mailer", MAILER), ("app", &more)])
                .design()
                .problems
        ),
        [
            "app: example \"mail waits\": step 6: send would be denied, not applied, because its limit of 2 is used up"
        ]
    );
}

#[test]
fn a_spec_that_makes_no_sense_says_why() {
    let cases = [
        (
            "verify: {from: [Modified], to: Verified}",
            "verify: {from: [Modified]}",
            "needs `from` and `to`",
        ),
        (
            "verify: {from: [Modified]",
            "verify: {from: [Missing]",
            "unknown state Missing",
        ),
        (
            "look: {reads: true}",
            "look: {reads: true, to: Ready}",
            "has no `from` or `to`",
        ),
        (
            "others: [Modified, Verified]",
            "others: [Modified, Verified, Lost]",
            "nothing leads to Lost",
        ),
        (
            "states: {initial: Ready, others: [Modified, Verified], terminal: [Completed]}",
            "",
            "the spec has no `states`",
        ),
        (
            "prerequisite: verify",
            "prerequisite: send",
            "goes in app.yaml",
        ),
    ];
    for (from, to, expected) in cases {
        let problems = task_with(from, to).join("\n");
        assert!(problems.contains(expected), "{to}: {problems}");
    }
    let refused = |name: &str, source: &str| Specs::default().add(name, source).unwrap_err();
    assert!(refused("Other", TASK).contains("it is the spec of Task"));
    assert!(refused("Task", &TASK.replace("intent:", "purpose:")).contains("purpose"));
    let twice = TASK.replace("  look:", "  edit:");
    assert!(refused("Task", &twice).contains("edit is given twice"));
    // Two conditions in one `while` could be read as "both" or as "either".
    let two = APP.replace(
        "{Task: [Verified, Completed]}",
        "{Task: [Verified], Mailer: [Sent]}",
    );
    let problems = texts(
        &specs(&[("Task", TASK), ("Mailer", MAILER), ("app", &two)])
            .design()
            .problems,
    );
    assert!(problems[0].contains("or_while"), "{problems:?}");
}

fn rule(transition: &str, from: &[&str], to: &str) -> Rule {
    Rule {
        transition: transition.into(),
        from: from.iter().map(|s| s.to_string()).collect(),
        to: to.into(),
    }
}

/// The application the specs describe.
fn built() -> (CompositionDescriptor, Vec<Policy>) {
    let policy = "version: v1\npolicies:\n  - transition: send\n    requires: {approvals: [editor]}\n    budgets: {requests: {limit: 2, window: run}}\n";
    let policies = vec![compile_policy_yaml(policy).expect("policy").policy];
    let mut composition = CompositionDescriptor::new("app", &policies)
        .guard(Guard::on("send").while_in("Task", ["Completed", "Verified"]));
    composition.components = vec![
        ComponentDescriptor {
            contract: None,
            id: "Mailer".into(),
            required_ports: vec!["mail".into()],
            transitions: vec!["send".into()],
            reads: vec![],
        },
        ComponentDescriptor {
            contract: Some(Contract {
                states: ["Completed", "Ready", "Modified", "Verified"]
                    .map(String::from)
                    .into(),
                initial: "Ready".into(),
                terminal: vec!["Completed".into()],
                rules: vec![
                    rule("edit", &["Verified", "Ready", "Modified"], "Modified"),
                    rule("verify", &["Modified"], "Verified"),
                    rule("complete", &["Verified"], "Completed"),
                ],
            }),
            id: "Task".into(),
            required_ports: vec!["notes".into()],
            transitions: ["edit", "verify", "complete", "look"]
                .map(String::from)
                .into(),
            reads: vec!["look".into()],
        },
    ];
    (composition, policies)
}

#[test]
fn an_app_that_is_what_the_specs_say_has_no_differences_whatever_the_order() {
    let (composition, policies) = built();
    assert_eq!(
        all().compare(&composition, &policies).expect("compares"),
        []
    );
}

#[test]
fn each_way_an_app_can_differ_is_named() {
    let differs = |change: fn(&mut CompositionDescriptor, &mut Vec<Policy>)| {
        let (mut composition, mut policies) = built();
        change(&mut composition, &mut policies);
        texts(&all().compare(&composition, &policies).expect("compares"))
    };
    assert_eq!(
        differs(|c, _| c.components.truncate(1)),
        ["Task: it is not in the composition yet"]
    );
    assert_eq!(
        differs(|c, _| c.components[1].contract.as_mut().unwrap().rules[2]
            .from
            .push("Modified".into())),
        ["Task: complete from: the spec has Verified, the app has Modified, Verified"]
    );
    assert_eq!(
        differs(|c, _| c.components[0].transitions.push("recall".into())),
        ["Mailer: recall is in the app and not in the spec"]
    );
    assert_eq!(
        differs(|c, _| c.components[1].reads.clear()),
        ["Task: look only reads in the spec and not in the app"]
    );
    // A loosened policy is a difference, and so is a policy that is gone.
    assert_eq!(
        differs(|_, p| {
            p[0].required_approval = None;
            p[0].request_limit = Some(9);
        }),
        [
            "Mailer: send approval: the spec has editor, the app has none",
            "Mailer: send limit: the spec has 2, the app has 9"
        ]
    );
    assert_eq!(
        differs(|_, p| p.clear()),
        [
            "Mailer: send approval: the spec has editor, the app has no policy",
            "Mailer: send limit: the spec has 2, the app has none"
        ]
    );
    assert_eq!(
        differs(|c, _| c.guards.clear()),
        ["app: the app has no guard `send while Task in [Completed, Verified]`"]
    );
}
