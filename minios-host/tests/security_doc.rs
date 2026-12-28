//! Every defense in `SECURITY.md` names the test that attacks it, and that
//! test exists (D104). A defense cannot stay "tested" after its test is
//! gone or renamed.
use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Every Rust file of the project, outside build folders.
fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if name != "target" && !name.starts_with('.') {
                rust_files(&path, found);
            }
        } else if name.ends_with(".rs") {
            found.push(path);
        }
    }
}

/// The names of every test function in the project.
fn test_names() -> Vec<String> {
    let mut files = Vec::new();
    for dir in [
        "kernel",
        "loader",
        "minios-core",
        "minios-host",
        "minios-fat",
        "user",
    ] {
        rust_files(&root().join(dir), &mut files);
    }
    let mut names = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if line.trim() != "#[test]" {
                continue;
            }
            // The function follows its attributes.
            let after = lines[i + 1..]
                .iter()
                .find(|l| l.trim_start().starts_with("fn "));
            if let Some(f) = after {
                let name = f.trim_start()["fn ".len()..].split('(').next().unwrap();
                names.push(name.to_string());
            }
        }
    }
    names
}

struct Row {
    line: usize,
    text: String,
    status: Option<String>,
    tests: String,
}

/// Every row of every table in `SECURITY.md` that has a Tests column.
fn rows(doc: &str) -> Vec<Row> {
    let lines: Vec<&str> = doc.lines().collect();
    let mut rows = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let header = lines[i];
        let is_table = header.starts_with('|')
            && lines
                .get(i + 1)
                .is_some_and(|l| l.starts_with("|-") || l.starts_with("|--"));
        let cells = |l: &str| -> Vec<String> {
            l.trim()
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect()
        };
        if !is_table || !header.contains("| Tests |") {
            i += 1;
            continue;
        }
        let heads = cells(header);
        let tests_at = heads.iter().position(|h| h == "Tests").unwrap();
        let status_at = heads.iter().position(|h| h == "Status");
        i += 2;
        while i < lines.len() && lines[i].starts_with('|') {
            let row = cells(lines[i]);
            assert_eq!(
                row.len(),
                heads.len(),
                "line {}: wrong number of cells",
                i + 1
            );
            rows.push(Row {
                line: i + 1,
                text: row[0].clone(),
                status: status_at.map(|s| row[s].clone()),
                tests: row[tests_at].clone(),
            });
            i += 1;
        }
    }
    rows
}

/// What is wrong with the rows of `doc`, given the tests that exist.
fn problems(doc: &str, known: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for row in rows(doc) {
        if row.tests == "-" {
            // Only a defense not yet called tested may name no test. Rows
            // of the milestone tables (no Status column) are all claimed.
            match &row.status {
                Some(s) if !s.starts_with("Tested") => {}
                _ => problems.push(format!("line {}: {}: names no test", row.line, row.text)),
            }
            continue;
        }
        let names: Vec<&str> = row.tests.split('`').skip(1).step_by(2).collect();
        if names.is_empty() {
            problems.push(format!(
                "line {}: {}: no test in {:?}",
                row.line, row.text, row.tests
            ));
        }
        for name in names {
            if !known.iter().any(|k| k == name) {
                problems.push(format!(
                    "line {}: {}: no test called {name}",
                    row.line, row.text
                ));
            }
        }
    }
    problems
}

#[test]
fn every_tested_defense_names_tests_that_exist() {
    let doc = fs::read_to_string(root().join("SECURITY.md")).unwrap();
    let count = rows(&doc).len();
    assert!(count > 80, "only {count} rows found");
    let problems = problems(&doc, &test_names());
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_check_finds_tests_and_catches_missing_ones() {
    let known = test_names();
    assert!(
        known
            .iter()
            .any(|k| k == "every_tested_defense_names_tests_that_exist")
    );
    assert!(
        known.iter().any(|k| k == "read_bytes_are_wiped"),
        "kernel unit tests"
    );
    assert!(
        known.iter().any(|k| k == "paths_cannot_climb_or_cheat"),
        "disk reader tests"
    );
    let doc = "| # | Status | Tests |\n|---|---|---|\n\
               | X1 | Tested | `no_such_test` |\n\
               | X2 | Tested, partly | - |\n\
               | X3 | Gap | - |\n\
               | X4 | Tested | `read_bytes_are_wiped` |\n\
               \n| Attack | Tests |\n|---|---|\n| X5 | - |\n";
    let found = problems(doc, &known);
    assert_eq!(found.len(), 3, "{found:?}");
    for bad in ["X1", "X2", "X5"] {
        assert!(found.iter().any(|p| p.contains(bad)), "{bad}: {found:?}");
    }
}
