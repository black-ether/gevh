use gevh::session::{bundle, import};
use pulldown_cmark::{Event, Parser, Tag};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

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
    assert_eq!(link_count, 8);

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
    assert!(transcript.contains(response1["reasoning"].as_str().unwrap()));
    assert!(!transcript.contains("**Thinking:**"));
    assert!(!output.join("narration/t1-r1-thinking.md").exists());
    assert!(!items.iter().any(|item| item["kind"] == "thinking"));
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
            fs::read(output.join(format!("tools/{address}-call.md"))).unwrap(),
            args["command"].as_str().unwrap().as_bytes()
        );
    }
    assert_eq!(
        fs::read(output.join("tools/t1-r1-call2-result.md")).unwrap(),
        fs::read(source.join("artifacts/fixture-result.txt")).unwrap()
    );
    let events = fs::read_to_string(recording).unwrap();
    let end: Value = events
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|row| row["record_seq"] == 15)
        .unwrap();
    assert_eq!(
        fs::read(output.join("tools/t1-r2-call1-result.md")).unwrap(),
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
        fs::read(output.join("tools/t1-r1-call2-call.md")).unwrap(),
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
        fs::read(output.join("tools/t1-r1-call2-result.md")).unwrap(),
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
            "tools/t1-r1-call1-result.md",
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
        let mut command = hidden_command(binary);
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
    let mut command = hidden_command(env!("CARGO_BIN_EXE_gevh"));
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

fn narration_rows(path: &Path, select: &str) -> Vec<Value> {
    let slice = bundle::Slice::parse(Some(select), None).unwrap();
    bundle::read_ndjson(path, &slice)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn ordered_gev_selectors_use_frames_batch_and_turn_end_identity() {
    let temp = TestDir::new();
    fs::create_dir(temp.0.join("payloads")).unwrap();
    let recording = temp.0.join("events.jsonl");
    let mut rows = vec![json!({"kind":"session_start","session_id":"fixture"})];
    for (turn, request, body, usage) in [
        (
            1,
            1,
            json!({
                "reasoning":"café", "content":"first\n\nsecond",
                "narration":{"version":1,"segments":[
                    {"frame":0,"role":"thinking","source":"reasoning","bytes":[0,5]},
                    {"frame":1,"role":"assistant","source":"content","bytes":[0,7]},
                    {"frame":1,"role":"thinking","fidelity":"encrypted"},
                    {"frame":2,"role":"commentary","source":"content","bytes":[7,13]},
                    {"frame":3,"role":"tool_batch"}
                ]}
            }),
            11,
        ),
        (
            1,
            2,
            json!({
                "content":"Tea.\n\nCoffee.",
                "narration":{"version":1,"segments":[
                    {"frame":0,"role":"assistant","source":"content","bytes":[0,5]},
                    {"frame":1,"role":"assistant","source":"content","bytes":[5,13]}
                ]}
            }),
            22,
        ),
        (
            2,
            1,
            json!({
                "reasoning":"é", "partial":true,
                "narration":{"version":1,"segments":[
                    {"frame":0,"role":"thinking","source":"reasoning","bytes":[0,1]}
                ]}
            }),
            33,
        ),
    ] {
        if request == 1 {
            rows.push(json!({"kind":"turn_start","turn_id":turn}));
        }
        let response = format!("payloads/t{turn}-r{request}.json");
        fs::write(temp.0.join(&response), body.to_string()).unwrap();
        rows.extend([
            json!({"kind":"request_start","turn_id":turn,"request_id":request}),
            json!({
                "kind":"request_end","turn_id":turn,"request_id":request,
                "response":response,"finish_reason":"stop","duration_ms":42,
                "usage":{"prompt_tokens":usage,"completion_tokens":3}
            }),
        ]);
        if (turn, request) == (1, 1) {
            rows.push(json!({"kind":"native_batch","turn_id":1,"request_id":1,"slot_count":2,"status":"committed"}));
        } else if (turn, request) == (1, 2) {
            rows.push(
                json!({"kind":"turn_end","turn_id":1,"answer_request_id":2,"outcome":"answered"}),
            );
        }
    }
    fs::write(
        &recording,
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();
    let rows = narration_rows(&recording, "latest,t1-r1-b1,answer,t1-answer");
    let blocks: Vec<_> = rows
        .iter()
        .filter(|row| row["type"] == "narration_block")
        .collect();
    assert_eq!(blocks.len(), 1);
    let block = blocks[0];
    assert_eq!(block["address"], "t1-r1-b1");
    assert_eq!(block["chronology"], "frames");
    assert_eq!(block["boundary"]["request_id"], 1);
    assert_eq!(block["boundary"]["slot_count"], 2);
    assert_eq!(block["segments"][0]["text"], "café");
    assert_eq!(block["segments"][1]["frame"], block["segments"][2]["frame"]);
    assert_eq!(block["segments"][1]["text"], "first\n\n");
    assert_eq!(block["segments"][2]["fidelity"], "encrypted");
    assert!(block.get("duration_ms").is_none() && block.get("usage").is_none());
    let round = rows.iter().find(|row| row["type"] == "round").unwrap();
    assert_eq!(round["duration_ms"], 42);
    assert_eq!(round["usage"]["prompt_tokens"], 11);
    let answers: Vec<_> = rows.iter().filter(|row| row["type"] == "answer").collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["round"], "t1-r2");
    assert_eq!(answers[0]["text"], "Tea.\n\nCoffee.");
    let slice = bundle::Slice::parse(Some("latest,t1-answer"), None).unwrap();
    let output = bundle::read_bundle(&recording, &slice)
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    assert!(fs::read_to_string(output.join("transcript.md"))
        .unwrap()
        .contains("Tea.\n\nCoffee."));
    let manifest = json_file(&output.join("manifest.json"));
    assert_eq!(addresses(&manifest["narration"]), ["t1-r1-b1", "t1-answer"]);
    let trailing = narration_rows(&recording, "t2-r1-b1,t2-answer");
    let trailing = trailing
        .iter()
        .find(|row| row["type"] == "narration_block")
        .unwrap();
    assert_eq!(trailing["complete"], false);
    assert_eq!(trailing["capture_partial"], true);
    assert_eq!(trailing["segments"][0]["fidelity"], "invalid_source_range");
    let slice = bundle::Slice::parse(Some("t1-r1-b2"), None).unwrap();
    assert!(bundle::read_ndjson(&recording, &slice)
        .unwrap_err()
        .to_string()
        .contains("unknown transcript address"));

    let session = import("gev", &recording).unwrap();
    let turn = session.access().turn("1").unwrap();
    assert_eq!(turn.final_answers().count(), 1);
    let answer = turn.final_answer().unwrap();
    assert_eq!(
        answer.content().and_then(Value::as_str),
        Some("Tea.\n\nCoffee.")
    );
    assert_eq!(answer.round().number(), 2);

    let detail = session.access().markdown().transcript();
    let thinking = detail.find("café").unwrap();
    let commentary = detail.find("first").unwrap();
    let encrypted = detail.find("Thinking unavailable (encrypted)").unwrap();
    assert!(thinking < commentary && commentary < encrypted);

    let mut app = gevh::App::from_session(session);
    app.set_kind(gevh::PaneKind::Answer);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 24)).unwrap();
    terminal.draw(|frame| gevh::draw(frame, &mut app)).unwrap();
    let feedback = terminal.backend().to_string();
    assert!(feedback.contains("Tea.") && feedback.contains("Coffee."));
}

