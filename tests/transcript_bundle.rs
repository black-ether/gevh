use gevh::session::{bundle, import};
use pulldown_cmark::{Event, Parser, Tag};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("gevh-bundle-{}-{nanos}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn golden_gev_bundle_links_index_and_evidence() {
    let source = Path::new("tests/fixtures/gev/bundle");
    let recording = source.join("events.jsonl");
    let session = import("gev", &recording).unwrap();
    let bundle = bundle::render(&session, &recording);
    let temp = TestDir::new();
    let output = bundle.write_new(&temp.0.join("bundle")).unwrap();

    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    let golden = fs::read_to_string(source.join("transcript.golden.md")).unwrap();
    assert_eq!(transcript, golden.replace("\r\n", "\n"));
    assert!(transcript.contains("\u{f007} **User:**"));
    assert!(transcript.contains("\u{f4be} **Agent:**"));
    let mut link_count = 0;
    for event in Parser::new(&transcript) {
        if let Event::Start(Tag::Link { dest_url, .. }) = event {
            assert!(!dest_url.contains('\\'));
            let relative = Path::new(dest_url.as_ref());
            assert!(!relative.is_absolute());
            assert!(output.join(relative).is_file(), "{dest_url}");
            link_count += 1;
        }
    }
    assert_eq!(link_count, 9);

    let manifest = json_file(&output.join("manifest.json"));
    assert_eq!(manifest["schema"], "transcript-bundle/0");
    assert_eq!(manifest["session"], "bundle-fixture");
    assert_eq!(manifest["harness"], "gev");
    assert_eq!(manifest["title"], "Fixture bundle");
    assert_eq!(
        manifest["inline_limits"],
        json!({"command_chars":60,"command_lines":1,"result_chars":600,"result_lines":3})
    );
    let items = manifest["items"].as_array().unwrap();
    assert_eq!(items.len(), bundle.files().len() - 2);
    for (path, bytes) in bundle
        .files()
        .iter()
        .filter(|(path, _)| !matches!(path.as_str(), "transcript.md" | "manifest.json"))
    {
        let item = items
            .iter()
            .find(|item| item["path"].as_str() == Some(path))
            .unwrap();
        assert_eq!(&fs::read(output.join(path)).unwrap(), bytes);
        assert_eq!(item["bytes"], bytes.len());
        assert_eq!(
            item["lines"],
            std::str::from_utf8(bytes).unwrap().lines().count()
        );
        assert_eq!(item["sha256"], format!("{:x}", Sha256::digest(bytes)));
    }
    let rounds = manifest["rounds"].as_array().unwrap();
    assert_eq!(rounds.len(), 4);
    for (round, (address, seq, system)) in rounds.iter().zip([
        ("t1-r1", [3, 4], "system.md"),
        ("t1-r2", [11, 12], "system.md"),
        ("t1-r3", [16, 17], "system-v2.md"),
        ("t2-r1", [20, 21], "system-v3.md"),
    ]) {
        assert_eq!(round["address"], address);
        assert_eq!(round["source_ids"]["record_seq"], json!(seq));
        assert_eq!(round["system"], system);
    }
    assert!(fs::read_to_string(output.join("system-v3.md"))
        .unwrap()
        .contains("System prompt is empty."));
    let calls = manifest["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 3);
    for (call, (address, round, id, seq, inline)) in calls.iter().zip([
        ("t1-r1-call1", "t1-r1", "provider-a", [4, 5, 6, 7], true),
        ("t1-r1-call2", "t1-r1", "provider-b", [4, 8, 9, 10], false),
        (
            "t1-r2-call1",
            "t1-r2",
            "provider-c",
            [12, 13, 14, 15],
            false,
        ),
    ]) {
        assert_eq!(call["address"], address);
        assert_eq!(call["round"], round);
        assert_eq!(call["tool_call_id"], id);
        assert_eq!(call["source_ids"]["record_seq"], json!(seq));
        assert_eq!(call["call_inline"], inline);
        assert_eq!(call["result_inline"], inline);
        assert_eq!(call["call_path"].is_null(), inline);
        assert_eq!(call["result_path"].is_null(), inline);
    }

    let response1 = json_file(&source.join("payloads/response-1.json"));
    assert!(transcript.contains(response1["content"].as_str().unwrap()));
    assert_eq!(
        fs::read(output.join("narration/t1-r1-thinking.md")).unwrap(),
        response1["reasoning"].as_str().unwrap().as_bytes()
    );
    let response2 = json_file(&source.join("payloads/response-2.json"));
    for (response, index, address) in [
        (&response1, 1, "t1-r1-call2"),
        (&response2, 0, "t1-r2-call1"),
    ] {
        let args: Value = serde_json::from_str(
            response["native"]["tool_calls"][index]["arguments"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            fs::read(output.join(format!("tools/{address}-call.txt"))).unwrap(),
            args["command"].as_str().unwrap().as_bytes()
        );
    }
    assert_eq!(
        fs::read(output.join("tools/t1-r1-call2-result.txt")).unwrap(),
        fs::read(source.join("artifacts/fixture-result.txt")).unwrap()
    );
    let events = fs::read_to_string(recording).unwrap();
    let end: Value = events
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["record_seq"] == 15)
        .unwrap();
    assert_eq!(
        fs::read(output.join("tools/t1-r2-call1-result.txt")).unwrap(),
        end["observation"].as_str().unwrap().as_bytes()
    );
    let failed_result = items
        .iter()
        .find(|item| item["id"] == "t1-r2-call1-result")
        .unwrap();
    assert_eq!(failed_result["exit_code"], 5);
    assert_eq!(failed_result["duration_ms"], 6117);

    assert_eq!(
        bundle.write_new(&output).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        fs::read_to_string(output.join("transcript.md")).unwrap(),
        transcript
    );
}

#[test]
fn bundle_reports_missing_source_ids_cost_and_window() {
    let temp = TestDir::new();
    let recording = temp.0.join("events.jsonl");
    let row = json!({
        "kind": "request_end",
        "tool_calls": [
            {"name": "shell", "arguments": {"command":"x".repeat(60)}},
            {"name": "shell", "arguments": {"command":"echo second"}}
        ],
        "usage": {"prompt_tokens":402,"completion_tokens":292}
    });
    fs::write(&recording, format!("{row}\n")).unwrap();
    let output = bundle::read(&recording)
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    let manifest = json_file(&output.join("manifest.json"));
    for pointer in [
        "/session",
        "/rounds/0/source_ids",
        "/calls/0/source_ids",
        "/calls/0/tool_call_id",
        "/calls/1/source_ids",
        "/calls/1/tool_call_id",
    ] {
        assert_eq!(manifest.pointer(pointer), Some(&Value::Null), "{pointer}");
    }
    assert_eq!(manifest["calls"][0]["address"], "t1-r1-call1");
    assert_eq!(manifest["calls"][0]["call_inline"], true);
    assert_eq!(manifest["calls"][1]["address"], "t1-r1-call2");
    assert_eq!(
        fs::read(output.join("tools/t1-r1-call2-call.txt")).unwrap(),
        b"echo second"
    );
    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    assert!(transcript.contains("context peak 402\n"));
    assert!(transcript.contains("↓402 ↑292\n"));
    assert!(!transcript.contains(['$', '%']));
    assert!(!transcript.contains("Thinking"));
    assert!(!output.join("narration").exists());
}

#[test]
fn bundle_prefers_the_session_artifact_when_both_paths_exist() {
    let temp = TestDir::new();
    let source = Path::new("tests/fixtures/gev/bundle");
    let recording = temp.0.join("events.jsonl");
    for dir in ["payloads", "artifacts", "recorded-temp"] {
        fs::create_dir(temp.0.join(dir)).unwrap();
    }
    for entry in fs::read_dir(source.join("payloads")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(
            entry.path(),
            temp.0.join("payloads").join(entry.file_name()),
        )
        .unwrap();
    }
    let local = source.join("artifacts/fixture-result.txt");
    fs::copy(&local, temp.0.join("artifacts/fixture-result.txt")).unwrap();
    let recorded_temp = temp.0.join("recorded-temp/fixture-result.txt");
    fs::write(&recorded_temp, b"Different recorded temp file\n").unwrap();
    let mut events = String::new();
    for line in fs::read_to_string(source.join("events.jsonl"))
        .unwrap()
        .lines()
    {
        let mut row: Value = serde_json::from_str(line).unwrap();
        if let Some(artifact) = row.get_mut("artifact") {
            artifact["path"] = json!(recorded_temp);
        }
        events.push_str(&format!("{row}\n"));
    }
    fs::write(&recording, events).unwrap();
    let output = bundle::read(&recording)
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    assert_eq!(
        fs::read(output.join("tools/t1-r1-call2-result.txt")).unwrap(),
        fs::read(local).unwrap()
    );
}

#[test]
fn bundle_preserves_saved_evidence_and_marks_unavailable_sources() {
    let fixture = Path::new("tests/fixtures/gev/completeness");
    let temp = TestDir::new();
    let output = bundle::read(&fixture.join("events.jsonl"))
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    let manifest = json_file(&output.join("manifest.json"));
    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    assert_eq!(manifest["session"], "saved-completeness-id");
    assert_eq!(manifest["title"], "Saved session title");
    assert!(
        transcript.starts_with("# Saved session title\n\ngev · Session `saved-completeness-id`")
    );

    let rounds = manifest["rounds"].as_array().unwrap();
    assert_eq!(rounds.len(), 5);
    let state_answer = json_file(&fixture.join("state.json"));
    let state_answer = state_answer["last_answer"].as_str().unwrap();
    let (answered, failed) = transcript.split_once("## Turn 2 · Round 1").unwrap();
    assert!(answered
        .split_once("## Turn 1 · Round 2")
        .unwrap()
        .1
        .contains(state_answer));
    assert!(!failed.contains(state_answer));
    assert_eq!(transcript.matches(state_answer).count(), 1);
    assert_eq!(rounds[1]["address"], "t1-r2");
    assert_eq!(rounds[1]["answer_source"], "state.json:last_answer");
    assert_eq!(rounds[1]["fidelity_notes"][0]["reason"], "no_content");
    for (round, reason) in rounds[2..]
        .iter()
        .zip(["missing", "redacted", "hash_mismatch"])
    {
        assert!(round.get("answer_source").is_none());
        let notes = round["fidelity_notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0], json!({"item":"Request payload","reason":reason}));
        assert_eq!(notes[1], json!({"item":"Response payload","reason":reason}));
    }
    for expected in [
        "A failed request with lost payloads.",
        "Request payload unavailable (missing or not recorded).",
        "Response payload unavailable (redacted).",
        "Response payload unavailable (recorded hash does not match).",
        "t1-r1-call2 · Overflow artifact unavailable (missing or not recorded).",
        "A retained excerpt.",
        "[1200_closed-checkpoint](segments/1200_closed-checkpoint.md)",
        "[overflow](trimmed-results/overflow.txt)",
    ] {
        assert!(
            transcript.contains(expected),
            "missing {expected}\n{transcript}"
        );
    }
    assert!(!transcript.contains("Thinking"));
    assert!(!output.join("narration").exists());
    assert!(!transcript.contains("Withheld fake"));
    assert!(!transcript.contains("Mismatched fake"));
    assert!(!fs::read_to_string(output.join("system.md"))
        .unwrap()
        .contains("Withheld fake"));

    let items = manifest["items"].as_array().unwrap();
    assert!(!items.iter().any(|item| item["kind"] == "thinking"));
    for (source_path, relative, kind) in [
        (
            "segments/1200_closed-checkpoint.md",
            "segments/1200_closed-checkpoint.md",
            "context_segment",
        ),
        (
            "trimmed-results/overflow.txt",
            "trimmed-results/overflow.txt",
            "trimmed_result",
        ),
        (
            "artifacts/old-overflow-2.txt",
            "tools/t1-r1-call1-result.txt",
            "result",
        ),
    ] {
        let expected = fs::read(fixture.join(source_path)).unwrap();
        assert_eq!(fs::read(output.join(relative)).unwrap(), expected);
        let item = items.iter().find(|item| item["path"] == relative).unwrap();
        assert_eq!(item["kind"], kind);
        assert_eq!(item["bytes"], expected.len());
        assert_eq!(item["sha256"], format!("{:x}", Sha256::digest(expected)));
    }
    let calls = manifest["calls"].as_array().unwrap();
    assert_eq!(
        calls.len(),
        2,
        "no calls from the invalid sidecar: {calls:?}"
    );
    assert_eq!(calls[1]["tool_call_id"], "dead");
    assert_eq!(
        calls[1]["fidelity_notes"][0],
        json!({"item":"Overflow artifact","reason":"missing"})
    );
    assert_eq!(calls[1]["result_inline"], true);
}

#[test]
fn transcript_cli_accepts_gev_directories_in_both_modes() {
    let temp = TestDir::new();
    let binary = env!("CARGO_BIN_EXE_gevh");
    let fixture = "tests/fixtures/gev/bundle";
    let run = |input: &Path, output: &Path, bundle: bool| {
        let mut command = Command::new(binary);
        command
            .args(["--session", "gev"])
            .arg(input)
            .arg("--export-transcript");
        if bundle {
            command.arg("--bundle");
        }
        command.arg("--output").arg(output).output().unwrap()
    };
    for bundle in [false, true] {
        let from_dir = temp.0.join(if bundle { "dir-bundle" } else { "dir.md" });
        let from_file = temp.0.join(if bundle { "file-bundle" } else { "file.md" });
        for (input, output) in [
            (Path::new(fixture), &from_dir),
            (&Path::new(fixture).join("events.jsonl"), &from_file),
        ] {
            let result = run(input, output, bundle);
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        if bundle {
            assert_eq!(
                fs::read(from_dir.join("manifest.json")).unwrap(),
                fs::read(from_file.join("manifest.json")).unwrap()
            );
            assert_eq!(
                fs::read(from_dir.join("transcript.md")).unwrap(),
                fs::read(from_file.join("transcript.md")).unwrap()
            );
        } else {
            assert_eq!(fs::read(from_dir).unwrap(), fs::read(from_file).unwrap());
        }
        let missing = temp.0.join("missing");
        let result = run(&temp.0, &missing, bundle);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("has no events.jsonl file"));
        assert!(!missing.exists());
    }
}

const BUNDLE_FIXTURE: &str = "tests/fixtures/gev/bundle";
const COMPLETENESS_FIXTURE: &str = "tests/fixtures/gev/completeness";

fn export_cli(input: impl AsRef<Path>) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gevh"));
    command
        .args(["--session", "gev"])
        .arg(input.as_ref())
        .arg("--export-transcript");
    command
}

fn stdout(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn round_headings(markdown: &str) -> Vec<&str> {
    markdown
        .lines()
        .filter(|line| line.starts_with("## Turn "))
        .collect()
}

fn addresses(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["address"].as_str().unwrap())
        .collect()
}

#[test]
fn select_turn_round_and_inclusive_range_preserve_bundle_addresses() {
    for (select, expected) in [
        ("t2", vec!["## Turn 2 · Round 1"]),
        ("t1-r2", vec!["## Turn 1 · Round 2"]),
        (
            "t1-r2..r3",
            vec!["## Turn 1 · Round 2", "## Turn 1 · Round 3"],
        ),
    ] {
        let single = stdout(export_cli(BUNDLE_FIXTURE).args(["--select", select]));
        assert_eq!(round_headings(&single), expected, "{select}");
    }
    let temp = TestDir::new();
    let destination = temp.0.join("selected");
    stdout(
        export_cli(BUNDLE_FIXTURE)
            .args(["--bundle", "--select", "t2, t1-r1..r2,t1-r2", "--output"])
            .arg(&destination),
    );
    let manifest = json_file(&destination.join("manifest.json"));
    assert_eq!(
        manifest["selection"],
        json!({"select":["t2","t1-r1..r2","t1-r2"], "only":null})
    );
    assert_eq!(addresses(&manifest["rounds"]), ["t1-r1", "t1-r2", "t2-r1"]);
    assert_eq!(
        addresses(&manifest["calls"]),
        ["t1-r1-call1", "t1-r1-call2", "t1-r2-call1"]
    );
    assert!(destination.join("system.md").is_file());
    assert!(!destination.join("system-v3.md").exists());
    let transcript = fs::read_to_string(destination.join("transcript.md")).unwrap();
    for event in Parser::new(&transcript) {
        if let Event::Start(Tag::Link { dest_url, .. }) = event {
            assert!(destination.join(dest_url.as_ref()).is_file(), "{dest_url}");
        }
    }
    let unknown_dest = temp.0.join("unknown");
    for address in ["t9", "t1-r9", "t1-r1..r9", "t1-r3..r1"] {
        let output = export_cli(BUNDLE_FIXTURE)
            .args(["--bundle", "--select", address, "--output"])
            .arg(&unknown_dest)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            error.contains("unknown transcript address") && error.contains(address),
            "{error}"
        );
        assert!(!unknown_dest.exists());
    }
}

