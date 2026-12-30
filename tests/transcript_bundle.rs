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
