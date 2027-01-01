use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    command
}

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
        let mut command = hidden_command(env!("CARGO_BIN_EXE_gevh"));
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
            "turns":0, "rounds":0, "tool_calls":0
        }),
        json!({
            "id":"old-id", "path":old, "title":null, "started_at":"2026-12-30T09:00:00Z",
            "turns":null, "rounds":null, "tool_calls":0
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
fn list_counts_executions_from_recording_and_nulls_only_unavailable() {
    let temp = TestDir::new();
    let root = temp.0.join("sessions");
    let recorded = root.join("recorded");
    fs::create_dir_all(recorded.join("payloads")).unwrap();
    let events = [
        json!({"kind":"session_start","session_id":"recorded-id","ts":"2026-12-30T10:00:00Z"}),
        json!({"kind":"turn_start","session_id":"recorded-id","turn_id":1,"question":"Count","ts":"2026-12-30T10:00:01Z"}),
        json!({"kind":"request_end","session_id":"recorded-id","turn_id":1,"request_id":1,"response":"payloads/response.json","ts":"2026-12-30T10:00:02Z"}),
        json!({"kind":"retrieval","session_id":"recorded-id","turn_id":1,"request_id":1,"retrieval_id":1,"payload":"payloads/result.txt","ts":"2026-12-30T10:00:03Z"}),
    ];
    fs::write(
        recorded.join("events.jsonl"),
        events
            .iter()
            .map(|event| format!("{event}\n"))
            .collect::<String>(),
    )
    .unwrap();
    fs::write(
        recorded.join("payloads/response.json"),
        json!({
            "content":"Running two tools.",
            "native":{
                "finish_reason":"tool_calls",
                "tool_calls":[
                    {"provider_call_id":"a","ordinal":0,"name":"shell","arguments":"{}"},
                    {"provider_call_id":"b","ordinal":1,"name":"shell","arguments":"{}"}
                ]
            }
        })
        .to_string(),
    )
    .unwrap();
    fs::write(recorded.join("payloads/result.txt"), "result").unwrap();

    let unavailable = root.join("unavailable");
    fs::create_dir(&unavailable).unwrap();
    fs::write(unavailable.join("events.jsonl"), "not json\n").unwrap();

    let output = temp
        .command()
        .arg("--list")
        .arg("--sessions-root")
        .arg(&root)
        .output()
        .unwrap();
    let listed = rows(&output);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], "recorded-id");
    assert_eq!(listed[0]["tool_calls"], 3);
    assert_eq!(listed[1]["id"], "unavailable");
    assert_eq!(listed[1]["tool_calls"], Value::Null);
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

fn codex_command(temp: &TestDir) -> Command {
    let mut command = hidden_command(env!("CARGO_BIN_EXE_gevh"));
    command.current_dir(&temp.0).args(["--session", "codex"]);
    command
}

fn write_codex_rollout(path: &Path, rows: &[Value]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        path,
        rows.iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>(),
    )
    .unwrap();
}

#[test]
fn codex_list_is_recursive_newest_first_and_uses_recorded_title_cwd() {
    let temp = TestDir::new();
    let root = temp.0.join("sessions");
    let newest = root
        .join("2026")
        .join("12")
        .join("30")
        .join("rollout-2026-12-30T12-00-00-11111111-1111-1111-1111-111111111111.jsonl");
    let older = root
        .join("archive")
        .join("2026")
        .join("12")
        .join("29")
        .join("rollout-2026-12-29T12-00-00-22222222-2222-2222-2222-222222222222.jsonl");
    let long_title = "A very long first user message ".repeat(5);
    write_codex_rollout(
        &newest,
        &[
            json!({
                "type":"session_meta", "timestamp":"2026-12-30T12:00:00Z",
                "payload":{"id":"codex-new","session_id":"codex-new","timestamp":"2026-12-30T12:00:00Z","cwd":"/work/new"}
            }),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":long_title}]}}),
        ],
    );
    write_codex_rollout(
        &older,
        &[
            json!({
                "type":"session_meta", "timestamp":"2026-12-29T12:00:00Z",
                "payload":{"id":"codex-old","session_id":"codex-old"}
            }),
            json!({"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"No user prompt here."}]}}),
        ],
    );
    write_codex_rollout(&root.join("2026/12/31/rollout-empty.jsonl"), &[]);
    let list = |extra: &[&str]| {
        codex_command(&temp)
            .arg("--list")
            .arg("--sessions-root")
            .arg(&root)
            .args(extra)
            .output()
            .unwrap()
    };
    let listed = rows(&list(&[]));
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], "codex-new");
    assert_eq!(listed[0]["path"], json!(newest));
    assert_eq!(listed[0]["started_at"], "2026-12-30T12:00:00Z");
    assert_eq!(listed[0]["cwd"], "/work/new");
    let title = listed[0]["title"].as_str().unwrap();
    assert_eq!(title.chars().count(), 80);
    assert!(title.ends_with('…'));
    assert!(title.starts_with("A very long first user message"));
    assert_eq!(listed[1]["id"], "codex-old");
    assert_eq!(listed[1]["path"], json!(older));
    assert_eq!(listed[1]["title"], Value::Null);
    assert_eq!(listed[1]["started_at"], "2026-12-29T12:00:00Z");
    assert_eq!(listed[1]["cwd"], Value::Null);
    assert_eq!(rows(&list(&["--limit", "1"])), listed[..1]);
    assert!(rows(&list(&["--limit", "0"])).is_empty());

    let missing = temp.0.join("missing");
    let output = codex_command(&temp)
        .arg("--list")
        .arg("--sessions-root")
        .arg(&missing)
        .output()
        .unwrap();
    assert_success(&output);
    assert!(output.stdout.is_empty());

    let codex_home = temp.0.join("codex-home");
    write_codex_rollout(
        &codex_home
            .join("sessions")
            .join("2026")
            .join("12")
            .join("30")
            .join("rollout-2026-12-30T13-00-00-env.jsonl"),
        &[
            json!({
                "type":"session_meta", "timestamp":"2026-12-30T13:00:00Z",
                "payload":{"id":"env-id","session_id":"env-id"}
            }),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":"From environment"}}),
        ],
    );
    let env_output = codex_command(&temp)
        .arg("--list")
        .env("CODEX_HOME", &codex_home)
        .output()
        .unwrap();
    let env_rows = rows(&env_output);
    assert_eq!(env_rows.len(), 1);
    assert_eq!(env_rows[0]["id"], "env-id");
    assert_eq!(env_rows[0]["title"], "From environment");
}