#[test]
fn only_modes_project_narration_and_tools_or_keep_whole_failed_rounds() {
    let temp = TestDir::new();
    let destination = temp.0.join("narration");
    stdout(
        export_cli(BUNDLE_FIXTURE)
            .args([
                "--bundle",
                "--select",
                "t1",
                "--only",
                "narration",
                "--output",
            ])
            .arg(&destination),
    );
    let manifest = json_file(&destination.join("manifest.json"));
    assert_eq!(manifest["selection"]["only"], "narration");
    assert!(addresses(&manifest["calls"]).is_empty());
    assert!(destination.join("narration/t1-r1-thinking.md").is_file());
    assert!(!destination.join("tools").exists());
    let narration = fs::read_to_string(destination.join("transcript.md")).unwrap();
    for text in [
        "**User:** Inspect the fixture.",
        "**Agent:** Checking **the fixture**.",
        "Here is the final line.",
        "[t1-r1-thinking](narration/t1-r1-thinking.md)",
    ] {
        assert!(narration.contains(text), "{text}");
    }
    for text in ["**Tools:**", "echo short", "↓", "Continue."] {
        assert!(!narration.contains(text), "{text}");
    }
    let single =
        stdout(export_cli(BUNDLE_FIXTURE).args(["--select", "t1-r1", "--only", "narration"]));
    assert!(single.contains("[t1-r1-thinking](#t1-r1-thinking)"));
    assert!(single.contains("First thought."));

    let tools =
        stdout(export_cli(BUNDLE_FIXTURE).args(["--select", "t1-r1..r2", "--only", "tools"]));
    for text in [
        "**Tools:**",
        "echo short",
        "t1-r2-call1-result",
        "A\nB\nC\nD\n",
    ] {
        assert!(tools.contains(text), "{text}");
    }
    for text in [
        "**Agent:**",
        "**User:**",
        "**Thinking:**",
        "Checking **",
        "↓",
    ] {
        assert!(!tools.contains(text), "{text}");
    }

    let failed = temp.0.join("failed");
    stdout(
        export_cli(BUNDLE_FIXTURE)
            .args(["--bundle", "--only", "failures", "--output"])
            .arg(&failed),
    );
    let manifest = json_file(&failed.join("manifest.json"));
    assert_eq!(addresses(&manifest["rounds"]), ["t1-r2"]);
    assert_eq!(addresses(&manifest["calls"]), ["t1-r2-call1"]);
    let transcript = fs::read_to_string(failed.join("transcript.md")).unwrap();
    assert!(transcript.contains("Now checking the long command."));
    assert!(transcript.contains("call1 exit 5"));
    assert!(transcript.contains("↓7.3k(+6k)"));

    let errors = stdout(
        export_cli(COMPLETENESS_FIXTURE).args(["--only", "failures", "--select", "t1,t2,t3"]),
    );
    assert_eq!(
        round_headings(&errors),
        ["## Turn 2 · Round 1", "## Turn 3 · Round 1"]
    );
    assert!(errors.contains("A failed request with lost payloads."));
    assert!(errors.contains("**Error:** `request_end`"));
    assert!(!errors.contains("Final answer from saved state."));
}

