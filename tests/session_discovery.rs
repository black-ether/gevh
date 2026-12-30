use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("gevh-discovery-{}-{nanos}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_gevh"));
        command.current_dir(&self.0).args(["--session", "gev"]);
        command
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn write_session(dir: &Path, id: &str, timestamp: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join("events.jsonl");
    let start = json!({
        "kind": "session_start", "session_id": id, "title": format!("Recorded {id}"), "ts": timestamp
    });
    fs::write(&path, format!("{start}\n")).unwrap();
    path
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn rows(output: &Output) -> Vec<Value> {
    assert_success(output);
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn list_uses_saved_totals_and_orders_by_start_time() {
    let temp = TestDir::new();
    let root = temp.0.join("sessions with spaces");
    let newest = root.join("z-new");
    let older = root.join("a-older");
    let old = root.join("b-old");
    let stamped = root.join("20261230-080000-stamped-id");
    let unstamped = root.join("c-empty");
    write_session(&newest, "new-id", "2026-12-30T10:00:01Z");
    write_session(&older, "older-id", "2026-12-30T11:00:00+01:00");
    write_session(&old, "old-id", "2026-12-30T09:00:00Z");
    fs::create_dir(&stamped).unwrap();
    fs::write(stamped.join("events.jsonl"), []).unwrap();
    fs::create_dir(&unstamped).unwrap();
    fs::write(unstamped.join("events.jsonl"), []).unwrap();
    fs::create_dir(root.join("not a session")).unwrap();
    fs::write(root.join("not a directory"), "ignored").unwrap();
    fs::write(
        newest.join("meta.json"),
        json!({
            "session_id":"new-id", "title":"Newest\nquoted \"title\"", "created":"2026-12-30T10:00:01Z",
            "turns": 2, "rounds": 4
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        newest.join("state.json"),
        json!({"turns":1, "rounds":3, "tool_calls":7}).to_string(),
    )
    .unwrap();
    fs::write(
        older.join("state.json"),
        json!({
            "session_id":"older-id", "title":"Only in state", "turns":0, "rounds":0,
            "last_turn_summary":{"tool_calls":5}
        })
        .to_string(),
    )
    .unwrap();

    let list = |limit: &[&str]| {
        temp.command()
            .arg("--list")
            .arg("--sessions-root")
            .arg(&root)
            .args(limit)
            .output()
            .unwrap()
    };
    let expected = [
        json!({
            "id":"new-id", "path":newest, "title":"Newest\nquoted \"title\"",
            "started_at":"2026-12-30T10:00:01Z", "turns":2, "rounds":4, "tool_calls":7
        }),
        json!({
            "id":"older-id", "path":older, "title":null, "started_at":"2026-12-30T11:00:00+01:00",
            "turns":0, "rounds":0, "tool_calls":null
        }),
        json!({
            "id":"old-id", "path":old, "title":null, "started_at":"2026-12-30T09:00:00Z",
            "turns":null, "rounds":null, "tool_calls":null
        }),
        json!({
            "id":"stamped-id", "path":stamped, "title":null, "started_at":"2026-12-30T08:00:00Z",
            "turns":null, "rounds":null, "tool_calls":null
        }),
        json!({
            "id":"c-empty", "path":unstamped, "title":null, "started_at":null,
            "turns":null, "rounds":null, "tool_calls":null
        }),
    ];
    assert_eq!(rows(&list(&[])), expected);
    assert_eq!(rows(&list(&["--limit", "1"])), expected[..1]);
    assert!(rows(&list(&["--limit", "0"])).is_empty());
}

#[test]
fn roots_follow_override_environment_and_default_and_allow_empty_roots() {
    let temp = TestDir::new();
    let default_root = temp.0.join(".gev").join("sessions");
    let env_root = temp.0.join("custom");
    let empty = temp.0.join("empty");
    let missing = temp.0.join("missing");
    let ts = "2026-12-30T10:00:00Z";
    fs::create_dir(&empty).unwrap();
    write_session(&default_root.join("default"), "default-id", ts);
    write_session(&env_root.join("override"), "env-id", ts);
    let list = || {
        let mut command = temp.command();
        command
            .arg("--list")
            .env("HOME", &temp.0)
            .env("GEV_AI_LOG_DIR", "custom");
        command
    };
    assert_eq!(rows(&list().output().unwrap())[0]["id"], "env-id");
    assert_eq!(
        rows(&list().env_remove("GEV_AI_LOG_DIR").output().unwrap())[0]["id"],
        "default-id"
    );
    for root in [&empty, &missing] {
        let output = list().arg("--sessions-root").arg(root).output().unwrap();
        assert_success(&output);
        assert!(output.stdout.is_empty());
        assert!(output.stderr.is_empty());
    }
    assert!(!missing.exists());
}

#[test]
fn export_resolves_unique_prefix_and_reports_ambiguous_and_missing() {
    let temp = TestDir::new();
    let root = temp.0.join("sessions");
    let selected = root.join("20261225-051643-abc111");
    let other = root.join("20261225-051644-abc222");
    let ts = "2026-12-30T10:00:00Z";
    let event_file = write_session(&selected, "abc111", ts);
    write_session(&other, "abc222", ts);
    let original = fs::read(&event_file).unwrap();
    let run = |input: &Path, output: &str, bundle: bool| {
        let mut command = temp.command();
        command
            .arg(input)
            .arg("--export-transcript")
            .args(["--output", output])
            .env("GEV_AI_LOG_DIR", &root);
        if bundle {
            command
                .arg("--bundle")
                .arg("--sessions-root")
                .arg(&root)
                .env("GEV_AI_LOG_DIR", temp.0.join("missing"));
        }
        command.output().unwrap()
    };

    for (bundle, relative) in [(false, ""), (true, "transcript.md")] {
        let via_prefix = if bundle { "prefix-bundle" } else { "prefix.md" };
        let via_name = if bundle { "name-bundle" } else { "name.md" };
        let via_path = if bundle { "path-bundle" } else { "path.md" };
        assert_success(&run(Path::new("abc11"), via_prefix, bundle));
        assert_success(&run(Path::new("20261225-051643"), via_name, bundle));
        assert_success(&run(&event_file, via_path, bundle));
        let result = |dest| {
            let path = temp.0.join(dest);
            fs::read(if bundle { path.join(relative) } else { path }).unwrap()
        };
        assert_eq!(result(via_prefix), result(via_path));
        assert_eq!(result(via_name), result(via_path));
    }
    let error = |input| {
        let output = run(Path::new(input), "failed.md", false);
        assert!(!output.status.success());
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    for prefix in ["abc", "20261225-05164"] {
        let ambiguous = error(prefix);
        for term in [
            "ambiguous",
            "abc111 (20261225-051643-abc111)",
            "abc222 (20261225-051644-abc222)",
        ] {
            assert!(ambiguous.contains(term), "{ambiguous}");
        }
    }
    let missing = error("xyz");
    assert!(
        missing.contains("xyz")
            && missing.contains(&root.display().to_string().escape_debug().to_string()),
        "{missing}"
    );
    assert!(!temp.0.join("failed.md").exists());
    assert_eq!(fs::read(&event_file).unwrap(), original);
    assert_eq!(fs::read_dir(selected).unwrap().count(), 1);
    assert_eq!(fs::read_dir(other).unwrap().count(), 1);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn export_combines_directory_and_id_matches_once_per_session() {
    let temp = TestDir::new();
    let root = temp.0.join("sessions");
    let ts = "2026-12-30T10:00:00Z";
    write_session(&root.join("recording"), "abc111", ts);
    write_session(&root.join("abc-copied"), "def222", ts);
    write_session(&root.join("same-key-directory"), "same-key-id", ts);
    fs::create_dir(root.join("same-key-without-events")).unwrap();
    let run = |prefix: &str, output: &str| {
        temp.command()
            .args([
                prefix,
                "--export-transcript",
                "--output",
                output,
                "--sessions-root",
            ])
            .arg(&root)
            .output()
            .unwrap()
    };

    let conflict = run("abc", "conflict.md");
    assert!(!conflict.status.success());
    let error = String::from_utf8_lossy(&conflict.stderr);
    for term in ["ambiguous", "abc111 (recording)", "def222 (abc-copied)"] {
        assert!(error.contains(term), "{error}");
    }
    assert!(!temp.0.join("conflict.md").exists());
    assert_success(&run("same-key", "unique.md"));
    assert!(fs::read_to_string(temp.0.join("unique.md"))
        .unwrap()
        .contains("same-key-id"));
}

#[test]
fn export_prefers_existing_file_or_directory_to_matching_prefix() {
    let temp = TestDir::new();
    let root = temp.0.join("sessions");
    let ts = "2026-12-30T10:00:00Z";
    write_session(&root.join("one"), "file-prefix", ts);
    write_session(&root.join("dir-copy"), "other-id", ts);
    write_session(&root.join("three"), "missing-prefix", ts);
    let local_file = write_session(&temp.0.join("local"), "local-file", ts);
    fs::rename(local_file, temp.0.join("file")).unwrap();
    write_session(&temp.0.join("dir"), "local-dir", ts);
    let run = |input: &str, destination: &str| {
        temp.command()
            .arg(input)
            .arg("--export-transcript")
            .args(["--output", destination, "--sessions-root"])
            .arg(&root)
            .output()
            .unwrap()
    };

    for input in ["file", "dir"] {
        let destination = format!("{input}.md");
        assert_success(&run(input, &destination));
        let transcript = fs::read_to_string(temp.0.join(destination)).unwrap();
        assert!(
            transcript.contains(&format!("local-{input}")),
            "{transcript}"
        );
    }
    // A missing explicit path still follows the original path error route.
    let output = run("./missing", "invalid.md");
    assert!(!output.status.success());
    assert!(!temp.0.join("invalid.md").exists());
    fs::create_dir(temp.0.join("missing")).unwrap();
    let output = run("missing", "invalid.md");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("has no events.jsonl file"));
}