#[test]
fn codex_and_historical_gev_narration_report_available_chronology() {
    let historical = Path::new("tests/fixtures/gev/native/parallel/events.jsonl");
    let rows = narration_rows(historical, "t1-r1-b1,answer");
    assert!(rows.iter().all(|row| row["type"] != "answer"));
    let block = rows
        .iter()
        .find(|row| row["type"] == "narration_block")
        .unwrap();
    assert_eq!(block["chronology"], "unverified");
    assert_eq!(block["boundary"]["slot_count"], 3);

    let codex = Path::new(
        "tests/fixtures/codex/bundle/rollout-2026-12-30T00-00-00-codex-bundle-fixture.jsonl",
    );
    let rows = narration_rows(codex, "t1-r1-b1,latest,t1-answer,t2-answer");
    let blocks: Vec<_> = rows
        .iter()
        .filter(|row| row["type"] == "narration_block")
        .collect();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["chronology"], "records");
    assert_eq!(blocks[0]["segments"][0]["role"], "commentary");
    assert_eq!(blocks[1]["address"], "t2-r1-b1");
    assert_eq!(blocks[1]["segments"][0]["fidelity"], "encrypted");
    let answer = rows.iter().find(|row| row["type"] == "answer").unwrap();
    assert_eq!(answer["text"], "Fixture final answer.");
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
    assert!(!destination.join("narration/t1-r1-thinking.md").exists());
    assert!(!destination.join("tools").exists());
    let narration = fs::read_to_string(destination.join("transcript.md")).unwrap();
    for text in [
        "**User:** Inspect the fixture.",
        "**Agent:** Checking **the fixture**.",
        "Here is the final line.",
        "First thought.",
        "Second thought.",
    ] {
        assert!(narration.contains(text), "{text}");
    }
    assert!(!narration.contains("**Thinking:**"));
    for text in ["Tools:", "echo short", "↓", "Continue."] {
        assert!(!narration.contains(text), "{text}");
    }
    let single =
        stdout(export_cli(BUNDLE_FIXTURE).args(["--select", "t1-r1", "--only", "narration"]));
    assert!(single.contains("[t1-r1-thinking](#t1-r1-thinking)"));
    assert!(single.contains("First thought."));

    let tools =
        stdout(export_cli(BUNDLE_FIXTURE).args(["--select", "t1-r1..r2", "--only", "tools"]));
    for text in [
        "`echo short` · call1",
        "echo short",
        "t1-r2-call1-result",
        "A\nB\nC\nD\n",
    ] {
        assert!(tools.contains(text), "{text}");
    }
    assert!(!tools.contains("Tools:"));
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
        "0e41f8a040b0f82560b03876f4f4de14dafce435d63b5735bfebd91b6c5c689c"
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
    let mut command = hidden_command(env!("CARGO_BIN_EXE_gevh"));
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
    assert_eq!(
        transcript
            .matches("Thinking unavailable (encrypted).")
            .count(),
        1
    );
    assert!(transcript
        .split("## Turn 1 · Round 1")
        .next()
        .unwrap()
        .contains("Thinking unavailable (encrypted)."));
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
    assert_eq!(link_count, 5);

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
    assert!(transcript.contains("Visible fixture thought."));
    assert!(!transcript.contains("**Thinking:** [t1-r1-thinking]"));
    assert!(!output.join("narration/t1-r1-thinking.md").exists());
    assert!(!items.iter().any(|item| item["kind"] == "thinking"));
    assert_eq!(
        fs::read(output.join("narration/compaction-1.md")).unwrap(),
        b"Compacted fixture summary."
    );
    assert_eq!(
        fs::read(output.join("tools/t2-r1-call1-result.md")).unwrap(),
        b"line one\nline two\nline three\nline four\n"
    );
    assert_eq!(
        fs::read(output.join("tools/t2-r1-call1-call.md")).unwrap(),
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
    assert!(!output.join("system-v2.md").exists());
    assert!(!transcript.contains("opaque-encrypted"));
    assert_eq!(
        manifest["fidelity_notes"],
        json!([
            {"item":"Unknown record types","reason":"unknown","count":1,"types":{"future_record":1}},
            {"item":"Thinking","reason":"encrypted"}
        ])
    );

    let rounds = manifest["rounds"].as_array().unwrap();
    assert_eq!(addresses(&manifest["rounds"]), ["t1-r1", "t1-r2", "t2-r1"]);
    assert_eq!(rounds[0]["source_ids"]["turn_id"], json!(["turn-1"]));
    assert_eq!(rounds[0]["source_ids"]["response_id"], json!(["resp-1"]));
    assert!(rounds[2].get("fidelity_notes").is_none());
    assert_eq!(rounds[2]["source_ids"]["turn_id"], json!(["turn-2"]));
    assert_eq!(rounds[0]["system"], "system.md");
    assert_eq!(rounds[2]["system"], "system.md");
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
    assert_eq!(calls[1]["call_path"], "tools/t2-r1-call1-call.md");
    assert_eq!(calls[1]["result_path"], "tools/t2-r1-call1-result.md");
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

fn write_codex_rollout(temp: &TestDir, name: &str, rows: &[Value]) -> PathBuf {
    let path = temp.0.join(name);
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.to_string());
        text.push('\n');
    }
    fs::write(&path, text).unwrap();
    path
}