fn ndjson_rows(text: &str) -> Vec<Value> {
    assert!(text.ends_with('\n'));
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn ndjson_rows_carry_addresses_recorded_ids_and_full_evidence() {
    let rows = ndjson_rows(&stdout(
        export_cli(BUNDLE_FIXTURE).args(["--format", "ndjson"]),
    ));
    assert_eq!(rows[0]["type"], "session");
    assert_eq!(
        rows[0]["source_ids"]["session_id"],
        json!(["bundle-fixture"])
    );
    let row = |kind: &str, address: &str| {
        rows.iter()
            .find(|row| row["type"] == kind && row["address"] == address)
            .unwrap()
    };
    assert_eq!(
        row("round", "t1-r1")["source_ids"]["record_seq"],
        json!([3, 4])
    );
    assert_eq!(
        row("narration", "t1-r1")["source_ids"]["record_seq"],
        json!([2])
    );
    assert_eq!(row("usage", "t1-r1")["usage"]["prompt_tokens"], 1300);
    assert_eq!(
        row("tool_call", "t1-r1-call2")["source_ids"]["provider_call_id"],
        json!(["provider-b"])
    );
    assert_eq!(row("tool_call", "t1-r1-call2")["text"], "printf second");
    assert_eq!(
        row("tool_result", "t1-r1-call2")["source_ids"]["record_seq"],
        json!([10])
    );
    assert_eq!(
        row("tool_result", "t1-r1-call2")["text"],
        fs::read_to_string("tests/fixtures/gev/bundle/artifacts/fixture-result.txt").unwrap()
    );
    assert_eq!(
        row("error", "t1-r2")["source_ids"]["record_seq"],
        json!([15])
    );
    assert_eq!(row("error", "t1-r2")["exit_code"], 5);
    assert!(rows
        .iter()
        .all(|row| row["address"].is_string() && row.get("source_ids").is_some()));

    let selected =
        ndjson_rows(&stdout(export_cli(BUNDLE_FIXTURE).args([
            "--format", "ndjson", "--select", "t1-r2", "--only", "tools",
        ])));
    assert_eq!(
        selected
            .iter()
            .map(|row| row["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["session", "round", "tool_call", "tool_result"]
    );
    let anonymous = TestDir::new();
    let input = anonymous.0.join("events.jsonl");
    fs::write(
        &input,
        b"{\"kind\":\"request_end\",\"usage\":{\"prompt_tokens\":10}}\n",
    )
    .unwrap();
    let rows = ndjson_rows(&stdout(export_cli(&input).args(["--format", "ndjson"])));
    assert_eq!(rows.len(), 3);
    assert!(rows
        .iter()
        .all(|row| row.get("source_ids") == Some(&Value::Null)));
}

#[test]
fn an_error_event_without_ids_stays_with_its_recorded_round() {
    let temp = TestDir::new();
    let input = temp.0.join("events.jsonl");
    let events = [
        json!({"kind":"turn_start","turn_id":75,"question":"Keep the whole failed round."}),
        json!({"kind":"request_start","turn_id":75,"request_id":"first"}),
        json!({"kind":"error","message":"provider connection lost"}),
        json!({"kind":"request_end","turn_id":75,"request_id":"first"}),
        json!({"kind":"request_start","turn_id":75,"request_id":"second"}),
        json!({"kind":"request_end","turn_id":75,"request_id":"second"}),
    ];
    fs::write(
        &input,
        events
            .iter()
            .map(|event| format!("{event}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let rows = ndjson_rows(&stdout(
        export_cli(&input).args(["--format", "ndjson", "--only", "failures"]),
    ));
    assert_eq!(rows.iter().filter(|row| row["type"] == "round").count(), 1);
    let error = rows.iter().find(|row| row["type"] == "error").unwrap();
    assert_eq!(error["address"], "t1-r1");
    assert_eq!(error["source_ids"], Value::Null);
    assert_eq!(error["message"], "provider connection lost");
    assert!(rows
        .iter()
        .any(|row| row["text"] == "Keep the whole failed round."));
}

#[test]
fn byte_caps_keep_whole_utf8_characters_and_ndjson_lines() {
    let legacy = stdout(export_cli(BUNDLE_FIXTURE).args(["--format", "markdown"]));
    let marker = "[Transcript truncated]\n";
    let multibyte = legacy.find('·').unwrap();
    let limit = multibyte + 1 + marker.len();
    let bounded = stdout(export_cli(BUNDLE_FIXTURE).args(["--max-bytes", &limit.to_string()]));
    assert!(bounded.len() <= limit && bounded.ends_with(marker));
    assert!(legacy.starts_with(bounded.strip_suffix(marker).unwrap().trim_end_matches('\n')));
    assert!(!bounded.contains('\u{fffd}'));

    let raw = stdout(export_cli(BUNDLE_FIXTURE).args(["--format", "ndjson"]));
    let mut lines = raw.split_inclusive('\n');
    let first = lines.next().unwrap();
    let second = lines.next().unwrap();
    let limit = first.len() + second.len() / 2 + "{\"type\":\"truncated\"}\n".len();
    let temp = TestDir::new();
    let file = temp.0.join("bounded.ndjson");
    stdout(
        export_cli(BUNDLE_FIXTURE)
            .args([
                "--format",
                "ndjson",
                "--max-bytes",
                &limit.to_string(),
                "--output",
            ])
            .arg(&file),
    );
    let bounded = fs::read_to_string(file).unwrap();
    assert!(bounded.len() <= limit && bounded.starts_with(first));
    let rows = ndjson_rows(&bounded);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1], json!({"type":"truncated"}));
    let uncut = stdout(export_cli(BUNDLE_FIXTURE).args([
        "--format",
        "ndjson",
        "--max-bytes",
        &raw.len().to_string(),
    ]));
    assert_eq!(uncut, raw);
    let too_small = export_cli(BUNDLE_FIXTURE)
        .args(["--format", "ndjson", "--max-bytes", "1"])
        .output()
        .unwrap();
    assert!(!too_small.status.success() && too_small.stdout.is_empty());
}

#[test]
fn default_exports_match_pre_slice_recordings_byte_for_byte() {
    let temp = TestDir::new();
    let file = temp.0.join("baseline.md");
    stdout(export_cli(BUNDLE_FIXTURE).arg("--output").arg(&file));
    let bytes = fs::read(file).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        "6564f244e04ee04c5b9aa81139022f41d38771d62be9bc8880799e06abde4a79"
    );
    let bundle = temp.0.join("baseline");
    stdout(
        export_cli(BUNDLE_FIXTURE)
            .args(["--bundle", "--output"])
            .arg(&bundle),
    );
    let manifest_bytes = fs::read(bundle.join("manifest.json")).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(manifest_bytes)),
        "85dcde541b371fdf548ae043b070843fbefad921b75bc6f9c3fde7d074c123f1"
    );
    for args in [
        ["--format", "ndjson"],
        ["--format", "markdown"],
        ["--max-bytes", "500"],
    ] {
        let output = export_cli(BUNDLE_FIXTURE)
            .args(["--bundle", "--output"])
            .arg(temp.0.join("invalid"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
    }
}

const CODEX_BUNDLE_FIXTURE: &str =
    "tests/fixtures/codex/bundle/rollout-2026-12-30T00-00-00-codex-bundle-fixture.jsonl";

fn codex_command(input: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gevh"));
    command
        .args(["--session", "codex"])
        .arg(input)
        .arg("--export-transcript");
    command
}

#[test]
fn golden_codex_bundle_links_index_compaction_and_honesty() {
    let source = Path::new("tests/fixtures/codex/bundle");
    let recording = Path::new(CODEX_BUNDLE_FIXTURE);
    let session = import("codex", recording).unwrap();
    let bundle = bundle::render(&session, recording);
    let temp = TestDir::new();
    let output = bundle.write_new(&temp.0.join("bundle")).unwrap();

    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    let golden = fs::read_to_string(source.join("transcript.golden.md")).unwrap();
    assert_eq!(transcript, golden.replace("\r\n", "\n"));
    assert!(transcript.contains("\u{f007} **User:** Inspect the fixture."));
    assert!(transcript.contains("\u{f4be} **Agent:** Checking the fixture."));
    assert!(transcript.contains("## Compaction · window-1 → window-2"));
    assert!(transcript.contains("Thinking unavailable (encrypted)."));
    let mut link_count = 0;
    for event in Parser::new(&transcript) {
        if let Event::Start(Tag::Link { dest_url, .. }) = event {
            assert!(!dest_url.contains('\\'));
            let relative = Path::new(dest_url.as_ref());
            assert!(!relative.is_absolute());
            assert!(output.join(relative).is_file(), "{dest_url}");
            link_count += 1;
        }
    }
    assert_eq!(link_count, 7);

    let manifest = json_file(&output.join("manifest.json"));
    assert_eq!(manifest["schema"], "transcript-bundle/0");
    assert_eq!(manifest["harness"], "codex");
    assert_eq!(manifest["session"], "codex-bundle-fixture");
    assert_eq!(manifest["title"], "Inspect the fixture.");
    assert_eq!(
        manifest["inline_limits"],
        json!({"command_chars":60,"command_lines":1,"result_chars":600,"result_lines":3})
    );
    let items = manifest["items"].as_array().unwrap();
    assert_eq!(items.len(), bundle.files().len() - 2);
    for (path, bytes) in bundle
        .files()
        .iter()
        .filter(|(path, _)| !matches!(path.as_str(), "transcript.md" | "manifest.json"))
    {
        let item = items
            .iter()
            .find(|item| item["path"].as_str() == Some(path))
            .unwrap();
        assert_eq!(&fs::read(output.join(path)).unwrap(), bytes);
        assert_eq!(item["bytes"], bytes.len());
        assert_eq!(
            item["lines"],
            std::str::from_utf8(bytes).unwrap().lines().count()
        );
        assert_eq!(item["sha256"], format!("{:x}", Sha256::digest(bytes)));
    }
    assert_eq!(
        fs::read(output.join("narration/t1-r1-thinking.md")).unwrap(),
        b"Visible fixture thought."
    );
    assert_eq!(
        fs::read(output.join("narration/compaction-1.md")).unwrap(),
        b"Compacted fixture summary."
    );
    assert_eq!(
        fs::read(output.join("tools/t2-r1-call1-result.txt")).unwrap(),
        b"line one\nline two\nline three\nline four\n"
    );
    assert_eq!(
        fs::read(output.join("tools/t2-r1-call1-call.txt")).unwrap(),
        b"printf 'abcdefghijklmnopqrstuvwxyz ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789\nend'"
    );
    assert!(fs::read_to_string(output.join("system.md"))
        .unwrap()
        .contains("Developer fixture rules."));
    assert!(fs::read_to_string(output.join("system.md"))
        .unwrap()
        .contains("fixture_tool"));
    assert!(!fs::read_to_string(output.join("system.md"))
        .unwrap()
        .contains("Second turn developer note."));
    assert!(fs::read_to_string(output.join("system-v2.md"))
        .unwrap()
        .contains("Second turn developer note."));
    assert!(!output.join("system-v3.md").exists());
    assert!(!transcript.contains("opaque-encrypted"));
    assert_eq!(
        manifest["fidelity_notes"][0],
        json!({"item":"Unknown record types","reason":"unknown","count":1,"types":{"future_record":1}})
    );

    let rounds = manifest["rounds"].as_array().unwrap();
    assert_eq!(addresses(&manifest["rounds"]), ["t1-r1", "t1-r2", "t2-r1"]);
    assert_eq!(rounds[0]["source_ids"]["turn_id"], json!(["turn-1"]));
    assert_eq!(rounds[0]["source_ids"]["response_id"], json!(["resp-1"]));
    assert_eq!(
        rounds[2]["fidelity_notes"],
        json!([{"item":"Thinking","reason":"encrypted"}])
    );
    assert_eq!(rounds[2]["source_ids"]["turn_id"], json!(["turn-2"]));
    assert_eq!(rounds[0]["system"], "system.md");
    assert_eq!(rounds[2]["system"], "system-v2.md");
    let calls = manifest["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["address"], "t1-r1-call1");
    assert_eq!(calls[0]["tool_call_id"], "call-inline");
    assert_eq!(calls[0]["source_ids"]["call_id"], json!(["call-inline"]));
    assert_eq!(calls[0]["source_ids"]["turn_id"], json!(["turn-1"]));
    assert_eq!(calls[0]["call_inline"], true);
    assert_eq!(calls[1]["address"], "t2-r1-call1");
    assert_eq!(calls[1]["tool_call_id"], "call-long");
    assert_eq!(calls[1]["source_ids"]["call_id"], json!(["call-long"]));
    assert_eq!(calls[1]["source_ids"]["turn_id"], json!(["turn-2"]));
    assert_eq!(calls[1]["call_path"], "tools/t2-r1-call1-call.txt");
    assert_eq!(calls[1]["result_path"], "tools/t2-r1-call1-result.txt");
}

#[test]
fn codex_bundle_reports_missing_ids_without_inventing_them() {
    let temp = TestDir::new();
    let input = temp.0.join("rollout-2026-12-30T00-00-00-noids.jsonl");
    let rows = [
        json!({"type":"session_meta","payload":{"id":"noids","session_id":"noids"}}),
        json!({"type":"response_item","payload":{"type":"function_call","name":"sample","arguments":"{}"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","output":"ok"}}),
        json!({"type":"event_msg","payload":{"type":"mystery_event"}}),
    ];
    fs::write(
        &input,
        rows.iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let output = bundle::read(&input)
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    let manifest = json_file(&output.join("manifest.json"));
    assert_eq!(manifest["session"], "noids");
    assert_eq!(manifest["rounds"][0]["source_ids"], Value::Null);
    assert_eq!(manifest["calls"][0]["source_ids"], Value::Null);
    assert_eq!(manifest["calls"][0]["tool_call_id"], Value::Null);
    assert_eq!(manifest["fidelity_notes"][0]["count"], 1);
    assert_eq!(
        manifest["fidelity_notes"][0]["types"]["event_msg/mystery_event"],
        1
    );
    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    assert!(transcript.contains("t1-r1-call1"));
    assert!(transcript.contains("unassociated-call1"));
    assert!(transcript.contains("ok"));
    assert!(!transcript.contains("call_id"));
}

#[test]
fn codex_slicing_only_ndjson_and_byte_caps_match_gev_behavior() {
    let fixture = Path::new(CODEX_BUNDLE_FIXTURE);
    let t2 = stdout(codex_command(fixture).args(["--select", "t2"]));
    assert_eq!(round_headings(&t2), ["## Turn 2 · Round 1"]);
    assert!(!t2.contains("## Turn 1"));

    let narration =
        stdout(codex_command(fixture).args(["--select", "t1-r1", "--only", "narration"]));
    assert!(narration.contains("**User:** Inspect the fixture."));
    assert!(narration.contains("**Agent:** Checking the fixture."));
    assert!(narration.contains("**Thinking:** [t1-r1-thinking]"));
    assert!(!narration.contains("**Tools:**"));

    let tools = stdout(codex_command(fixture).args(["--select", "t1-r1..r2", "--only", "tools"]));
    assert!(tools.contains("**Tools:**"));
    assert!(tools.contains("inline result"));
    assert!(!tools.contains("Fixture final answer."));
    assert!(!tools.contains("**User:**"));
    assert!(!tools.contains("**Agent:**"));
    assert!(!tools.contains("**Thinking:**"));

    let failed = stdout(codex_command(fixture).args(["--only", "failures"]));
    assert_eq!(round_headings(&failed), ["## Turn 2 · Round 1"]);
    assert!(failed.contains("**User:** Second request."));
    assert!(failed.contains("call1 exit ? / ?"));

    let selected_bundle = TestDir::new();
    let destination = selected_bundle.0.join("selected");
    stdout(
        codex_command(fixture)
            .args(["--bundle", "--select", "t2", "--only", "tools", "--output"])
            .arg(&destination),
    );
    let manifest = json_file(&destination.join("manifest.json"));
    assert_eq!(
        manifest["selection"],
        json!({"select":["t2"], "only":"tools"})
    );
    assert_eq!(addresses(&manifest["rounds"]), ["t2-r1"]);
    assert_eq!(addresses(&manifest["calls"]), ["t2-r1-call1"]);
    let transcript = fs::read_to_string(destination.join("transcript.md")).unwrap();
    for event in Parser::new(&transcript) {
        if let Event::Start(Tag::Link { dest_url, .. }) = event {
            assert!(destination.join(dest_url.as_ref()).is_file(), "{dest_url}");
        }
    }

    let rows = ndjson_rows(&stdout(
        codex_command(fixture).args(["--format", "ndjson", "--select", "t2-r1"]),
    ));
    assert_eq!(rows[0]["type"], "session");
    assert_eq!(rows[0]["harness"], "codex");
    assert_eq!(
        rows[0]["source_ids"]["session_id"],
        json!(["codex-bundle-fixture"])
    );
    let round = rows.iter().find(|row| row["type"] == "round").unwrap();
    assert_eq!(round["address"], "t2-r1");
    assert_eq!(round["source_ids"]["turn_id"], json!(["turn-2"]));
    assert_eq!(round["source_ids"]["call_id"], json!(["call-long"]));
    let call = rows.iter().find(|row| row["type"] == "tool_call").unwrap();
    assert_eq!(call["source_ids"]["call_id"], json!(["call-long"]));
    assert_eq!(call["source_ids"]["turn_id"], json!(["turn-2"]));
    let result = rows
        .iter()
        .find(|row| row["type"] == "tool_result")
        .unwrap();
    assert_eq!(result["source_ids"]["call_id"], json!(["call-long"]));
    assert_eq!(
        result["text"],
        "line one\nline two\nline three\nline four\n"
    );
    assert!(rows.iter().any(|row| row["type"] == "usage"));

    let raw = stdout(codex_command(fixture).args(["--format", "ndjson"]));
    let marker = "{\"type\":\"truncated\"}\n";
    let limit = raw.len() / 2 + marker.len();
    let bounded = stdout(codex_command(fixture).args([
        "--format",
        "ndjson",
        "--max-bytes",
        &limit.to_string(),
    ]));
    assert!(bounded.len() <= limit && bounded.ends_with(marker));
    for line in bounded.lines() {
        serde_json::from_str::<Value>(line).unwrap();
    }
}
