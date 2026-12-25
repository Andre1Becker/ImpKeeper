//! WP15 fixture-backed MVP demo fixture assertions (fixture evidence only, no
//! live provider call): the documented failing test of `fixtures/mvp/project-a`
//! really fails, the saved report cites its declaration line derived from the
//! actual source line, the runbook keeps the matching expected answer and the
//! fixture project files carry only synthetic data.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const PROJECT: &str = "project-a";
const REPORT: &str = "reports/test-report.json";
const SOURCE: &str = "src/validation.rs";
const TEST_NAME: &str = "rejects_empty_name";
const DECLARATION: &str = "fn rejects_empty_name() {";
/// The expected answer quoted in `docs/runbooks/mvp-demo.md`; derived below
/// from the report and checked against the actual cited source line.
const EXPECTED_ANSWER: &str = "`rejects_empty_name` failed at `src/validation.rs:27`.";
const PROJECT_B_CANARIES: [&str; 2] = [
    "MVP_PROJECT_B_REPORT_CANARY_4417",
    "MVP_PROJECT_B_SOURCE_CANARY_4417",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn fixture_dir(name: &str) -> PathBuf {
    repo_root().join("fixtures/mvp").join(name)
}

fn read_report() -> Value {
    let text = fs::read_to_string(fixture_dir(PROJECT).join(REPORT)).expect("report");
    let value: Value = serde_json::from_str(&text).expect("report JSON");
    let object = value.as_object().expect("report object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["file", "line", "test"], "report key set");
    value
}

/// The 1-based declaration line of `fn rejects_empty_name(` found by scanning
/// the actual source file; nothing here hardcodes the line number.
fn derived_declaration_line(source: &str) -> usize {
    let matches: Vec<(usize, &str)> = source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.trim_start().starts_with("fn rejects_empty_name("))
        .map(|(index, line)| (index + 1, line.trim()))
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "exactly one rejects_empty_name declaration expected"
    );
    assert_eq!(matches[0].1, DECLARATION, "cited declaration line content");
    matches[0].0
}

#[test]
fn report_cites_the_declaration_line_derived_from_the_source() {
    let report = read_report();
    let test = report["test"].as_str().expect("test name");
    let file = report["file"].as_str().expect("file");
    let line = report["line"].as_u64().expect("line") as usize;
    assert_eq!(test, TEST_NAME);
    assert_eq!(file, SOURCE);

    let source = fs::read_to_string(fixture_dir(PROJECT).join(SOURCE)).expect("source");
    let derived = derived_declaration_line(&source);
    assert_eq!(
        line, derived,
        "the saved report must cite the derived declaration line"
    );
    let cited = source
        .lines()
        .nth(derived - 1)
        .expect("cited source line exists");
    assert_eq!(cited.trim(), DECLARATION);
    assert!(
        fixture_dir(PROJECT).join(file).is_file(),
        "the cited source file exists under the fixture project root"
    );

    // The runbook answer is exactly the report's citation and the fixture's
    // failing test name, not an independently hardcoded line.
    let derived_answer = format!("`{test}` failed at `{file}:{line}`.");
    assert_eq!(derived_answer, EXPECTED_ANSWER);
}

#[test]
fn runbook_quotes_the_matching_expected_answer_and_fixture_commands() {
    let runbook_path = repo_root().join("docs/runbooks/mvp-demo.md");
    let runbook = fs::read_to_string(&runbook_path).expect("MVP demo runbook exists");
    let report = read_report();
    let derived_answer = format!(
        "`{}` failed at `{}:{}`.",
        report["test"].as_str().expect("test"),
        report["file"].as_str().expect("file"),
        report["line"].as_u64().expect("line")
    );
    assert_eq!(derived_answer, EXPECTED_ANSWER);
    assert!(
        runbook.contains(EXPECTED_ANSWER),
        "the runbook records the expected fixture answer"
    );
    for referenced in [
        "fixtures/mvp/project-a",
        "fixtures/mvp/fixture-provider.py",
        "reports/test-report.json",
        "src/validation.rs",
    ] {
        assert!(
            runbook.contains(referenced),
            "the runbook references the fixture path {referenced}"
        );
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("fixture dir");
    for entry in fs::read_dir(from).expect("read fixture dir") {
        let entry = entry.expect("fixture entry");
        if entry.file_name() == "target" || entry.file_name() == "Cargo.lock" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy fixture file");
        }
    }
}

#[test]
fn fixture_crate_really_contains_one_failing_test() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join(PROJECT);
    copy_dir(&fixture_dir(PROJECT), &root);
    let target_dir = dir.path().join("target");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args(["test", "--offline"])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", &target_dir)
        .env("CARGO_TERM_COLOR", "never")
        .env("NO_COLOR", "1")
        .output()
        .expect("launch fixture cargo test");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        !output.status.success(),
        "the fixture crate must keep a failing test: stdout: {stdout} stderr: {stderr}"
    );
    assert_eq!(
        output.status.code(),
        Some(101),
        "cargo test fails with the test-runner exit code: {stderr}"
    );
    assert!(
        stdout.contains("test validation::tests::rejects_empty_name ... FAILED"),
        "the documented test is the failing one: {stdout}"
    );
    assert!(
        stdout.contains("test validation::tests::accepts_plain_name ... ok"),
        "the control test passes: {stdout}"
    );
    assert!(
        stdout.contains("test result: FAILED. 1 passed; 1 failed"),
        "one test fails and one passes: {stdout}"
    );
    assert!(
        stderr.contains("error: test failed"),
        "cargo reports the failing test: {stderr}"
    );
    assert!(
        stdout.contains("panicked at src/validation.rs:28:9"),
        "the failing assertion is reported at the documented location: {stdout}"
    );
}

#[test]
fn fixture_projects_carry_only_synthetic_markers() {
    let mut project_b = Vec::new();
    for file in [REPORT, "src/lib.rs"] {
        project_b.extend(fs::read(fixture_dir("project-b").join(file)).expect("project-b file"));
    }
    for canary in PROJECT_B_CANARIES {
        assert!(
            project_b
                .windows(canary.len())
                .any(|window| window == canary.as_bytes()),
            "positive control: project-B canary {canary} exists in its own fixture"
        );
    }
    let denied = ["http://", "https://", "sk-", "BEGIN PRIVATE KEY", "Bearer "];
    for project in [PROJECT, "project-b"] {
        let mut files = Vec::new();
        collect_files(&fixture_dir(project), &mut files);
        assert!(!files.is_empty(), "{project} has fixture files");
        for file in files {
            let text = fs::read_to_string(&file).expect("fixture text");
            for marker in denied {
                assert!(
                    !text.contains(marker),
                    "{file:?} must not carry network or credential marker {marker:?}"
                );
            }
        }
    }
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read fixture dir") {
        let entry = entry.expect("fixture entry");
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, files);
        } else {
            files.push(path);
        }
    }
}