fn codex_assistant(seq: u64, sampled: u64, response: &str, text: &str) -> Value {
    json!({
        "type": "response_item",
        "timestamp": format!("2026-12-29T16:00:{:02}.000Z", seq % 60),
        "metadata": {"history_sequence": seq, "sampled_through_sequence": sampled},
        "payload": {
            "type": "message", "role": "assistant", "phase": "final_answer",
            "id": format!("assistant-{response}"), "response_id": response,
            "content": [{"type": "output_text", "text": text}]
        }
    })
}

fn codex_usage(response: &str, turn: &str) -> Value {
    json!({
        "type": "token_usage_record",
        "timestamp": "2026-12-29T16:00:05.000Z",
        "payload": {
            "response_id": response, "turn_id": turn,
            "usage": {
                "input_tokens": 10, "cached_input_tokens": 0,
                "cache_write_input_tokens": 0, "output_tokens": 2,
                "reasoning_output_tokens": 0, "total_tokens": 12
            }
        }
    })
}

#[test]
fn codex_bundle_wait_title_unknown_metrics_and_markdown_spills() {
    let temp = TestDir::new();
    let long_prompt = format!("{}\nsecond line should stay out of title", "A".repeat(100));
    let long_cell = "c".repeat(70);
    let long_arguments = format!("{{\"cell_id\":\"{long_cell}\"}}");
    let rows = vec![
        json!({
            "type": "session_meta", "timestamp": "2026-12-29T16:00:00.000Z",
            "payload": {
                "id": "wait-fixture", "session_id": "wait-fixture",
                "timestamp": "2026-12-29T16:00:00.000Z", "cwd": "/fixture",
                "model_provider": "fixture-provider",
                "base_instructions": {"text": "Base wait rules."}
            }
        }),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.010Z","payload":{"type":"task_started","turn_id":"turn-1"}}),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.020Z",
            "metadata": {"history_sequence": 1, "sampled_through_sequence": 0},
            "payload": {
                "type": "additional_tools", "role": "developer", "id": "tools-1",
                "tools": [{"type": "function", "name": "wait", "description": "Wait"}]
            }
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.030Z",
            "payload": {
                "type": "message", "role": "user", "id": "user-1",
                "content": [{"type": "input_text", "text": long_prompt}]
            }
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.040Z",
            "metadata": {"history_sequence": 2, "sampled_through_sequence": 1, "response_id": "resp-1"},
            "payload": {
                "type": "function_call", "call_id": "call-short", "name": "wait",
                "arguments": "{\"cell_id\":\"g2:28\"}"
            }
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.050Z",
            "metadata": {"history_sequence": 3, "sampled_through_sequence": 1, "turn_id": "turn-1"},
            "payload": {"type":"function_call_output","call_id":"call-short","output":"done short"}
        }),
        codex_usage("resp-1", "turn-1"),
        codex_assistant(4, 1, "resp-2", "First answer."),
        codex_usage("resp-2", "turn-1"),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.100Z","payload":{"type":"task_complete","turn_id":"turn-1","duration_ms":50}}),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.200Z","payload":{"type":"task_started","turn_id":"turn-2"}}),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.210Z",
            "payload": {
                "type": "message", "role": "user", "id": "user-2",
                "content": [{"type": "input_text", "text": "Second prompt"}]
            }
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.220Z",
            "metadata": {"history_sequence": 4, "sampled_through_sequence": 2, "response_id": "resp-3"},
            "payload": {
                "type": "function_call", "call_id": "call-long", "name": "wait",
                "arguments": long_arguments
            }
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.230Z",
            "metadata": {"history_sequence": 5, "sampled_through_sequence": 2, "turn_id": "turn-2"},
            "payload": {
                "type": "function_call_output", "call_id": "call-long",
                "output": "line one\nline two\nline three\nline four\n"
            }
        }),
        codex_usage("resp-3", "turn-2"),
        codex_assistant(6, 2, "resp-4", "Second answer."),
        codex_usage("resp-4", "turn-2"),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.300Z","payload":{"type":"task_complete","turn_id":"turn-2","duration_ms":50}}),
    ];
    let input = write_codex_rollout(&temp, "rollout-wait.jsonl", &rows);
    let output = bundle::read(&input)
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    let title = format!("{}\u{2026}", "A".repeat(79));
    assert!(transcript.starts_with(&format!("# {title}\n\n")));
    assert!(!transcript.lines().next().unwrap().contains("second line"));
    assert_eq!(transcript.matches("`wait` · call1").count(), 2);
    assert!(!transcript.contains("Tools:"));
    assert!(!transcript.contains("\"cell_id\""));
    assert!(!transcript.contains("exit ?"));
    assert!(!transcript.contains("\\\n"));
    assert!(transcript.contains("[a0](tools/t2-r1-call1-call.md)"));
    assert!(transcript.contains("[a1](tools/t2-r1-call1-result.md)"));
    assert_eq!(
        fs::read(output.join("tools/t2-r1-call1-call.md")).unwrap(),
        long_arguments.as_bytes()
    );
    assert_eq!(
        fs::read(output.join("tools/t2-r1-call1-result.md")).unwrap(),
        b"line one\nline two\nline three\nline four\n"
    );
    let manifest = json_file(&output.join("manifest.json"));
    assert_eq!(manifest["title"], title);
    let calls = manifest["calls"].as_array().unwrap();
    assert_eq!(calls[0]["call_inline"], true);
    assert!(calls[0]["call_path"].is_null());
    assert_eq!(calls[1]["call_inline"], false);
    assert_eq!(calls[1]["call_path"], "tools/t2-r1-call1-call.md");
    assert_eq!(calls[1]["result_path"], "tools/t2-r1-call1-result.md");
}

