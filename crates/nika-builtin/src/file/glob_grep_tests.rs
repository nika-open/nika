// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The glob and grep tests of the file builtins — carved out of `file.rs` when
//! the left-out-directory report took the file past the 1500-line wall. A
//! child module of `file`, so the private helpers (`dropped_warning` ·
//! `split_pattern_root` · `simple_glob` · …) are reachable through `super::*`.

use nika_fs::TokioFs;
use nika_kernel_mock::MockFs;

use super::*;

/// The value-only door the glob tests read (the report is pinned through
/// the dispatcher, on a real tree).
async fn glob<F: FsReadDyn + FsListDyn + FsMetaDyn>(fs: &F, args: &Args) -> BuiltinOutcome {
    glob_reported(fs, &FsBoundary::unbounded(), args)
        .await
        .map(|globbed| globbed.paths)
}

fn args(v: serde_json::Value) -> Args {
    match v {
        serde_json::Value::Object(map) => map,
        other => panic!("test arg must be an object, got {other}"),
    }
}

#[tokio::test]
async fn grep_sorts_by_path_then_line() {
    let fs = MockFs::new()
        .with_file("proj/b.txt", "no\nTODO: two\n")
        .with_file("proj/a.txt", "TODO: one\n");
    let out = grep(
        &fs,
        &FsBoundary::unbounded(),
        &args(serde_json::json!({ "pattern": "TODO:", "path": "proj" })),
    )
    .await
    .expect("ok");
    let hits = out.as_array().expect("array");
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0]["path"], "proj/a.txt");
    assert_eq!(hits[0]["line"], 1);
    assert_eq!(hits[1]["path"], "proj/b.txt");
    assert_eq!(hits[1]["line"], 2);

    let bad = grep(
        &fs,
        &FsBoundary::unbounded(),
        &args(serde_json::json!({ "pattern": "(unclosed", "path": "proj" })),
    )
    .await;
    assert!(matches!(bad, Err(f) if f.code == "NIKA-BUILTIN-GREP-001"));
}

#[test]
fn dropped_warning_names_five_and_counts_the_rest() {
    assert!(
        dropped_warning("*.md", &[]).is_none(),
        "nothing left out, nothing said"
    );
    let one =
        dropped_warning("./items/*.md", &["./items/item-07.md".to_owned()]).expect("one directory");
    assert_eq!(
        one,
        "nika:glob returns files only · 1 directory also matched `./items/*.md` and was left out: ./items/item-07.md"
    );
    let many: Vec<String> = (1..=7).map(|i| format!("./d/{i}.md")).collect();
    let seven = dropped_warning("./d/*.md", &many).expect("seven directories");
    assert!(seven.starts_with("nika:glob returns files only · 7 directories also matched `./d/*.md` and were left out: ./d/1.md, ./d/2.md, ./d/3.md, ./d/4.md, ./d/5.md (+2 more)"), "{seven}");
    assert!(
        !seven.contains("./d/6.md"),
        "the sixth is counted, not named: {seven}"
    );
}

#[tokio::test]
async fn glob_sorts_and_excludes() {
    // Files keyed under "./" so the mock's root `.` finds them.
    let fs = MockFs::new()
        .with_file("./b.rs", "")
        .with_file("./a.rs", "")
        .with_file("./target/x.rs", "");
    let all = glob(&fs, &args(serde_json::json!({ "pattern": "**" })))
        .await
        .expect("ok");
    let names: Vec<&str> = all
        .as_array()
        .expect("array")
        .iter()
        .map(|v| v.as_str().expect("string"))
        .collect();
    assert_eq!(
        names,
        vec!["./a.rs", "./b.rs", "./target/x.rs"],
        "sorted lexicographically"
    );
    // The exclude predicate over the same tree drops target/.
    let filtered = glob(
        &fs,
        &args(serde_json::json!({ "pattern": "**", "exclude": ["**/target/**"] })),
    )
    .await
    .expect("ok");
    let kept: Vec<&str> = filtered
        .as_array()
        .expect("array")
        .iter()
        .map(|v| v.as_str().expect("string"))
        .collect();
    assert_eq!(kept, vec!["./a.rs", "./b.rs"]);
}

