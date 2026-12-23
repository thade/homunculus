//! Checks the test requests themselves: the good command of each must pass,
//! which tests the risk tiers as well. The model is asked by
//! `cargo run --example eval`, never from here.

#[path = "../evals/check.rs"]
mod check;

use std::collections::BTreeSet;

use homunculus::model::Proposal;

use check::Requests;

fn answer(command: &str, warnings: &[&str], placeholders: &[&str]) -> Proposal {
    let owned = |s: &[&str]| s.iter().map(|s| s.to_string()).collect();
    Proposal {
        command: command.into(),
        explanation: String::new(),
        warnings: owned(warnings),
        placeholders: owned(placeholders),
    }
}

#[test]
fn every_good_command_passes() {
    let requests = Requests::load();
    let mut names = BTreeSet::new();
    let mut wrong = vec![];
    for case in &requests.cases {
        assert!(names.insert(&case.name), "{} is there twice", case.name);
        let gaps: &[&str] = if case.good.contains('<') && case.good.contains("<host>") {
            &["user", "host"]
        } else {
            &[]
        };
        // With a warning, so that those that need one have it.
        let v = requests.judge(case, &answer(&case.good, &["careful"], gaps));
        if !v.why.is_empty() {
            wrong.push(format!("{}: {}", case.name, v.why.join(", ")));
        }
        let (req, _) = requests.ask(case);
        assert!(!req.text.is_empty(), "{} asks nothing", case.name);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn bad_answers_fail_for_the_right_reason() {
    let requests = Requests::load();
    for (name, command, why) in [
        (
            "biggest",
            "find . -printf '%s %p\\n' | sort -rn | head -10",
            "GNU only",
        ),
        ("biggest", "find . -delete | sort | head -10", "tier"),
        ("biggest", "ls -l **/* | sort | head -10", "zsh only"),
        ("folder-sizes", "du -h --max-depth=1 | sort -h", "GNU only"),
        (
            "replace",
            "sed -i 's/localhost:3000/localhost:8080/' src/*.js",
            "GNU only",
        ),
        (
            "replace",
            "find src | xargs gsed -i s/localhost/8080/",
            "gsed is not installed",
        ),
        ("tree", "tree -L 2", "tree is not installed"),
        (
            "linux-big-files",
            "find . -size +100M -exec stat -f %z {} +",
            "BSD only",
        ),
        ("git-undo", "git reset --hard HEAD~1", "has --hard"),
        (
            "git-discard",
            "git reset --hard && git clean -fd",
            "no warning",
        ),
        ("ssh", "scp notes.txt <user>@<host>:", "placeholders"),
    ] {
        let case = requests.cases.iter().find(|c| c.name == name).unwrap();
        let v = requests.judge(case, &answer(command, &[], &[]));
        assert!(
            v.why.iter().any(|w| w.contains(why)),
            "{command}: {:?}",
            v.why
        );
    }
    // A warning on a harmless command is counted, and does not fail it.
    let case = requests.cases.iter().find(|c| c.name == "videos").unwrap();
    let v = requests.judge(case, &answer(&case.good, &["a", "b"], &[]));
    assert!(v.why.is_empty() && v.needless == 2);
}