#[test]
fn codex_system_variants_ignore_volatile_developer_instructions() {
    let temp = TestDir::new();
    let rows = vec![
        json!({
            "type": "session_meta", "timestamp": "2026-12-29T16:00:00.000Z",
            "payload": {
                "id": "variant-fixture", "session_id": "variant-fixture",
                "timestamp": "2026-12-29T16:00:00.000Z", "cwd": "/fixture",
                "model_provider": "fixture-provider",
                "base_instructions": {"text": "Base variant rules."}
            }
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.010Z",
            "metadata": {"history_sequence": 1, "sampled_through_sequence": 0},
            "payload": {
                "type": "additional_tools", "role": "developer", "id": "tools-1",
                "tools": [{"type": "function", "name": "first_tool"}]
            }
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.020Z",
            "payload": {
                "type": "message", "role": "developer", "id": "dev-1",
                "content": [{"type": "input_text", "text": "<command_sessions>running 1</command_sessions>"}]
            }
        }),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.030Z","payload":{"type":"task_started","turn_id":"turn-1"}}),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.040Z",
            "payload": {"type":"message","role":"user","id":"user-1","content":[{"type":"input_text","text":"First request."}]}
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.050Z",
            "metadata": {"history_sequence": 2, "sampled_through_sequence": 1},
            "payload": {"type":"reasoning","response_id":"resp-1","id":"reason-1","summary":[],"encrypted_content":"opaque-1"}
        }),
        codex_assistant(3, 1, "resp-1", "First answer."),
        codex_usage("resp-1", "turn-1"),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.100Z","payload":{"type":"task_complete","turn_id":"turn-1","duration_ms":10}}),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.150Z",
            "payload": {
                "type": "message", "role": "developer", "id": "dev-2",
                "content": [{"type": "input_text", "text": "<command_sessions>running 2</command_sessions>"}]
            }
        }),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.160Z","payload":{"type":"task_started","turn_id":"turn-2"}}),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.170Z",
            "payload": {"type":"message","role":"user","id":"user-2","content":[{"type":"input_text","text":"Second request."}]}
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.180Z",
            "metadata": {"history_sequence": 4, "sampled_through_sequence": 2},
            "payload": {"type":"reasoning","response_id":"resp-2","id":"reason-2","summary":[],"encrypted_content":"opaque-2"}
        }),
        codex_assistant(5, 2, "resp-2", "Second answer."),
        codex_usage("resp-2", "turn-2"),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.200Z","payload":{"type":"task_complete","turn_id":"turn-2","duration_ms":10}}),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.250Z",
            "metadata": {"history_sequence": 4, "sampled_through_sequence": 3},
            "payload": {
                "type": "additional_tools", "role": "developer", "id": "tools-2",
                "tools": [{"type": "function", "name": "second_tool"}]
            }
        }),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.260Z","payload":{"type":"task_started","turn_id":"turn-3"}}),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.270Z",
            "payload": {"type":"message","role":"user","id":"user-3","content":[{"type":"input_text","text":"Third request."}]}
        }),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.280Z",
            "metadata": {"history_sequence": 7, "sampled_through_sequence": 4},
            "payload": {"type":"reasoning","response_id":"resp-3","id":"reason-3","summary":[{"type":"summary_text","text":"Readable third thought."}]}
        }),
        codex_assistant(8, 4, "resp-3", "Third answer."),
        codex_usage("resp-3", "turn-3"),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.300Z","payload":{"type":"task_complete","turn_id":"turn-3","duration_ms":10}}),
    ];
    let input = write_codex_rollout(&temp, "rollout-variants.jsonl", &rows);
    let output = bundle::read(&input)
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    assert_eq!(
        transcript
            .matches("Thinking unavailable (encrypted).")
            .count(),
        1
    );
    assert!(transcript
        .split("## Turn 1 · Round 1")
        .next()
        .unwrap()
        .contains("Thinking unavailable (encrypted)."));
    assert!(transcript.contains("Readable third thought."));
    assert!(!transcript.contains("**Thinking:** [t3-r1-thinking]"));
    assert!(!output.join("narration/t3-r1-thinking.md").exists());
    let manifest = json_file(&output.join("manifest.json"));
    let rounds = manifest["rounds"].as_array().unwrap();
    assert_eq!(
        rounds
            .iter()
            .map(|round| round["system"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["system.md", "system.md", "system-v2.md"]
    );
    for round in &rounds[..2] {
        assert!(round.get("fidelity_notes").is_none());
    }
    assert!(!output.join("system-v3.md").exists());
    assert!(fs::read_to_string(output.join("system.md"))
        .unwrap()
        .contains("first_tool"));
    assert!(fs::read_to_string(output.join("system-v2.md"))
        .unwrap()
        .contains("second_tool"));
    assert_eq!(
        manifest["fidelity_notes"],
        json!([{"item":"Thinking","reason":"encrypted"}])
    );
}

fn assert_thinking_rendering(recording: &Path, thinking: &str, spills: bool) {
    let temp = TestDir::new();
    let output = bundle::read(recording)
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    let manifest = json_file(&output.join("manifest.json"));
    let items = manifest["items"].as_array().unwrap();
    let path = output.join("narration/t1-r1-thinking.md");
    if spills {
        assert!(transcript.contains("**Thinking:** [t1-r1-thinking](narration/t1-r1-thinking.md)"));
        assert!(!transcript.contains(thinking));
        assert_eq!(fs::read(&path).unwrap(), thinking.as_bytes());
        assert!(items.iter().any(
            |item| item["kind"] == "thinking" && item["path"] == "narration/t1-r1-thinking.md"
        ));
    } else {
        assert!(transcript.contains(thinking));
        assert!(!transcript.contains("**Thinking:**"));
        assert!(!path.exists());
        assert!(!items.iter().any(|item| item["kind"] == "thinking"));
    }
}

fn write_gev_thinking(temp: &TestDir, thinking: &str) -> PathBuf {
    let recording = temp.0.join("events.jsonl");
    let payloads = temp.0.join("payloads");
    if !payloads.exists() {
        fs::create_dir(&payloads).unwrap();
    }
    let request = json!({
        "messages": [
            {"role": "system", "content": "System rules."},
            {"role": "user", "content": "Question."}
        ],
        "model": "fixture-model"
    });
    let response = json!({
        "content": "Answer.",
        "reasoning": thinking,
        "native": {"finish_reason": "stop", "tool_calls": []}
    });
    fs::write(temp.0.join("payloads/request-1.json"), request.to_string()).unwrap();
    fs::write(
        temp.0.join("payloads/response-1.json"),
        response.to_string(),
    )
    .unwrap();
    let events = [
        json!({"kind":"session_start","ts":"2026-12-29T16:00:00.000Z","session_id":"thinking-fixture","record_seq":1,"title":"Thinking fixture","provider":"Fixture","model":"fixture-model"}),
        json!({"kind":"turn_start","ts":"2026-12-29T16:00:00.010Z","session_id":"thinking-fixture","record_seq":2,"turn_id":1,"question":"Question."}),
        json!({"kind":"request_start","ts":"2026-12-29T16:00:00.020Z","session_id":"thinking-fixture","record_seq":3,"turn_id":1,"request_id":1,"payload":"payloads/request-1.json"}),
        json!({"kind":"request_end","ts":"2026-12-29T16:00:00.030Z","session_id":"thinking-fixture","record_seq":4,"turn_id":1,"request_id":1,"response":"payloads/response-1.json","finish_reason":"stop"}),
        json!({"kind":"turn_end","ts":"2026-12-29T16:00:00.040Z","session_id":"thinking-fixture","record_seq":5,"turn_id":1}),
        json!({"kind":"session_end","ts":"2026-12-29T16:00:00.050Z","session_id":"thinking-fixture","record_seq":6}),
    ];
    fs::write(
        &recording,
        events
            .iter()
            .map(|event| format!("{event}\n"))
            .collect::<String>(),
    )
    .unwrap();
    recording
}

#[test]
fn bundled_gev_thinking_inlines_at_600_chars_and_spills_longer() {
    let temp = TestDir::new();
    for (thinking, spills) in [("s".repeat(600), false), ("l".repeat(601), true)] {
        let recording = write_gev_thinking(&temp, &thinking);
        assert_thinking_rendering(&recording, &thinking, spills);
    }
}

#[test]
fn bundled_codex_thinking_inlines_at_600_chars_and_spills_longer() {
    let temp = TestDir::new();
    for (thinking, spills) in [("s".repeat(600), false), ("l".repeat(601), true)] {
        let rows = vec![
            json!({
                "type": "session_meta", "timestamp": "2026-12-29T16:00:00.000Z",
                "payload": {
                    "id": "thinking-fixture", "session_id": "thinking-fixture",
                    "timestamp": "2026-12-29T16:00:00.000Z", "cwd": "/fixture",
                    "model_provider": "fixture-provider",
                    "base_instructions": {"text": "Base thinking rules."}
                }
            }),
            json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.010Z","payload":{"type":"task_started","turn_id":"turn-1"}}),
            json!({
                "type": "response_item", "timestamp": "2026-12-29T16:00:00.020Z",
                "payload": {
                    "type": "message", "role": "user", "id": "user-1",
                    "content": [{"type": "input_text", "text": "Question."}]
                }
            }),
            json!({
                "type": "response_item", "timestamp": "2026-12-29T16:00:00.030Z",
                "metadata": {"history_sequence": 1, "sampled_through_sequence": 1},
                "payload": {
                    "type": "reasoning", "id": "reason-1", "response_id": "resp-1",
                    "summary": [{"type": "summary_text", "text": thinking}]
                }
            }),
            codex_assistant(2, 1, "resp-1", "Answer."),
            codex_usage("resp-1", "turn-1"),
            json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.100Z","payload":{"type":"task_complete","turn_id":"turn-1","duration_ms":10}}),
        ];
        let recording = write_codex_rollout(&temp, "rollout-thinking.jsonl", &rows);
        assert_thinking_rendering(&recording, &thinking, spills);
    }
}

fn assert_spreadsheet_tool_link_labels(recording: &Path) {
    let temp = TestDir::new();
    let output = bundle::read(recording)
        .unwrap()
        .write_new(&temp.0.join("bundle"))
        .unwrap();
    let transcript = fs::read_to_string(output.join("transcript.md")).unwrap();
    let manifest = json_file(&output.join("manifest.json"));
    for (number, letter) in [(1, "a"), (26, "z"), (27, "aa")] {
        let address = format!("t1-r1-call{number}");
        for (suffix, kind) in [("0", "call"), ("1", "result")] {
            let file = format!("tools/{address}-{kind}.md");
            let link = format!("[{letter}{suffix}]({file})");
            assert!(transcript.contains(&link), "missing {link}\n{transcript}");
            assert!(output.join(&file).is_file(), "{file}");
        }
    }
    assert_eq!(manifest["calls"][26]["address"], "t1-r1-call27");
    assert_eq!(
        manifest["calls"][26]["call_path"],
        "tools/t1-r1-call27-call.md"
    );
    assert_eq!(
        manifest["calls"][26]["result_path"],
        "tools/t1-r1-call27-result.md"
    );
    assert!(!transcript.contains("[t1-r1-call27-call]"));
}

fn write_gev_tool_calls(temp: &TestDir, total: usize) -> PathBuf {
    let recording = temp.0.join("events.jsonl");
    let payloads = temp.0.join("payloads");
    if !payloads.exists() {
        fs::create_dir(&payloads).unwrap();
    }
    let commands: Vec<String> = (0..total)
        .map(|index| format!("echo call{} {}", index + 1, "x".repeat(70)))
        .collect();
    let tool_calls: Vec<Value> = commands
        .iter()
        .enumerate()
        .map(|(index, command)| {
            json!({
                "provider_call_id": format!("provider-{index}"),
                "ordinal": index,
                "name": "shell",
                "arguments": json!({"command": command}).to_string()
            })
        })
        .collect();
    let request = json!({
        "messages": [
            {"role": "system", "content": "System rules."},
            {"role": "user", "content": "Run the calls."}
        ],
        "model": "fixture-model"
    });
    let response = json!({
        "content": "Done.",
        "reasoning": "",
        "native": {
            "finish_reason": "tool_calls",
            "protocol": "openai_chat_completions_shell",
            "tool_calls": tool_calls
        }
    });
    fs::write(temp.0.join("payloads/request-1.json"), request.to_string()).unwrap();
    fs::write(
        temp.0.join("payloads/response-1.json"),
        response.to_string(),
    )
    .unwrap();
    let mut events = Vec::new();
    let mut push = |mut row: Value| {
        row["record_seq"] = json!(events.len() + 1);
        events.push(row);
    };
    push(
        json!({"kind":"session_start","ts":"2026-12-29T16:00:00.000Z","session_id":"tool-links-fixture","title":"Tool links fixture","provider":"Fixture","model":"fixture-model"}),
    );
    push(
        json!({"kind":"turn_start","ts":"2026-12-29T16:00:00.010Z","session_id":"tool-links-fixture","turn_id":1,"question":"Run the calls."}),
    );
    push(
        json!({"kind":"request_start","ts":"2026-12-29T16:00:00.020Z","session_id":"tool-links-fixture","turn_id":1,"request_id":1,"payload":"payloads/request-1.json"}),
    );
    push(
        json!({"kind":"request_end","ts":"2026-12-29T16:00:00.030Z","session_id":"tool-links-fixture","turn_id":1,"request_id":1,"response":"payloads/response-1.json","finish_reason":"tool_calls"}),
    );
    for (index, command) in commands.iter().enumerate() {
        let execution = index + 1;
        push(
            json!({"kind":"native_invocation","ts":"2026-12-29T16:00:00.040Z","session_id":"tool-links-fixture","turn_id":1,"request_id":1,"execution_id":execution,"invocation_id":execution,"provider_call_id":format!("provider-{index}"),"ordinal":index}),
        );
        push(
            json!({"kind":"execution_start","ts":"2026-12-29T16:00:00.050Z","session_id":"tool-links-fixture","turn_id":1,"execution_id":execution,"invocation_id":execution,"origin_turn":1,"origin_request":1,"command":command}),
        );
        push(
            json!({"kind":"execution_end","ts":"2026-12-29T16:00:00.060Z","session_id":"tool-links-fixture","turn_id":1,"execution_id":execution,"invocation_id":execution,"origin_turn":1,"origin_request":1,"exit_code":0,"duration_ms":10,"observation":"line one\nline two\nline three\nline four\n"}),
        );
    }
    push(
        json!({"kind":"turn_end","ts":"2026-12-29T16:00:00.070Z","session_id":"tool-links-fixture","turn_id":1}),
    );
    push(
        json!({"kind":"session_end","ts":"2026-12-29T16:00:00.080Z","session_id":"tool-links-fixture"}),
    );
    fs::write(
        &recording,
        events
            .iter()
            .map(|event| format!("{event}\n"))
            .collect::<String>(),
    )
    .unwrap();
    recording
}

fn write_codex_tool_calls(temp: &TestDir, total: usize) -> PathBuf {
    let command = format!("echo {}", "x".repeat(70));
    let mut rows = vec![
        json!({
            "type": "session_meta", "timestamp": "2026-12-29T16:00:00.000Z",
            "payload": {
                "id": "tool-links-fixture", "session_id": "tool-links-fixture",
                "timestamp": "2026-12-29T16:00:00.000Z", "cwd": "/fixture",
                "model_provider": "fixture-provider",
                "base_instructions": {"text": "Base tool rules."}
            }
        }),
        json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.010Z","payload":{"type":"task_started","turn_id":"turn-1"}}),
        json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.020Z",
            "payload": {
                "type": "message", "role": "user", "id": "user-1",
                "content": [{"type": "input_text", "text": "Run the calls."}]
            }
        }),
    ];
    for index in 0..total {
        let call_id = format!("call-{index}");
        rows.push(json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.030Z",
            "metadata": {
                "history_sequence": index * 2 + 1,
                "sampled_through_sequence": index * 2,
                "response_id": "resp-1"
            },
            "payload": {
                "type": "function_call", "call_id": call_id,
                "name": "fixture_tool",
                "arguments": json!({"command": command}).to_string()
            }
        }));
        rows.push(json!({
            "type": "response_item", "timestamp": "2026-12-29T16:00:00.040Z",
            "metadata": {
                "history_sequence": index * 2 + 2,
                "sampled_through_sequence": index * 2 + 1,
                "turn_id": "turn-1"
            },
            "payload": {
                "type": "function_call_output", "call_id": call_id,
                "output": "line one\nline two\nline three\nline four\n"
            }
        }));
    }
    let sequence = (total * 2 + 3) as u64;
    rows.push(codex_assistant(sequence, sequence - 1, "resp-1", "Done."));
    rows.push(codex_usage("resp-1", "turn-1"));
    rows.push(json!({"type":"event_msg","timestamp":"2026-12-29T16:00:00.100Z","payload":{"type":"task_complete","turn_id":"turn-1","duration_ms":10}}));
    write_codex_rollout(temp, "rollout-tool-links.jsonl", &rows)
}