#[tokio::test]
async fn glob_applies_the_exclude_filter() {
    // Files keyed under "./" so the mock's root-prefix (root ".") finds
    // them; the exclude predicate drops the matching one.
    let fs = MockFs::new()
        .with_file("./keep.rs", "")
        .with_file("./drop.rs", "");
    let out = glob(
        &fs,
        &args(serde_json::json!({ "pattern": "**", "exclude": ["**drop**"] })),
    )
    .await
    .expect("ok");
    let paths: Vec<&str> = out
        .as_array()
        .expect("array")
        .iter()
        .map(|v| v.as_str().expect("string"))
        .collect();
    assert_eq!(paths, vec!["./keep.rs"], "drop.rs excluded");
}

#[tokio::test]
async fn glob_exclude_accepts_a_bare_string() {
    // The Finding #5 fix: a single-pattern `exclude:` string (the
    // natural one-pattern form) was silently dropped when only arrays
    // were read.
    let fs = MockFs::new()
        .with_file("./keep.rs", "")
        .with_file("./drop.rs", "");
    let out = glob(
        &fs,
        &args(serde_json::json!({ "pattern": "**", "exclude": "**drop**" })),
    )
    .await
    .expect("ok");
    let paths: Vec<&str> = out
        .as_array()
        .expect("array")
        .iter()
        .map(|v| v.as_str().expect("string"))
        .collect();
    assert_eq!(paths, vec!["./keep.rs"], "string exclude drops drop.rs");
}

#[tokio::test]
async fn glob_matches_an_absolute_pattern() {
    // F2 · the silent-empty footgun: an absolute pattern matching an
    // existing file used to return `[]` (the kernel matches the pattern
    // against cwd-relative paths · an absolute one never matched). Now
    // it re-roots at the literal dir prefix and matches.
    let fs = MockFs::new()
        .with_file("/tmp/x/file.txt", "")
        .with_file("/tmp/x/other.md", "")
        .with_file("/tmp/y/elsewhere.txt", "");

    // An exact absolute file path returns it.
    let exact = glob(
        &fs,
        &args(serde_json::json!({ "pattern": "/tmp/x/file.txt" })),
    )
    .await
    .expect("ok");
    assert_eq!(
        exact,
        serde_json::json!(["/tmp/x/file.txt"]),
        "an absolute file pattern matches it (was silently [])"
    );

    // An absolute glob pattern matches under its root only.
    let starred = glob(&fs, &args(serde_json::json!({ "pattern": "/tmp/x/*.txt" })))
        .await
        .expect("ok");
    assert_eq!(
        starred,
        serde_json::json!(["/tmp/x/file.txt"]),
        "absolute *.txt under /tmp/x — not /tmp/y"
    );

    // An absolute `**` recurses under its root.
    let recursive = glob(&fs, &args(serde_json::json!({ "pattern": "/tmp/**" })))
        .await
        .expect("ok");
    assert_eq!(
        recursive,
        serde_json::json!(["/tmp/x/file.txt", "/tmp/x/other.md", "/tmp/y/elsewhere.txt"]),
        "absolute /tmp/** spans both subtrees"
    );

    // An absolute no-match is a clean [] (not an error).
    let empty = glob(
        &fs,
        &args(serde_json::json!({ "pattern": "/tmp/x/nope.zip" })),
    )
    .await
    .expect("ok");
    assert_eq!(empty, serde_json::json!([]), "absolute no-match is []");
}

#[tokio::test]
async fn glob_relative_patterns_still_work() {
    // The F2 fix must not regress the relative (cwd-rooted) path.
    let fs = MockFs::new()
        .with_file("./a.rs", "")
        .with_file("./b.rs", "");
    let out = glob(&fs, &args(serde_json::json!({ "pattern": "**" })))
        .await
        .expect("ok");
    assert_eq!(out, serde_json::json!(["./a.rs", "./b.rs"]));
}