#[test]
fn codex_export_resolves_id_and_rollout_filename_prefix_with_path_precedence() {
    let temp = TestDir::new();
    let root = temp.0.join("sessions");
    let first = root
        .join("2026")
        .join("12")
        .join("30")
        .join("rollout-2026-12-30T10-00-00-abc111.jsonl");
    let second = root
        .join("2026")
        .join("12")
        .join("31")
        .join("rollout-2026-12-31T10-00-00-abc222.jsonl");
    let rollout = |id: &str, text: &str| {
        [
            json!({"type":"session_meta","timestamp":"2026-12-30T10:00:00Z","payload":{"id":id,"session_id":id}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":text}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","content":format!("answer {id}")}}),
        ]
    };
    write_codex_rollout(&first, &rollout("abc111-full", "First request"));
    write_codex_rollout(&second, &rollout("abc222-full", "Second request"));

    let run = |input: &Path, destination: &str, bundle: bool| {
        let mut command = codex_command(&temp);
        command
            .arg(input)
            .arg("--export-transcript")
            .args(["--sessions-root"])
            .arg(&root)
            .arg("--output")
            .arg(destination);
        if bundle {
            command.arg("--bundle");
        }
        command.output().unwrap()
    };
    for bundle in [false, true] {
        let via_id = format!("id-{bundle}.out");
        let via_name = format!("name-{bundle}.out");
        let via_path = format!("path-{bundle}.out");
        assert_success(&run(Path::new("abc111"), &via_id, bundle));
        assert_success(&run(Path::new("rollout-2026-12-30T10"), &via_name, bundle));
        assert_success(&run(&first, &via_path, bundle));
        let read = |name: &str| {
            let path = temp.0.join(name);
            if bundle {
                let mut files = Vec::new();
                let mut stack = vec![path];
                while let Some(path) = stack.pop() {
                    if path.is_dir() {
                        for entry in fs::read_dir(&path).unwrap() {
                            stack.push(entry.unwrap().path());
                        }
                    } else {
                        let relative = path
                            .strip_prefix(temp.0.join(name))
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/");
                        files.push((relative, fs::read(path).unwrap()));
                    }
                }
                files.sort();
                files
            } else {
                vec![(String::new(), fs::read(path).unwrap())]
            }
        };
        assert_eq!(read(&via_id), read(&via_path));
        assert_eq!(read(&via_name), read(&via_path));
    }

    let local = temp.0.join("abc111");
    write_codex_rollout(
        &local,
        &[
            json!({"type":"session_meta","payload":{"id":"local-id","session_id":"local-id"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":"Local path wins"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":"Local answer"}}),
        ],
    );
    assert_success(&run(Path::new("abc111"), "local.md", false));
    let local_text = fs::read_to_string(temp.0.join("local.md")).unwrap();
    assert!(local_text.contains("Local path wins"), "{local_text}");
    assert!(local_text.contains("local-id"), "{local_text}");

    let ambiguous = run(Path::new("abc"), "ambiguous.md", false);
    assert!(!ambiguous.status.success());
    let error = String::from_utf8_lossy(&ambiguous.stderr);
    for term in [
        "ambiguous",
        "abc111-full (rollout-2026-12-30T10-00-00-abc111.jsonl)",
        "abc222-full (rollout-2026-12-31T10-00-00-abc222.jsonl)",
    ] {
        assert!(error.contains(term), "{error}");
    }
    assert!(!temp.0.join("ambiguous.md").exists());
    let missing = run(Path::new("zzz"), "missing.md", false);
    assert!(!missing.status.success());
    let error = String::from_utf8_lossy(&missing.stderr);
    assert!(
        error.contains("zzz")
            && error.contains(&root.display().to_string().escape_debug().to_string()),
        "{error}"
    );
}