#[test]
fn bundled_gev_tool_links_use_spreadsheet_call_letters_past_z() {
    let temp = TestDir::new();
    let recording = write_gev_tool_calls(&temp, 27);
    assert_spreadsheet_tool_link_labels(&recording);
}

#[test]
fn bundled_codex_tool_links_use_spreadsheet_call_letters_past_z() {
    let temp = TestDir::new();
    let recording = write_codex_tool_calls(&temp, 27);
    assert_spreadsheet_tool_link_labels(&recording);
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
    assert!(!narration.contains("Tools:"));

    let tools = stdout(codex_command(fixture).args(["--select", "t1-r1..r2", "--only", "tools"]));
    assert!(tools.contains("`echo inline` · call1"));
    assert!(!tools.contains("Tools:"));
    assert!(tools.contains("inline result"));
    assert!(!tools.contains("Fixture final answer."));
    assert!(!tools.contains("**User:**"));
    assert!(!tools.contains("**Agent:**"));
    assert!(!tools.contains("**Thinking:**"));

    let failed = stdout(codex_command(fixture).args(["--only", "failures"]));
    assert_eq!(round_headings(&failed), ["## Turn 2 · Round 1"]);
    assert!(failed.contains("**User:** Second request."));
    assert!(failed.contains("· call1\n"));
    assert!(!failed.contains("exit ?"));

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