#[test]
fn split_pattern_root_relative_vs_absolute() {
    // Relative → the literal directory prefix, `./`-prefixed (the walk
    // AND the permits gate anchor at the directory the author named —
    // a scoped boundary accepts a scoped glob) · returned paths keep
    // the historical `./…` byte shape.
    assert_eq!(
        split_pattern_root("src/**/*.rs"),
        ("./src".into(), "**/*.rs")
    );
    assert_eq!(split_pattern_root("**"), (".".into(), "**"));
    assert_eq!(
        split_pattern_root("hiring/inbox/*.md"),
        ("./hiring/inbox".into(), "*.md")
    );
    // A leading `./` is stripped from the MATCH pattern — the walker
    // matches root-relative paths (no `./`), so `./**/*.rs` MUST behave
    // as `**/*.rs` (the spec example uses the `./` form; keeping it
    // returned a silent empty match).
    assert_eq!(split_pattern_root("./**/*.rs"), (".".into(), "**/*.rs"));
    assert_eq!(split_pattern_root("./src/*.rs"), ("./src".into(), "*.rs"));
    assert_eq!(split_pattern_root("./file.txt"), (".".into(), "file.txt"));
    // No meta char at all — the whole relative path is literal: walk its
    // parent, match its name.
    assert_eq!(
        split_pattern_root("docs/guide.md"),
        ("./docs".into(), "guide.md")
    );
    // Absolute exact file → the parent dir + the file name.
    assert_eq!(
        split_pattern_root("/tmp/x/file.txt"),
        ("/tmp/x".into(), "file.txt")
    );
    // Absolute with a meta char → split at the last `/` before it.
    assert_eq!(
        split_pattern_root("/data/**/*.rs"),
        ("/data".into(), "**/*.rs")
    );
    assert_eq!(split_pattern_root("/var/*.log"), ("/var".into(), "*.log"));
    // A meta char in the first segment after root → walk from `/`.
    assert_eq!(split_pattern_root("/*.txt"), ("/".into(), "*.txt"));
    // A bare absolute file under root → (`/`, name).
    assert_eq!(split_pattern_root("/hosts"), ("/".into(), "hosts"));
    // The public root accessor agrees.
    assert_eq!(glob_walk_root("/tmp/x/file.txt"), "/tmp/x");
    assert_eq!(glob_walk_root("rel/**"), "./rel");
}

#[test]
fn exclude_patterns_reads_string_or_array() {
    let none = exclude_patterns(&args(serde_json::json!({})));
    assert!(none.is_empty(), "absent exclude = empty");
    let one = exclude_patterns(&args(serde_json::json!({ "exclude": "**/target/**" })));
    assert_eq!(
        one,
        vec!["**/target/**".to_owned()],
        "bare string → one pattern"
    );
    let many = exclude_patterns(&args(
        serde_json::json!({ "exclude": ["**/target/**", "*.tmp"] }),
    ));
    assert_eq!(many, vec!["**/target/**".to_owned(), "*.tmp".to_owned()]);
}

#[test]
fn simple_glob_star_vs_doublestar() {
    assert!(simple_glob("**/target/**", "a/target/x"));
    assert!(simple_glob("*.rs", "lib.rs"));
    assert!(!simple_glob("*.rs", "a/lib.rs"), "single * stops at /");
    assert!(simple_glob("**/*.rs", "a/b/lib.rs"));
    // The literal-char branch: a non-matching char fails (kills the
    // `t[0] == c && …` mutant), an exact match passes.
    assert!(simple_glob("abc", "abc"));
    assert!(!simple_glob("abc", "abd"));
    assert!(!simple_glob("abc", "ab"), "pattern longer than text");
    // The `*`-then-recurse branch (kills the `!t.is_empty() && t[0] != b'/'`
    // mutant): `a*c` matches `axc` but a `/` between stops it.
    assert!(simple_glob("a*c", "axc"));
    assert!(!simple_glob("a*c", "a/c"), "* cannot swallow /");
    assert!(simple_glob("a*c", "ac"), "* matches empty");
    // ** crosses / (kills the doublestar-vs-star confusion).
    assert!(simple_glob("a**c", "a/x/c"));
    // Empty pattern matches only empty text.
    assert!(simple_glob("", ""));
    assert!(!simple_glob("", "x"));
    // Trailing-star edge: matches through to the end.
    assert!(simple_glob("a*", "abc"));
    assert!(simple_glob("a**", "a/b/c"));
}

// ── Gate 6 · property test (crate spec §5 · glob determinism) ───────

/// The pre-DP recursive matcher — the semantic REFERENCE the
/// iterative rewrite must agree with (kept test-only; exponential
/// on adversarial input, harmless at proptest's small bounds).
fn naive_glob(p: &[u8], t: &[u8]) -> bool {
    match p.first() {
        None => t.is_empty(),
        Some(b'*') if p.get(1) == Some(&b'*') => {
            naive_glob(&p[2..], t) || (!t.is_empty() && naive_glob(p, &t[1..]))
        }
        Some(b'*') => {
            naive_glob(&p[1..], t) || (!t.is_empty() && t[0] != b'/' && naive_glob(p, &t[1..]))
        }
        Some(&c) => !t.is_empty() && t[0] == c && naive_glob(&p[1..], &t[1..]),
    }
}

proptest::proptest! {
    /// The DP matcher is EXTENSIONALLY EQUAL to the recursive
    /// reference over the full small-input space (both star forms ·
    /// separators · literals).
    #[test]
    fn dp_glob_agrees_with_the_recursive_reference(
        pattern in "[ab/*]{0,8}",
        text in "[ab/]{0,10}",
    ) {
        proptest::prop_assert_eq!(
            simple_glob(&pattern, &text),
            naive_glob(pattern.as_bytes(), text.as_bytes()),
            "pattern={:?} text={:?}", pattern, text
        );
    }
}

#[test]
fn simple_glob_is_polynomial_on_adversarial_patterns() {
    // The classic exponential-backtracking killer: many stars against
    // a long non-matching text. COMPLETION is the proof — a
    // backtracking matcher faces ~2^12 branch points over 2 000
    // chars (≈10³⁶ operations · never finishes), the DP answers in
    // ~52k cells. No wall-clock assertion: timing oracles trip under
    // full-workspace CPU contention (observed: this test red in the
    // 34-crate run, green in isolation) while the algorithmic
    // property they meant to pin is load-independent — the test
    // harness timeout is the hang backstop.
    let pattern = "*a*a*a*a*a*a*a*a*a*a*a*a*b";
    let text = "a".repeat(2_000);
    assert!(!simple_glob(pattern, &text));
    // A leading ** against a long text — linear-ish, no stack risk.
    let long = "x".repeat(100_000);
    assert!(!simple_glob("**Y", &long));
    assert!(simple_glob("**x", &long));
}

#[tokio::test]
async fn grep_on_a_file_path_searches_that_one_file() {
    // #1576 · a `path:` naming a FILE used to die at run (ENOTDIR, then
    // the "must be a directory" contract) after a green check. It now
    // searches exactly that file. Proven on the REAL fs — MockFs is a
    // HashMap and never raised ENOTDIR, so only TokioFs shows the walk
    // is no longer attempted on a file.
    use nika_fs::TokioFs;
    let dir = std::env::temp_dir().join(format!(
        "nika-grep-enotdir-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).expect("scratch");
    let file = dir.join("a.txt");
    std::fs::write(&file, b"hello\n").expect("write");
    let out = grep(
        &TokioFs,
        &FsBoundary::unbounded(),
        &args(serde_json::json!({
            "pattern": "hello", "path": file.to_string_lossy()
        })),
    )
    .await;
    let hits = out.expect("a file path is a one-file search");
    assert_eq!(
        hits,
        serde_json::json!([{ "path": file.to_string_lossy(), "line": 1, "match": "hello" }]),
        "the one file is searched, nothing else"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn grep_honors_a_single_file_grant_and_still_refuses_the_directory() {
    // #1577 · least privilege for « grep this one file » is the file grant
    // + the file path — nothing wider. The directory path under the same
    // tight grant stays refused (the walk would open siblings the grant
    // never named), so the narrow spelling is the only green one.
    let fs = MockFs::new()
        .with_file("data/note.md", "NIKA lives here\nplain line\n")
        .with_file("data/sibling.md", "NIKA too\n");
    let boundary = FsBoundary::declared(vec!["data/note.md".to_owned()], Vec::new());
    let hits = grep(
        &fs,
        &boundary,
        &args(serde_json::json!({ "pattern": "NIKA", "path": "data/note.md" })),
    )
    .await
    .expect("the granted file is searchable");
    assert_eq!(
        hits,
        serde_json::json!([{ "path": "data/note.md", "line": 1, "match": "NIKA lives here" }])
    );
    let walk = grep(
        &fs,
        &boundary,
        &args(serde_json::json!({ "pattern": "NIKA", "path": "data" })),
    )
    .await;
    assert!(
        walk.is_err(),
        "a tree walk under a one-file grant reaches an ungranted sibling: {walk:?}"
    );
}

fn finite_words(alphabet: &[u8], maximum_length: usize) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut frontier = vec![String::new()];
    for _ in 0..maximum_length {
        let mut next = Vec::with_capacity(frontier.len() * alphabet.len());
        for prefix in frontier {
            for byte in alphabet {
                let mut word = prefix.clone();
                word.push(char::from(*byte));
                next.push(word);
            }
        }
        words.extend(next.iter().cloned());
        frontier = next;
    }
    words
}

const MANUAL_CASES: [(&str, &str, bool); 20] = [
    ("", "", true),
    ("", "a", false),
    ("*", "", true),
    ("*", "a", true),
    ("*", "a/b", false),
    ("**", "a/b", true),
    ("a*c", "ac", true),
    ("a*c", "a/c", false),
    ("a**c", "a/c", true),
    ("**/target/**", "target/x", false),
    ("**/target/**", "./target/x", true),
    ("?", "a", false),
    ("?", "?", true),
    ("[ab]", "a", false),
    ("[ab]", "[ab]", true),
    ("*é*", "réel", true),
    ("*é*", "ré/el", false),
    ("**é**", "ré/el", true),
    ("**", "", true),
    ("a***c", "a/b/c", true),
];

#[test]
fn manual_glob_exclusions_preserve_byte_grammar() {
    for (pattern, text, expected) in MANUAL_CASES {
        assert_eq!(
            simple_glob(pattern, text),
            expected,
            "pattern={pattern:?}, text={text:?}"
        );
    }
}

#[test]
fn exhaustive_glob_exclusions_match_existing_oracle() {
    let patterns = finite_words(b"a/*", 4);
    let texts = finite_words(b"ab/", 5);
    assert_eq!(patterns.len() * texts.len(), 44_044);
    for pattern in &patterns {
        for text in &texts {
            assert_eq!(
                simple_glob(pattern, text),
                naive_glob(pattern.as_bytes(), text.as_bytes()),
                "pattern={pattern:?}, text={text:?}"
            );
        }
    }
}

/// A project holding a state folder: `./a.txt` beside `./.nika/state/me/x`.
fn project_with_a_state_folder() -> MockFs {
    MockFs::new()
        .with_file("./a.txt", "TODO: plain\n")
        .with_file("./.nika/state/me/x", "TODO: kept\n")
}

/// The paths of a grep's hits, in order.
fn hit_paths(out: &serde_json::Value) -> Vec<String> {
    let hits = out.as_array().expect("array");
    hits.iter()
        .filter_map(|hit| hit["path"].as_str().map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn a_project_wide_grep_leaves_a_state_folder_out_without_a_word() {
    // Spec 10 §The state folder: a wide glob never reaches into a state folder, so the walk
    // skips it and the grep succeeds on the rest.
    let fs = project_with_a_state_folder();
    let wide = FsBoundary::declared(vec!["./**".to_owned()], Vec::new());
    let out = grep(
        &fs,
        &wide,
        &args(serde_json::json!({ "pattern": "TODO:", "path": "." })),
    )
    .await
    .expect("the walk succeeds");
    assert_eq!(hit_paths(&out), ["./a.txt"]);
}

#[tokio::test]
async fn a_grep_under_the_grant_that_names_the_state_folder_reaches_it() {
    let fs = project_with_a_state_folder();
    let own = FsBoundary::declared(vec!["./.nika/state/me/**".to_owned()], Vec::new());
    let out = grep(
        &fs,
        &own,
        &args(serde_json::json!({ "pattern": "TODO:", "path": "./.nika/state/me" })),
    )
    .await
    .expect("the own folder is granted");
    assert_eq!(hit_paths(&out), ["./.nika/state/me/x"]);
}

#[tokio::test]
async fn a_project_wide_glob_leaves_a_state_folder_out_without_a_word() {
    let fs = project_with_a_state_folder();
    let wide = FsBoundary::declared(vec!["./**".to_owned()], Vec::new());
    let globbed = glob_reported(&fs, &wide, &args(serde_json::json!({ "pattern": "**" })))
        .await
        .expect("the walk succeeds");
    assert_eq!(globbed.paths, serde_json::json!(["./a.txt"]));
    assert!(globbed.warning.is_none(), "{:?}", globbed.warning);
    let own = FsBoundary::declared(vec!["./.nika/state/me/**".to_owned()], Vec::new());
    let globbed = glob_reported(
        &fs,
        &own,
        &args(serde_json::json!({ "pattern": "./.nika/state/me/*" })),
    )
    .await
    .expect("a walk rooted in the folder");
    assert_eq!(globbed.paths, serde_json::json!(["./.nika/state/me/x"]));
}

/// A project on disk: a hidden folder beside the visible one, and files no UTF-8 search reads.
fn project_with_hidden_folders() -> std::path::PathBuf {
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("nika-skipped-{}-{at}", std::process::id()));
    for (path, bytes) in [
        ("app.yml", &b"a: 1\n"[..]),
        ("docs/b.yml", b"a: 2\n"),
        (".github/workflows/ci.yml", b"a: 3\n"),
        ("docs/.cache/c.yml", b"a: 4\n"),
        (".git/config.yml", b"a: 5\n"),
        (".nika/runs/r.yml", b"a: 6\n"),
        ("docs/latin1.csv", b"caf\xe9\n"),
        ("docs/photo.png", b"\x89PNG\x00\x00"),
    ] {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("folders");
        std::fs::write(file, bytes).expect("a file");
    }
    dir
}

/// #2440 · a job that audits a repository's workflows reported « nothing found » on a folder it
/// never entered: the value is the same, and the warning names the folder and the way in.
#[tokio::test]
async fn a_glob_says_which_hidden_folders_it_did_not_enter() {
    let dir = project_with_hidden_folders();
    let at = |path: &str| dir.join(path).to_string_lossy().into_owned();
    let glob = |args: serde_json::Value| async move {
        glob_reported(&TokioFs, &FsBoundary::unbounded(), &self::args(args))
            .await
            .expect("the walk succeeds")
    };
    let found = glob(serde_json::json!({ "pattern": at("**/*.yml") })).await;
    assert_eq!(
        found.paths,
        serde_json::json!([at("app.yml"), at("docs/b.yml")])
    );
    let said = found.warning.expect("a warning");
    assert!(
        said.contains("2 folders were skipped")
            && said.contains(&at(".github"))
            && said.contains(&at("docs/.cache"))
            && said.contains(&format!("`{}/**`", at(".github"))),
        "{said}"
    );
    assert!(
        !said.contains("/.git,") && !said.contains(".nika"),
        "{said}"
    );
    // The way in it names reads the folder.
    let inside = glob(serde_json::json!({ "pattern": at(".github/**/*.yml") })).await;
    assert_eq!(
        inside.paths,
        serde_json::json!([at(".github/workflows/ci.yml")])
    );
    assert_eq!(inside.warning, None);
    // A pattern that could match nothing in a hidden folder says nothing of it, and an
    // exclusion is the author's own.
    for elsewhere in ["*.yml", "docs/*.yml", "docs/{b,c}.yml"] {
        let quiet = glob(serde_json::json!({ "pattern": at(elsewhere) })).await;
        assert_eq!(quiet.warning, None, "{elsewhere}");
    }
    let excluded = glob(serde_json::json!({
        "pattern": at("**/*.yml"), "exclude": ["**/.github/**", "**/.cache"]
    }))
    .await;
    assert_eq!(excluded.warning, None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #2440 · a search of old documents says which files it could not read as text.
#[tokio::test]
async fn a_grep_says_which_files_it_did_not_search() {
    let dir = project_with_hidden_folders();
    let at = |path: &str| dir.join(path).to_string_lossy().into_owned();
    let grep = |path: String| async move {
        super::grep_reported(
            &TokioFs,
            &FsBoundary::unbounded(),
            &args(serde_json::json!({ "pattern": "a: |caf", "path": path })),
        )
        .await
        .expect("the search succeeds")
    };
    let found = grep(dir.to_string_lossy().into_owned()).await;
    assert_eq!(hit_paths(&found.hits), [at("app.yml"), at("docs/b.yml")]);
    let said = found.warning.expect("a warning");
    for part in [
        "2 files were skipped".to_owned(),
        format!("1 in another encoding ({})", at("docs/latin1.csv")),
        format!("1 binary ({})", at("docs/photo.png")),
        "2 folders were skipped".to_owned(),
        format!("`path: {}`", at(".github")),
    ] {
        assert!(said.contains(&part), "{part} — {said}");
    }
    let inside = grep(at(".github")).await;
    assert_eq!(hit_paths(&inside.hits), [at(".github/workflows/ci.yml")]);
    assert_eq!(inside.warning, None);
    // The one file named is searched, or said.
    let one = grep(at("docs/latin1.csv")).await;
    assert_eq!(one.hits, serde_json::json!([]));
    assert!(
        one.warning
            .expect("a warning")
            .contains("1 file was skipped")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// #2581 · braces in the folder a pattern starts from are part of its name. What is walked and
/// found stays as it is. A glob that finds no such folder says so, and says it nowhere else.
#[tokio::test]
async fn a_glob_with_no_folder_to_start_from_says_that_its_name_keeps_the_braces() {
    let dir = project_with_hidden_folders();
    std::fs::create_dir_all(dir.join("docs/{{slug}}")).expect("a folder");
    std::fs::write(dir.join("docs/{{slug}}/d.yml"), "a: 7\n").expect("a file");
    let at = |path: &str| dir.join(path).to_string_lossy().into_owned();
    let says = |folder: &str| {
        format!(
            "nika:glob found no folder `{}` · braces choose between file names, never between the \
             folders a search starts from: for several folders, write one nika:glob per folder",
            at(folder)
        )
    };
    for (pattern, found, folder) in [
        ("{docs,app}/*.yml", None, Some("{docs,app}")),
        ("docs/{{slug}}/*.yml", Some("docs/{{slug}}/d.yml"), None),
        ("docs/{{name}}/*.yml", None, Some("docs/{{name}}")),
        // The folder is there and holds no such file; or it is not, and has no braces.
        ("docs/{{slug}}/*.md", None, None),
        ("gone/*.yml", None, None),
        // Read as a pattern: in a file name, and in any part after the first sign.
        ("docs/{a,b}.yml", Some("docs/b.yml"), None),
        ("docs/{x,y}.yml", None, None),
        ("d*/{b,c}.yml", Some("docs/b.yml"), None),
    ] {
        let asked = args(serde_json::json!({ "pattern": at(pattern) }));
        let globbed = glob_reported(&TokioFs, &FsBoundary::unbounded(), &asked)
            .await
            .expect("the walk succeeds");
        let found: Vec<String> = found.map(at).into_iter().collect();
        assert_eq!(globbed.paths, serde_json::json!(found), "{pattern}");
        assert_eq!(globbed.warning, folder.map(says), "{pattern}");
    }
    let grep = |pattern: &'static str, path: String| async move {
        let asked = args(serde_json::json!({ "pattern": pattern, "path": path }));
        super::grep_reported(&TokioFs, &FsBoundary::unbounded(), &asked).await
    };
    // `nika:grep` starts from the folder it is given: no line matches, and that is all.
    let none = grep("absent", at("docs/{{slug}}")).await.expect("a walk");
    assert_eq!(none.hits, serde_json::json!([]));
    assert_eq!(none.warning, None);
    let some = grep("a: 7", at("docs/{{slug}}")).await.expect("a walk");
    assert_eq!(hit_paths(&some.hits), [at("docs/{{slug}}/d.yml")]);
    assert_eq!(some.warning, None);
    // A search of a folder that is not there fails, and names it.
    let gone = grep("a: 1", at("{docs,app}")).await;
    assert!(
        matches!(&gone, Err(f) if f.code == "NIKA-BUILTIN-GREP-001"
            && f.message.contains("{docs,app}")),
        "a missing folder answers with a refusal"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// #2440 · a hidden folder is named only when the pattern could have matched inside it.
#[test]
fn a_pattern_reaches_a_hidden_folder_part_by_part() {
    let reaches =
        |pattern: &str, folder: &str| super::skipped::may_hold_a_match(pattern, Path::new(folder));
    for (pattern, folder) in [
        ("**/*.yml", ".github"),
        ("**/*.yml", "docs/.cache"),
        ("docs/**", "docs/.cache"),
        ("*/*.yml", ".github"),
        ("*/.cache/*.yml", "docs/.cache"),
        ("{docs/a,.github}/*.yml", ".github"),
    ] {
        assert!(reaches(pattern, folder), "{pattern} in {folder}");
    }
    for (pattern, folder) in [
        ("*.yml", ".github"),
        ("docs/*.yml", ".github"),
        ("docs/*.yml", "docs/.cache"),
        ("docs/**", ".github"),
        ("*/.cache/*.yml", "docs/.other"),
    ] {
        assert!(!reaches(pattern, folder), "{pattern} in {folder}");
    }
}
