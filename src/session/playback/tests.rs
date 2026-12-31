use super::{PlaybackAction::*, *};
use crate::session::{import, Evidence, Kind, Link};

fn fixture(name: &str) -> (Playback, Option<Session>) {
    let (p, s) = Playback::load("codex", &Path::new("tests/fixtures").join(name)).unwrap();
    (p, Some(s))
}

fn start(p: &mut Playback, s: &mut Option<Session>, t: Instant) {
    p.control(Toggle, t, s);
    assert!(p.advance(t, s));
}

#[test]
fn interval_sources_ties_and_bounded_backlog() {
    for value in [serde_json::json!(1234), serde_json::json!("1234")] {
        let observed = timestamp(&serde_json::json!({"ts":value})).unwrap();
        assert_eq!(observed.unix_timestamp_nanos(), 1_234_000_000);
    }
    let reader = Ingestor::new("codex", Path::new("tests/fixtures/window.jsonl")).unwrap();
    let mut bytes = br#"{"timestamp":"2024-01-01T00:00:00Z"}
{"ts":"2024-01-01T01:00:00+01:00"}
{"timestamp":"2024-01-01T00:00:01.125Z"}
{"timestamp":"2024-01-01T00:00:00Z"}
{"timestamp":"bad"}
{}
"#
    .to_vec();
    bytes.extend(b"{\"timestamp\":\"2024-01-01T00:00:00Z\"}\n".repeat(100));
    bytes.extend(b"unterminated");
    let (mut p, s) = Playback::prepare("codex", reader, bytes);
    let mut s = Some(s);
    assert_eq!(p.position(1), Some((Duration::ZERO, false)));
    assert_eq!(p.position(3), Some((Duration::from_millis(1125), false)));
    for line in [0, 4, 5, 6] {
        assert_eq!(p.position(line), None);
    }
    assert_eq!(p.position(7), Some((Duration::from_millis(2125), true)));
    assert_eq!(p.total(), Some((Duration::from_millis(2375), true)));
    assert_eq!(
        p.records
            .iter()
            .take(7)
            .map(|r| r.at.as_millis())
            .collect::<Vec<_>>(),
        [0, 0, 1125, 1375, 1625, 1875, 2125]
    );
    let t = Instant::now();
    start(&mut p, &mut s, t);
    assert_eq!(p.cursor, 2);
    assert_eq!(p.position(3), None);
    assert_eq!(p.wakeup(t), Some(Duration::from_millis(1125)));
    let end = t + Duration::from_secs(3);
    assert!(p.advance(end, &mut s));
    assert_eq!(p.cursor, 66);
    assert_eq!(p.wakeup(end), Some(Duration::ZERO));
    assert!(p.advance(end, &mut s));
    assert!(!p.playing());
    assert_eq!(s.unwrap().diagnostics.last().unwrap().0, 107);
}

#[test]
fn duration_waits_for_message_completion_at_every_speed() {
    let t = Instant::now();
    for speed in SPEEDS {
        let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let bytes=br#"{"timestamp":1000,"type":"response_item","payload":{"type":"message","id":"x","role":"assistant","phase":"final_answer","content":"done"}}
{"timestamp":2000,"type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","id":"x"},"started_at_ms":12,"completed_at_ms":144}}
"#;
        let (mut p, session) = Playback::prepare("codex", reader, bytes.to_vec());
        let mut s = Some(session);
        let duration = |s: &Session| s.semantic().next().unwrap().duration().map(|v| v.0);
        let expected = Some(Duration::from_millis(132));
        assert_eq!(duration(s.as_ref().unwrap()), expected);
        while p.speed() != speed {
            p.control(if p.speed() < speed { Faster } else { Slower }, t, &mut s);
        }
        start(&mut p, &mut s, t);
        assert_eq!(duration(p.open().unwrap()), None);
        assert!(p.advance(t + Duration::from_secs(1).div_f64(speed), &mut s));
        assert_eq!(duration(s.as_ref().unwrap()), expected);
    }
}

#[test]
fn every_speed_pause_resume_reset_and_late_result() {
    let t = Instant::now();
    for (i, speed) in SPEEDS.iter().enumerate() {
        let (mut p, mut s) = fixture("context-window.jsonl");
        for _ in 0..10 {
            p.control(Slower, t, &mut s);
        }
        for _ in 0..i {
            p.control(Faster, t, &mut s);
        }
        assert_eq!(p.speed(), *speed);
        start(&mut p, &mut s, t);
        let delta = FALLBACK.div_f64(*speed);
        assert_eq!(p.wakeup(t), Some(delta));
        assert!(!p.advance(t + delta - Duration::from_micros(1), &mut s));
        assert!(p.advance(t + delta, &mut s));
        assert_eq!(p.cursor, 2);
    }
    let (mut p, mut s) = fixture("context-window.jsonl");
    assert_eq!(
        s.as_ref()
            .unwrap()
            .execution()
            .filter(|a| a.round.is_some())
            .count(),
        4
    );
    start(&mut p, &mut s, t);
    assert!(s.is_none());
    assert!(p.open().unwrap().context(1).is_none());
    let at = |ms| t + Duration::from_millis(ms);
    p.advance(at(100), &mut s);
    p.control(Toggle, at(100), &mut s);
    assert_eq!(p.wakeup(t), None);
    assert!(!p.advance(at(900), &mut s));
    p.control(Toggle, at(900), &mut s);
    p.advance(at(950), &mut s);
    p.control(Faster, at(950), &mut s);
    assert_eq!(p.wakeup(at(950)), Some(Duration::from_millis(50)));
    p.advance(at(1125), &mut s);
    p.control(Reset, at(1125), &mut s);
    assert_eq!(p.speed(), 1.);
    let session = p.open().unwrap();
    let tool = session.execution().find(|a| a.kind == Kind::Tool).unwrap();
    let id = tool.id.clone();
    assert_eq!(tool.details.len(), 1);
    assert_eq!(session.context(1).unwrap().inputs.len(), 2);
    assert!(session.context(2).is_none());
    assert!(!p.advance(at(1374), &mut s));
    assert!(p.advance(at(1375), &mut s));
    assert_eq!(p.open().unwrap().resolve(&id).unwrap().details.len(), 2);
}

fn check_capture(adapter: &str, path: &Path) {
    let expected = import(adapter, path).unwrap();
    let (mut p, s) = Playback::load(adapter, path).unwrap();
    let mut s = Some(s);
    let time = Instant::now();
    start(&mut p, &mut s, time);
    let mut ids = vec![];
    let mut prefix = Ingestor::new(adapter, path).unwrap();
    let mut offset = 0;
    while let Some(current) = p.open() {
        let end = p.records[p.cursor - 1].end;
        prefix.push(&p.bytes[offset..end]);
        offset = end;
        let reference = prefix.snapshot();
        assert_eq!(current.raw_records.len(), reference.raw_records.len());
        assert_eq!(current.content.len(), reference.content.len());
        assert_eq!(current.activities.len(), reference.activities.len());
        for (a, b) in current.execution().zip(reference.execution()) {
            assert!(a.records.iter().all(|r| r.line <= p.cursor));
            assert_eq!(a.links.len(), b.links.len());
            if let Some(r) = &a.round {
                let known = b.round.as_ref().unwrap();
                assert_eq!(r.usage, known.usage);
                assert_eq!(r.inputs.len(), known.inputs.len());
                assert!(r.inputs.iter().all(|o| o.line <= p.cursor));
            }
        }
        assert!(ids.iter().all(|id: &String| current.resolve(id).is_some()));
        ids = current.execution().map(|a| a.id.clone()).collect();
        assert!(p.advance(time + p.records[p.cursor].at, &mut s));
    }
    let actual = s.as_ref().unwrap();
    assert_eq!(
        serde_json::to_vec(actual).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    assert_eq!(actual.raw_records, expected.raw_records);
    assert_eq!(actual.content, expected.content);
    assert_eq!(p.wakeup(time), None);
    start(&mut p, &mut s, time);
    assert!(p.cursor < p.records.len());
}

#[test]
fn fixtures_match_prefixes_and_normal_import() {
    for file in [
        "codex.jsonl",
        "context-window.jsonl",
        "window.jsonl",
        "broken.jsonl",
        "gev/direct/events.jsonl",
        "gev/need/events.jsonl",
        "gev/native/basic/events.jsonl",
        "gev/native/parallel/events.jsonl",
        "gev/native/files/events.jsonl",
    ] {
        let adapter = if file.starts_with("gev") || file == "broken.jsonl" {
            "gev"
        } else {
            "codex"
        };
        check_capture(adapter, &Path::new("tests/fixtures").join(file));
    }
}

#[test]
#[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
fn private_reference() {
    let path = PathBuf::from(std::env::var_os("GEVH_REFERENCE").unwrap());
    let reference = import("codex", &path).unwrap();
    assert_eq!(reference.activities.len(), 171);
    assert_eq!(
        reference.execution().filter(|a| a.round.is_some()).count(),
        45
    );
    check_capture("codex", &path);
}

#[test]
fn context_retention_is_consistent_across_playback_prefixes() {
    let expected = [
        vec![None],
        vec![Some(1), None, None],
        vec![Some(1), Some(2), Some(2), None, None],
        vec![Some(1), Some(2), Some(2), Some(3), Some(3), None, None],
    ];
    let check = |session: &crate::session::Session, rounds: usize| {
        assert_eq!(session.access().rounds().count(), rounds);
        let context = crate::context::Context::new(session);
        for (round_index, round) in session.access().rounds().enumerate() {
            let start = context.rows[round_index].start;
            for (input_index, occurrence) in round.inputs().enumerate() {
                let input = context.input(session, start + input_index).unwrap();
                assert_eq!(
                    input.prior,
                    expected[round_index][input_index],
                    "interactive round {} input {}",
                    round_index + 1,
                    input_index + 1
                );
                assert_eq!(
                    occurrence.prior(),
                    input.prior,
                    "document round {} input {}",
                    round_index + 1,
                    input_index + 1
                );
                let markdown = occurrence.markdown();
                match input.prior {
                    Some(first) => assert!(markdown.contains(&format!(
                        "Retention: retained · {} · also in round {first:02}",
                        input.item.evidence.as_str()
                    ))),
                    None => {
                        assert!(markdown.contains("Retention: prior retention unknown"))
                    }
                }
            }
        }
    };
    let path = Path::new("tests/fixtures/context-retention.jsonl");
    let (mut playback, finalized) = Playback::load("codex", path).unwrap();
    let mut finalized = Some(finalized);
    playback.seek(playback.records[3].at, &mut finalized);
    let old_prefix = playback.open().expect("round 2 prefix").clone();
    check(&old_prefix, 2);
    playback.seek(playback.records[5].at, &mut finalized);
    check(playback.open().expect("round 3 prefix"), 3);
    let total = playback.total().unwrap().0;
    playback.seek(total, &mut finalized);
    let complete = playback
        .open()
        .or(finalized.as_ref())
        .expect("complete snapshot");
    check(complete, 4);
    let imported = import("codex", path).unwrap();
    assert_eq!(
        complete.access().markdown_context(),
        imported.access().markdown_context()
    );
    check(&old_prefix, 2);
}

#[test]
fn playback_reveals_only_observed_content_and_flushes_at_eof() {
    use serde_json::json;
    let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let mut bytes = vec![];
    for row in [
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"final_answer","duration_ms":1200,"time_to_first_token_ms":200,"content":"**abcdefghij**"}}),
        json!({"type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"summary"}]}}),
        json!({"type":"response_item","payload":{"type":"reasoning","encrypted_content":"opaque"}}),
        json!({"type":"response_item","payload":{"type":"function_call","call_id":"x","name":"read","arguments":"{\"path\":\"PLAN.md\"}"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"x","output":"1234567890123456result"}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","command":["sh","-c","command"],"aggregated_output":"1234567890123456shell"}}}),
        json!({"type":"event_msg","payload":{"type":"item_completed","item":{"type":"FileChange","changes":{"path":{"type":"update","diff":"+first\n-second\n+third"}}}}}),
        json!({"type":"world_state"}),
    ] {
        bytes.extend(format!("{row}\n").bytes());
    }
    let (mut p, s) = Playback::prepare("codex", reader, bytes);
    let mut s = Some(s);
    let t = Instant::now();
    let at = |ms| t + Duration::from_millis(ms);
    start(&mut p, &mut s, t);
    let detail = |p: &Playback, line| {
        let session = p.open().unwrap();
        let a = session
            .execution()
            .filter(|a| a.records.iter().any(|r| r.line == line))
            .min_by_key(|a| a.round.is_some())
            .unwrap();
        let view = session.semantic_activity(&a.id).unwrap();
        let (lines, pending) = crate::execution::playback_detail(
            session,
            &view,
            &crate::appearance::Theme::default().palette(),
            Some(p),
            2,
        );
        (
            lines
                .iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
            pending,
        )
    };
    assert_eq!(detail(&p, 1), ("a".into(), true));
    p.advance(at(500), &mut s);
    assert_eq!(detail(&p, 1), ("abcdef".into(), true));
    let (reasoning, pending) = detail(&p, 2);
    assert!(
        pending
            && reasoning.contains("Thinking")
            && !reasoning.contains("summary")
            && !reasoning.contains("opaque"),
        "{reasoning}"
    );
    p.advance(at(750), &mut s);
    let (call, pending) = detail(&p, 4);
    assert!(pending && !call.contains("PLAN.md") && !call.contains("Result"));
    p.advance(at(1000), &mut s);
    assert_eq!(detail(&p, 1), ("abcdefghij".into(), false));
    let (result, pending) = detail(&p, 4);
    assert!(
        pending && !result.contains("1234567890123456"),
        "tool output waited behind action arguments: {result}"
    );
    p.advance(at(1250), &mut s);
    assert!(!detail(&p, 4).0.contains("1234567890123456"));
    assert!(!detail(&p, 6).0.contains("shell"));
    p.advance(at(1500), &mut s);
    assert!(detail(&p, 4).0.ends_with("result"));
    assert!(!detail(&p, 6).0.contains("shell"));
    assert!(detail(&p, 7).0.ends_with("+first"));
    p.advance(at(1565), &mut s);
    assert!(detail(&p, 7).0.ends_with("-second"));
    p.advance(at(1750), &mut s);
    assert!(p.age(7).is_none());
    assert!(s.is_some());
}
#[test]
fn response_timing_waits_for_native_endpoints_at_every_speed() {
    use crate::session::semantic::{Content, TimingGap};
    let bytes=br#"{"timestamp":1000,"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"start"}}
{"timestamp":2000,"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"reasoning"}}
{"timestamp":4000,"type":"token_usage_record","payload":{"response_id":"r","usage":{}}}
"#;
    let t = Instant::now();
    for speed in SPEEDS {
        let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
        let (mut p, session) = Playback::prepare("codex", reader, bytes.to_vec());
        let mut s = Some(session);
        while p.speed() != speed {
            p.control(if p.speed() < speed { Faster } else { Slower }, t, &mut s);
        }
        start(&mut p, &mut s, t);
        assert!(p.open().unwrap().context(1).is_none());
        let step = Duration::from_secs(1).div_f64(speed);
        assert!(p.advance(t + step, &mut s));
        let model = p.open().unwrap().semantic().nth(1).unwrap();
        let Content::Model(m) = model.content else {
            panic!()
        };
        let timing = m.response_timing.unwrap();
        assert_eq!(timing.first_output.elapsed, Ok(Duration::from_secs(1)));
        assert_eq!(timing.accounting.observation, None);
        assert_eq!(timing.accounting.elapsed, Err(TimingGap::MissingEndpoint));
        let id = model.id.to_owned();
        assert!(p.advance(t + step * 3, &mut s));
        let model = s.as_ref().unwrap().semantic_activity(&id).unwrap();
        assert_eq!(model.duration(), None);
        let Content::Model(m) = model.content else {
            panic!()
        };
        assert_eq!(
            m.response_timing.unwrap().accounting.elapsed,
            Ok(Duration::from_secs(3))
        );
    }
}

#[test]
fn seeks_include_ties_fallbacks_and_the_unterminated_tail() {
    let reader = || Ingestor::new("codex", Path::new("tests/fixtures/window.jsonl")).unwrap();
    let mut bytes = b"{\"ts\":100}\n".repeat(90);
    bytes.extend(b"{\"ts\":101}\n{\"ts\":100}\n{}\n{\"ts\":104}\n{\"ts\":105}");
    let (mut p, s) = Playback::prepare("codex", reader(), bytes);
    let mut s = Some(s);
    for (ms, count) in [
        (0, 90),
        (1, 91),
        (250, 91),
        (251, 92),
        (501, 93),
        (751, 94),
        (752, 95),
        (0, 90),
    ] {
        p.seek(Duration::from_millis(ms), &mut s);
        assert_eq!(p.cursor, count);
        assert_eq!(p.approximate(p.elapsed()), ms > 1);
        assert_eq!(s.is_some(), count == 95);
        assert_eq!(p.open().or(s.as_ref()).unwrap().raw_records.len(), count);
    }
    let (mut p, s) = Playback::prepare("codex", reader(), b"{\"ts\":100}\n".repeat(90));
    let mut s = Some(s);
    start(&mut p, &mut s, Instant::now());
    assert_eq!(p.cursor, 64);
    p.seek(Duration::ZERO, &mut s);
    assert!(!p.playing());
    assert_eq!(s.unwrap().raw_records.len(), 90);
}

#[test]
fn seeking_matches_incremental_ingestion_in_both_directions() {
    for (adapter, name) in [
        ("codex", "codex.jsonl"),
        ("codex", "context-window.jsonl"),
        ("codex", "window.jsonl"),
        ("gev", "gev/direct/events.jsonl"),
        ("gev", "gev/need/events.jsonl"),
        ("gev", "broken.jsonl"),
    ] {
        let path = Path::new("tests/fixtures").join(name);
        let (mut p, s) = Playback::load(adapter, &path).unwrap();
        let mut s = Some(s);
        let last = p.records.len() - 1;
        for index in [0, last / 2, last / 4, last, 1, last * 3 / 4, 0, last] {
            let at = p.records[index].at;
            p.seek(at, &mut s);
            let mut reference = Ingestor::new(adapter, &path).unwrap();
            let mut start = 0;
            for r in p.records.iter().take_while(|r| r.at <= at) {
                reference.push(&p.bytes[start..r.end]);
                start = r.end;
            }
            let finished;
            let expected = if start == p.bytes.len() {
                finished = reference.finish();
                &finished
            } else {
                reference.snapshot()
            };
            let actual = p.open().or(s.as_ref()).unwrap();
            assert_eq!(s.is_some(), start == p.bytes.len());
            assert_eq!(actual.raw_records, expected.raw_records);
            assert_eq!(actual.content, expected.content);
            assert!(
                serde_json::to_vec(actual).unwrap() == serde_json::to_vec(expected).unwrap(),
                "{name} {index}"
            );
            for (a, b) in actual.semantic().zip(expected.semantic()) {
                assert_eq!(a.duration(), b.duration());
            }
        }
    }
}

#[test]
fn playback_and_seeking_follow_title_establishment_clear_and_regeneration() {
    use crate::session::SessionTitle;
    let rows = [
        serde_json::json!({"kind":"session_start","session_id":"meta","ts":"2026-12-16T00:00:00.000Z","title":null}),
        serde_json::json!({"kind":"metadata_update","session_id":"meta","ts":"2026-12-16T00:00:01.000Z","title":"Alpha"}),
        serde_json::json!({"kind":"turn_start","session_id":"meta","ts":"2026-12-16T00:00:02.000Z","turn_id":1}),
        serde_json::json!({"kind":"metadata_update","session_id":"meta","ts":"2026-12-16T00:00:03.000Z","title":null}),
        serde_json::json!({"kind":"metadata_update","session_id":"meta","ts":"2026-12-16T00:00:04.000Z","title":"Beta"}),
        serde_json::json!({"kind":"session_end","session_id":"meta","ts":"2026-12-16T00:00:05.000Z"}),
    ];
    let bytes: Vec<u8> = rows
        .iter()
        .flat_map(|row| format!("{row}\n").into_bytes())
        .collect();
    let reader = Ingestor::new("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    let (mut p, session) = Playback::prepare("gev", reader, bytes);
    assert_eq!(
        session.metadata.title,
        SessionTitle::Established("Beta".into())
    );
    let mut s = None;
    p.control(Toggle, Instant::now(), &mut s);

    fn check(p: &Playback, expected: SessionTitle) {
        let open = p.open().expect("the replayed prefix is open");
        assert_eq!(open.metadata.title, expected);
        assert_eq!(open.session_id.as_deref(), Some("meta"));
    }
    p.seek(Duration::ZERO, &mut s);
    check(&p, SessionTitle::Cleared);
    p.seek(Duration::from_millis(1500), &mut s);
    check(&p, SessionTitle::Established("Alpha".into()));
    p.seek(Duration::from_millis(3000), &mut s);
    check(&p, SessionTitle::Cleared);
    // Seeking backwards across the reset/establishment boundary rebuilds the
    // prefix, so the earlier established title is authoritative again.
    p.seek(Duration::from_millis(1500), &mut s);
    check(&p, SessionTitle::Established("Alpha".into()));
    p.seek(Duration::from_millis(4500), &mut s);
    check(&p, SessionTitle::Established("Beta".into()));
    assert!(s.is_none());
    p.seek(Duration::from_millis(5000), &mut s);
    assert!(s.is_some());
    assert_eq!(
        s.as_ref().unwrap().metadata.title,
        SessionTitle::Established("Beta".into())
    );
    assert!(p.open().is_none());
}

#[test]
fn playback_and_seeking_follow_repository_changes() {
    use crate::session::{RepositoryFileState, SessionRepository};
    let repository = |name: &str,
                      branch: Option<&str>,
                      detached: bool,
                      head: Option<&str>,
                      state: &str| {
        serde_json::json!({
            "working_dir": "/work",
            "root": format!("/work/{name}"),
            "name": name,
            "branch": branch,
            "detached": detached,
            "head": head,
            "file_status": {
                "state": state,
                "staged": false,
                "unstaged": state == "modified",
                "index": null,
                "worktree": if state == "modified" { serde_json::json!("M") } else { serde_json::Value::Null },
            },
        })
    };
    let rows = [
        serde_json::json!({"kind":"session_start","session_id":"repo-play","ts":"2026-12-17T00:00:00.000Z","repository":repository("alpha", Some("main"), false, Some("aaaa111111111111111111111111111111111111"), "clean")}),
        serde_json::json!({"kind":"turn_start","session_id":"repo-play","ts":"2026-12-17T00:00:01.000Z","turn_id":1}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-play","ts":"2026-12-17T00:00:02.000Z","repository":repository("beta", Some("dev"), false, Some("bbbb222222222222222222222222222222222222"), "modified")}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-play","ts":"2026-12-17T00:00:03.000Z","repository":null}),
        serde_json::json!({"kind":"repository_update","session_id":"repo-play","ts":"2026-12-17T00:00:04.000Z","repository":repository("gamma", None, true, Some("cccc333333333333333333333333333333333333"), "staged_modified")}),
        serde_json::json!({"kind":"session_end","session_id":"repo-play","ts":"2026-12-17T00:00:05.000Z"}),
    ];
    let bytes: Vec<u8> = rows
        .iter()
        .flat_map(|row| format!("{row}\n").into_bytes())
        .collect();
    let reader = Ingestor::new("gev", Path::new("tests/fixtures/gev/direct/events.jsonl")).unwrap();
    let (mut p, session) = Playback::prepare("gev", reader, bytes);
    let present = session.metadata.repository.repository().unwrap();
    assert_eq!(present.name.as_deref(), Some("gamma"));
    assert_eq!(
        present.file_status.state,
        RepositoryFileState::StagedModified
    );
    let mut s = None;

    fn check(p: &Playback, name: &str, state: RepositoryFileState) {
        let open = p.open().expect("the replayed prefix is open");
        assert_eq!(open.session_id.as_deref(), Some("repo-play"));
        let repository = open.metadata.repository.repository().unwrap();
        assert_eq!(repository.name.as_deref(), Some(name));
        assert_eq!(repository.file_status.state, state);
    }
    p.seek(Duration::ZERO, &mut s);
    check(&p, "alpha", RepositoryFileState::Clean);
    p.seek(Duration::from_millis(1500), &mut s);
    check(&p, "alpha", RepositoryFileState::Clean);
    p.seek(Duration::from_millis(2500), &mut s);
    check(&p, "beta", RepositoryFileState::Modified);
    p.seek(Duration::from_millis(3000), &mut s);
    assert_eq!(
        p.open().unwrap().metadata.repository,
        SessionRepository::Cleared
    );
    p.seek(Duration::from_millis(4500), &mut s);
    check(&p, "gamma", RepositoryFileState::StagedModified);
    assert_eq!(
        p.open()
            .unwrap()
            .metadata
            .repository
            .repository()
            .unwrap()
            .branch_label(),
        "detached"
    );
    // Seeking backwards rebuilds the prefix, so earlier repository metadata is
    // authoritative again; seeking forward reaches each later boundary in turn.
    p.seek(Duration::from_millis(1500), &mut s);
    check(&p, "alpha", RepositoryFileState::Clean);
    p.seek(Duration::from_millis(2500), &mut s);
    check(&p, "beta", RepositoryFileState::Modified);
    assert!(s.is_none());
    p.seek(Duration::from_millis(5000), &mut s);
    assert!(s.is_some());
    let finalized = s.as_ref().unwrap();
    assert_eq!(
        finalized
            .metadata
            .repository
            .repository()
            .unwrap()
            .name
            .as_deref(),
        Some("gamma")
    );
    assert!(p.open().is_none());
}

#[test]
fn playback_and_seeking_follow_codex_cwd_updates_with_session_start_git() {
    let head = "abcdef1234567890abcdef1234567890abcdef12";
    let rows = [
        serde_json::json!({"type":"session_meta","timestamp":"2026-12-17T00:00:00.000Z","payload":{"id":"thread-play","cwd":"/work/alpha","git":{"branch":"main","commit_hash":head}}}),
        serde_json::json!({"type":"turn_context","timestamp":"2026-12-17T00:00:01.000Z","payload":{"turn_id":"t1","cwd":"/work/beta"}}),
        serde_json::json!({"type":"turn_context","timestamp":"2026-12-17T00:00:02.000Z","payload":{"turn_id":"t2","cwd":"/work/gamma"}}),
        serde_json::json!({"type":"event_msg","timestamp":"2026-12-17T00:00:03.000Z","payload":{"type":"task_started","turn_id":"t2"}}),
    ];
    let bytes: Vec<u8> = rows
        .iter()
        .flat_map(|row| format!("{row}\n").into_bytes())
        .collect();
    let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let (mut p, session) = Playback::prepare("codex", reader, bytes);
    assert_eq!(session.metadata.working_dir.as_deref(), Some("/work/gamma"));
    let check = |p: &Playback, cwd: &str| {
        let open = p.open().expect("the replayed prefix is open");
        assert_eq!(open.metadata.working_dir.as_deref(), Some(cwd));
        let repository = open.metadata.repository.repository().unwrap();
        assert_eq!(repository.branch.as_deref(), Some("main"));
        assert_eq!(repository.head.as_deref(), Some(head));
        assert_eq!(repository.root, None);
        assert_eq!(repository.name, None);
        assert_eq!(
            open.metadata.title,
            crate::session::SessionTitle::Unavailable
        );
    };
    let mut finalized = None;
    p.seek(Duration::ZERO, &mut finalized);
    check(&p, "/work/alpha");
    p.seek(Duration::from_millis(1500), &mut finalized);
    check(&p, "/work/beta");
    p.seek(Duration::from_millis(2500), &mut finalized);
    check(&p, "/work/gamma");
    // Seeking backwards rebuilds the prefix, so earlier recorded cwd returns.
    p.seek(Duration::from_millis(500), &mut finalized);
    check(&p, "/work/alpha");
    assert!(finalized.is_none());
}

fn command_parent(session: &Session) -> Option<(String, Evidence)> {
    session
        .activities
        .iter()
        .filter(|activity| activity.kind == Kind::Command)
        .flat_map(|activity| activity.links.iter())
        .find_map(|link| match link {
            Link::Parent { parent, evidence } => Some((parent.clone(), *evidence)),
            _ => None,
        })
}

#[test]
fn playback_seek_and_resume_prefixes_reconcile_command_links() {
    let t0 = 1_767_225_600_000u64;
    let rows = vec![
        serde_json::json!({
            "type": "response_item",
            "timestamp": t0.to_string(),
            "metadata": {},
            "payload": {
                "type": "function_call",
                "name": "exec",
                "call_id": "call-a",
                "arguments": "{\"cmd\":\"alpha\"}",
                "turn_id": "t1",
            },
        }),
        serde_json::json!({
            "type": "event_msg",
            "timestamp": (t0 + 100).to_string(),
            "payload": {
                "type": "item_completed",
                "started_at_ms": t0 + 100,
                "completed_at_ms": t0 + 150,
                "turn_id": "t1",
                "item": {
                    "type": "CommandExecution",
                    "id": "cmd-alpha",
                    "command": "alpha",
                    "cwd": "C:/repo",
                    "aggregated_output": "",
                    "status": "completed",
                    "exit_code": 0,
                },
            },
        }),
        serde_json::json!({
            "type": "event_msg",
            "timestamp": (t0 + 300).to_string(),
            "payload": {
                "type": "token_count",
                "info": {"last_token_usage": {"input_tokens": 1}},
            },
        }),
    ];
    let bytes: Vec<u8> = rows
        .iter()
        .flat_map(|row| format!("{row}\n").into_bytes())
        .collect();
    let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let (mut p, finalized) = Playback::prepare("codex", reader, bytes.clone());
    let tool_id = finalized
        .activities
        .iter()
        .find(|activity| activity.kind == Kind::Tool)
        .unwrap()
        .id
        .clone();
    let expected = Some((tool_id, Evidence::Inferred));
    assert_eq!(command_parent(&finalized), expected);
    let mut finalized = Some(finalized);

    let mut reference = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let split: usize = rows[..2].iter().map(|row| format!("{row}\n").len()).sum();
    reference.push(&bytes[..split]);
    assert_eq!(command_parent(reference.snapshot()), expected);

    let completion_at = p.records[1].at;
    p.seek(completion_at, &mut finalized);
    let open = p.open().expect("completion prefix remains open");
    assert_eq!(command_parent(open), expected);
    assert_eq!(
        serde_json::to_vec(open).unwrap(),
        serde_json::to_vec(reference.snapshot()).unwrap()
    );

    p.seek(Duration::ZERO, &mut finalized);
    let open = p.open().expect("initial prefix remains open");
    assert!(open
        .activities
        .iter()
        .all(|activity| activity.kind != Kind::Command));
    assert_eq!(command_parent(open), None);

    p.seek(completion_at, &mut finalized);
    let open = p.open().expect("resumed prefix remains open");
    assert_eq!(command_parent(open), expected);

    p.seek(p.total().unwrap().0, &mut finalized);
    assert!(finalized.is_some());
    assert_eq!(command_parent(finalized.as_ref().unwrap()), expected);
}

fn reveal_stamp(ms: u64) -> String {
    format!("2026-01-01T00:00:{:02}.{:03}Z", ms / 1000, ms % 1000)
}

fn reveal_bytes(rows: &[serde_json::Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for row in rows {
        bytes.extend(format!("{row}\n").into_bytes());
    }
    bytes
}

fn reveal_round(
    p: &Playback,
    rate: u32,
    settings: &crate::detail_settings::DetailSettings,
    expansion: &std::collections::BTreeMap<String, bool>,
    reveals: &std::collections::BTreeSet<String>,
    auto: crate::execution::AutoReveal,
) -> (String, bool) {
    let snapshot = p.open().expect("playback prefix is open");
    let round = snapshot.access().rounds().next().expect("a round exists");
    let palette = crate::appearance::Theme::default().palette();
    let (_header, detail) = crate::execution::round_detail_with_header(
        snapshot,
        round,
        &palette,
        Some(p),
        rate,
        settings,
        (expansion, reveals, None, auto),
    );
    (
        detail
            .lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
        detail.pending,
    )
}

fn reveal_message_row(
    ms: u64,
    history: u64,
    id: &str,
    phase: &str,
    content: &str,
    duration_ms: u64,
) -> serde_json::Value {
    serde_json::json!({
        "timestamp": reveal_stamp(ms),
        "type": "response_item",
        "metadata": {"history_sequence": history, "sampled_through_sequence": 1},
        "payload": {
            "type": "message",
            "role": "assistant",
            "id": id,
            "phase": phase,
            "response_id": "r1",
            "content": content,
            "duration_ms": duration_ms,
            "time_to_first_token_ms": 200,
        }
    })
}

fn two_message_recording() -> (Playback, Option<Session>) {
    let rows = [
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"go"}}),
        reveal_message_row(1000, 2, "m1", "commentary", &"A".repeat(20), 1200),
        reveal_message_row(1100, 3, "m2", "final_answer", &"B".repeat(20), 1200),
        serde_json::json!({"timestamp": reveal_stamp(10000),"type":"world_state"}),
    ];
    let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let (mut p, session) = Playback::prepare("codex", reader, reveal_bytes(&rows));
    let mut s = Some(session);
    let t = Instant::now();
    start(&mut p, &mut s, t);
    p.advance(t + Duration::from_millis(1200), &mut s);
    (p, s)
}

#[test]
fn adjacent_text_sections_reveal_sequentially() {
    let rows = [
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"go"}}),
        reveal_message_row(1000, 2, "m1", "commentary", &"A".repeat(20), 2200),
        reveal_message_row(1000, 3, "m2", "final_answer", &"B".repeat(20), 2200),
        serde_json::json!({"timestamp": reveal_stamp(10000),"type":"world_state"}),
    ];
    let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let (mut p, session) = Playback::prepare("codex", reader, reveal_bytes(&rows));
    let mut s = Some(session);
    let t = Instant::now();
    start(&mut p, &mut s, t);
    let settings = crate::detail_settings::DetailSettings::default();
    let expansion = std::collections::BTreeMap::new();
    let reveals = std::collections::BTreeSet::new();
    p.advance(t + Duration::from_millis(1000), &mut s);
    p.advance(t + Duration::from_millis(2000), &mut s);
    let (text, pending) = reveal_round(
        &p,
        60,
        &settings,
        &expansion,
        &reveals,
        crate::execution::AutoReveal::Off,
    );
    assert!(pending, "first section still animating");
    assert!(text.contains("AAAAAAAAAA"), "{text}");
    assert!(!text.contains(&"A".repeat(20)), "{text}");
    assert!(!text.contains('B'), "second section revealed early: {text}");
    p.advance(t + Duration::from_millis(3000), &mut s);
    let (text, pending) = reveal_round(
        &p,
        60,
        &settings,
        &expansion,
        &reveals,
        crate::execution::AutoReveal::Off,
    );
    assert!(pending, "second section started animating");
    assert!(text.contains(&"A".repeat(20)), "{text}");
    assert!(text.contains("BB"), "{text}");
    assert!(!text.contains(&"B".repeat(20)), "{text}");
    p.advance(t + Duration::from_millis(5000), &mut s);
    let (text, pending) = reveal_round(
        &p,
        60,
        &settings,
        &expansion,
        &reveals,
        crate::execution::AutoReveal::Off,
    );
    assert!(!pending, "{text}");
    assert!(text.contains(&"A".repeat(20)), "{text}");
    assert!(text.contains(&"B".repeat(20)), "{text}");
}

#[test]
fn tool_result_appears_whole_at_due_time() {
    let output = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ!!";
    let rows = [
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"run"}}),
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"response_item","metadata":{"history_sequence":2,"sampled_through_sequence":1},"payload":{"type":"function_call","call_id":"x","name":"exec","arguments":"{}","response_id":"r1"}}),
        serde_json::json!({"timestamp": reveal_stamp(2000),"type":"response_item","metadata":{"history_sequence":3},"payload":{"type":"function_call_output","call_id":"x","output":output}}),
        serde_json::json!({"timestamp": reveal_stamp(8000),"type":"world_state"}),
    ];
    let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let (mut p, session) = Playback::prepare("codex", reader, reveal_bytes(&rows));
    let mut s = Some(session);
    let t = Instant::now();
    start(&mut p, &mut s, t);
    p.advance(t + Duration::from_millis(2000), &mut s);
    let snapshot = p.open().unwrap();
    let tool = snapshot
        .execution()
        .find(|activity| activity.kind == crate::session::Kind::Tool)
        .expect("tool activity");
    let view = snapshot.semantic_activity(&tool.id).unwrap();
    let (lines, pending) = crate::execution::playback_detail(
        snapshot,
        &view,
        &crate::appearance::Theme::default().palette(),
        Some(&p),
        60,
    );
    let text = lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains(output), "tool result was partial: {text}");
    assert!(!pending, "{text}");
}

#[test]
fn sequential_reveal_catches_up_to_delivered_record_frontier() {
    let rows = [
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"go"}}),
        reveal_message_row(1000, 2, "m1", "commentary", &"A".repeat(20), 10200),
        reveal_message_row(1100, 3, "m2", "final_answer", &"B".repeat(20), 10200),
        reveal_message_row(1200, 4, "m3", "commentary", &"C".repeat(20), 10200),
        reveal_message_row(1300, 5, "m4", "final_answer", &"D".repeat(20), 10200),
        serde_json::json!({"timestamp": reveal_stamp(1400),"type":"world_state"}),
        serde_json::json!({"timestamp": reveal_stamp(1500),"type":"world_state"}),
        serde_json::json!({"timestamp": reveal_stamp(10000),"type":"world_state"}),
    ];
    let reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let (mut p, session) = Playback::prepare("codex", reader, reveal_bytes(&rows));
    let mut s = Some(session);
    let t = Instant::now();
    start(&mut p, &mut s, t);
    let settings = crate::detail_settings::DetailSettings::default();
    let expansion = std::collections::BTreeMap::new();
    let reveals = std::collections::BTreeSet::new();
    let bound = crate::execution::MAX_REVEAL_RECORD_LAG;
    // At 1300 ms frontier is 6: A (record 3) is 3 behind and completes by
    // catch-up; B (record 4) starts at lag 2; C and D stay unrevealed.
    p.advance(t + Duration::from_millis(1300), &mut s);
    let (text, pending) = reveal_round(
        &p,
        60,
        &settings,
        &expansion,
        &reveals,
        crate::execution::AutoReveal::Off,
    );
    assert!(pending, "{text}");
    assert!(text.contains(&"A".repeat(20)), "{text}");
    assert!(
        text.contains('B') && !text.contains(&"B".repeat(20)),
        "animating record 4 should be partial: {text}"
    );
    assert!(!text.contains('C'), "{text}");
    assert!(!text.contains('D'), "{text}");
    assert!(6usize.saturating_sub(4) <= bound);
    // At 1400 ms frontier is 7: B (record 4) is 3 behind and completes; C
    // (record 5) starts at lag 2.
    p.advance(t + Duration::from_millis(1400), &mut s);
    let (text, _) = reveal_round(
        &p,
        60,
        &settings,
        &expansion,
        &reveals,
        crate::execution::AutoReveal::Off,
    );
    assert!(text.contains(&"B".repeat(20)), "{text}");
    assert!(
        text.contains('C') && !text.contains(&"C".repeat(20)),
        "animating record 5 should be partial: {text}"
    );
    assert!(!text.contains('D'), "{text}");
    assert!(7usize.saturating_sub(5) <= bound);
    // At 1500 ms frontier is 8: C (record 5) is 3 behind and completes; D
    // (record 6) starts at lag 2.
    p.advance(t + Duration::from_millis(1500), &mut s);
    let (text, _) = reveal_round(
        &p,
        60,
        &settings,
        &expansion,
        &reveals,
        crate::execution::AutoReveal::Off,
    );
    assert!(text.contains(&"C".repeat(20)), "{text}");
    assert!(text.contains('D'), "D did not start: {text}");
    assert!(!text.contains(&"D".repeat(20)), "{text}");
    assert!(8usize.saturating_sub(6) <= bound);
}

#[test]
fn seek_rederives_sequential_reveal_without_stale_queue() {
    let reader_fixture = || Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    let rows = [
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
        serde_json::json!({"timestamp": reveal_stamp(0),"type":"response_item","metadata":{"history_sequence":1},"payload":{"type":"message","role":"user","content":"go"}}),
        reveal_message_row(1000, 2, "m1", "commentary", &"A".repeat(20), 1200),
        reveal_message_row(1100, 3, "m2", "final_answer", &"B".repeat(20), 1200),
        serde_json::json!({"timestamp": reveal_stamp(10000),"type":"world_state"}),
    ];
    let (mut p, session) = Playback::prepare("codex", reader_fixture(), reveal_bytes(&rows));
    let mut s = Some(session);
    let settings = crate::detail_settings::DetailSettings::default();
    let expansion = std::collections::BTreeMap::new();
    let reveals = std::collections::BTreeSet::new();
    let render = |p: &Playback| {
        reveal_round(
            p,
            60,
            &settings,
            &expansion,
            &reveals,
            crate::execution::AutoReveal::Off,
        )
    };
    // Forward seek marks all delivered content complete.
    p.seek(Duration::from_millis(3000), &mut s);
    let (text, pending) = render(&p);
    assert!(!pending, "{text}");
    assert!(text.contains(&"A".repeat(20)), "{text}");
    assert!(text.contains(&"B".repeat(20)), "{text}");
    // Backward seek re-derives the prefix and replays sequentially.
    p.seek(Duration::from_millis(500), &mut s);
    let t = Instant::now();
    p.control(Toggle, t, &mut s);
    p.advance(t + Duration::from_millis(700), &mut s);
    let (text, pending) = render(&p);
    assert!(pending, "{text}");
    assert!(text.contains("AAAAA"), "{text}");
    assert!(!text.contains(&"A".repeat(20)), "{text}");
    assert!(!text.contains('B'), "{text}");
    p.advance(t + Duration::from_millis(1500), &mut s);
    let (text, pending) = render(&p);
    assert!(pending, "{text}");
    assert!(text.contains(&"A".repeat(20)), "{text}");
    assert!(text.contains("BB"), "{text}");
    assert!(!text.contains(&"B".repeat(20)), "{text}");
}

#[test]
fn folded_or_hidden_sections_do_not_stall_the_reveal_queue() {
    use crate::detail_settings::{SectionKind, SectionState};
    let (mut p, s) = two_message_recording();
    let _ = s;
    let settings = crate::detail_settings::DetailSettings::default();
    let expansion = std::collections::BTreeMap::new();
    let reveals = std::collections::BTreeSet::new();
    for state in [SectionState::Hide, SectionState::Fold] {
        let mut settings = settings.clone();
        settings.set_section(SectionKind::Progress, state);
        settings.set_section(SectionKind::FinalAnswer, SectionState::Open);
        let (text, pending) = reveal_round(
            &p,
            60,
            &settings,
            &expansion,
            &reveals,
            crate::execution::AutoReveal::Off,
        );
        assert!(pending, "{state:?}: second section did not animate: {text}");
        assert!(text.contains("BBB"), "{state:?}: {text}");
        assert!(!text.contains(&"B".repeat(20)), "{state:?}: {text}");
        assert!(!text.contains("AAAAA"), "{state:?}: hidden content shown: {text}");
    }
    // A manually folded (auto-unfold suppressed) Progress section is skipped by
    // the queue; the later Final Answer section animates instead.
    let snapshot = p.open().unwrap();
    let round = snapshot.access().rounds().next().unwrap();
    let original = crate::session::document::round(snapshot, &round);
    let progress_key = original
        .blocks
        .iter()
        .find_map(|block| {
            (block.section_kind == Some(SectionKind::Progress))
                .then(|| block.section_key.clone())
        })
        .expect("progress section");
    let mut expansion = std::collections::BTreeMap::new();
    expansion.insert(progress_key, false);
    let mut settings = settings;
    settings.set_section(SectionKind::Progress, SectionState::Open);
    settings.set_section(SectionKind::FinalAnswer, SectionState::Open);
    let frontier = p.delivered_records();
    let (text, pending) = reveal_round(
        &p,
        60,
        &settings,
        &expansion,
        &reveals,
        crate::execution::AutoReveal::Frontier(frontier),
    );
    assert!(pending, "{text}");
    assert!(text.contains("BBB"), "{text}");
    assert!(!text.contains("AAAAA"), "{text}");
    let _ = &mut p;
}

#[test]
fn gev_request_span_paces_tool_call_arguments_in_activity_detail() {
    let path = "tests/fixtures/gev/native/basic/events.jsonl";
    let raw = std::fs::read_to_string(path).unwrap();
    let mut rows: Vec<serde_json::Value> = raw
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let stamp = |ms: u64| format!("2026-12-26T09:30:{:02}.{:03}Z", ms / 1000, ms % 1000);
    for row in &mut rows {
        let kind = row["kind"].as_str().unwrap_or("");
        let request = row["request_id"].as_u64();
        let ms = match (kind, request) {
            ("session_start" | "metadata_update" | "turn_start", _) => 0,
            ("request_start", Some(1)) => 1000,
            ("request_end", Some(1)) => {
                row["duration_ms"] = serde_json::json!(1200);
                row["time_to_first_token_ms"] = serde_json::json!(200);
                2200
            }
            ("native_invocation", Some(1)) => 2205,
            ("execution_start", Some(1)) => 2210,
            ("execution_end", Some(1)) => 2220,
            ("native_result", Some(1)) => 2220,
            ("native_batch", Some(1)) => 2220,
            ("request_start", Some(2)) => 2300,
            ("request_end", Some(2)) => {
                row["duration_ms"] = serde_json::json!(400);
                row["time_to_first_token_ms"] = serde_json::json!(100);
                2400
            }
            ("turn_end" | "session_end", _) => 2500,
            _ => continue,
        };
        row["ts"] = serde_json::json!(stamp(ms));
    }
    rows.push(serde_json::json!({
        "kind": "metadata_update",
        "session_id": "18f5000000000001",
        "title": "later",
        "ts": stamp(2600)
    }));
    let mut bytes = Vec::new();
    for row in &rows {
        bytes.extend(format!("{row}\n").into_bytes());
    }
    let reader = Ingestor::new("gev", Path::new(path)).unwrap();
    let (mut p, full) = Playback::prepare("gev", reader, bytes);
    let mut s = Some(full.clone());
    let t = Instant::now();
    start(&mut p, &mut s, t);
    let palette = crate::appearance::Theme::default().palette();
    let tool = full
        .execution()
        .find(|activity| activity.kind == Kind::Tool)
        .expect("tool activity");
    let tool_id = tool.id.clone();

    // Inside the request window the activity's tool-call arguments reveal over
    // their share of the span (50% of 1000 ms after the 12/24 token split).
    p.advance(t + Duration::from_millis(1450), &mut s);
    let view = full.semantic_activity(&tool_id).unwrap();
    let full_lines = crate::execution::playback_detail(&full, &view, &palette, None, 1).0;
    let (partial_lines, pending) =
        crate::execution::playback_detail(&full, &view, &palette, Some(&p), 1);
    let full_text = full_lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let partial = partial_lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(pending, "{partial}");
    assert!(full_text.contains("printf"), "{full_text}");
    assert!(partial.contains("printf"), "{partial}");
    assert_ne!(partial, full_text, "{partial}");

    // By request_end the arguments are complete and no longer pending.
    p.advance(t + Duration::from_millis(2200), &mut s);
    let snapshot = p.open().expect("prefix at request_end");
    let view = snapshot.semantic_activity(&tool_id).unwrap();
    let (done, pending) =
        crate::execution::playback_detail(snapshot, &view, &palette, Some(&p), 1);
    let stable = crate::execution::playback_detail(snapshot, &view, &palette, None, 1).0;
    let done = done
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let stable = stable
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!pending, "{done}");
    assert_eq!(done, stable);
    assert!(done.contains("printf"), "{done}");
}

#[test]
fn gev_request_text_stays_in_request_window_and_splits_thinking_share() {
    let path = "tests/fixtures/gev/native/basic/events.jsonl";
    let raw = std::fs::read_to_string(path).unwrap();
    let mut rows: Vec<serde_json::Value> = raw
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let stamp = |ms: u64| format!("2026-12-26T09:30:{:02}.{:03}Z", ms / 1000, ms % 1000);
    for row in &mut rows {
        let kind = row["kind"].as_str().unwrap_or("");
        let request = row["request_id"].as_u64();
        let ms = match (kind, request) {
            ("session_start" | "metadata_update" | "turn_start", _) => 0,
            ("request_start", Some(1)) => 1000,
            ("request_end", Some(1)) => {
                row["duration_ms"] = serde_json::json!(1000);
                row["time_to_first_token_ms"] = serde_json::json!(200);
                row["usage"] = serde_json::json!({
                    "prompt_tokens": 120,
                    "completion_tokens": 100,
                    "completion_tokens_details": {"reasoning_tokens": 60}
                });
                2000
            }
            ("native_invocation", Some(1)) => 2005,
            ("execution_start", Some(1)) => 2010,
            ("execution_end", Some(1)) => 2020,
            ("native_result", Some(1)) => 2020,
            ("native_batch", Some(1)) => 2020,
            ("request_start", Some(2)) => 3000,
            ("request_end", Some(2)) => {
                row["duration_ms"] = serde_json::json!(400);
                row["time_to_first_token_ms"] = serde_json::json!(100);
                3400
            }
            ("turn_end" | "session_end", _) => 3500,
            _ => continue,
        };
        row["ts"] = serde_json::json!(stamp(ms));
    }
    let mut bytes = Vec::new();
    for row in &rows {
        bytes.extend(format!("{row}\n").into_bytes());
    }
    let reader = Ingestor::new("gev", Path::new(path)).unwrap();
    let (mut p, full) = Playback::prepare("gev", reader, bytes);
    let mut s = Some(full.clone());
    let t = Instant::now();
    start(&mut p, &mut s, t);
    let settings = crate::detail_settings::DetailSettings::default();
    let expansion = std::collections::BTreeMap::new();
    let reveals = std::collections::BTreeSet::new();
    let render = |snapshot: &Session, p: &Playback| {
        let round = snapshot.access().rounds().next().expect("round exists");
        let palette = crate::appearance::Theme::default().palette();
        let (_header, detail) = crate::execution::round_detail_with_header(
            snapshot,
            round,
            &palette,
            Some(p),
            60,
            &settings,
            (&expansion, &reveals, None, crate::execution::AutoReveal::Off),
        );
        (
            detail
                .lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
            detail.pending,
        )
    };
    let thinking = "Check the fixture output with a simple command.";
    let content = "Inspecting the fixture output.";

    // Before request_start + ttft nothing from the request is visible yet.
    p.advance(t + Duration::from_millis(1100), &mut s);
    let (text, pending) = render(&full, &p);
    assert!(pending, "{text}");
    assert!(!text.contains("Check the"), "{text}");
    assert!(!text.contains("Inspecting"), "{text}");
    assert!(!text.contains("printf"), "{text}");

    // At half of the request window (0.5 / 0.6 through thinking's token share).
    p.advance(t + Duration::from_millis(1600), &mut s);
    let (text, pending) = render(&full, &p);
    assert!(pending, "{text}");
    let visible = (1..=thinking.len())
        .rev()
        .find(|&len| text.contains(&thinking[..len]))
        .unwrap_or(0);
    assert!(
        (37..=42).contains(&visible),
        "thinking token share 0.6 should show ~83% of {thinking:?} at 50% of span, showed {visible}: {text}"
    );
    assert!(!text.contains(content), "{text}");
    assert!(!text.contains("printf"), "{text}");

    // Once the token share is consumed, thinking is complete and content runs next.
    p.advance(t + Duration::from_millis(1700), &mut s);
    let (text, pending) = render(&full, &p);
    assert!(pending, "{text}");
    assert!(text.contains(thinking), "{text}");
    assert!(!text.contains(content), "{text}");
    assert!(!text.contains("printf"), "{text}");

    // At request_end, all request text sections are complete immediately.
    p.advance(t + Duration::from_millis(2000), &mut s);
    let snapshot = p.open().expect("prefix at request_end");
    let (text, pending) = render(snapshot, &p);
    assert!(!pending, "{text}");
    assert!(text.contains(thinking), "{text}");
    assert!(text.contains(content), "{text}");
    assert!(text.contains("printf"), "{text}");

    // During tool execution (native_invocation / execution_start), none of the
    // request text is still revealing.
    p.advance(t + Duration::from_millis(2010), &mut s);
    let snapshot = p.open().expect("prefix during execution");
    let (text, pending) = render(snapshot, &p);
    assert!(!pending, "{text}");
    assert!(text.contains(thinking), "{text}");
    assert!(text.contains(content), "{text}");
    assert!(text.contains("printf"), "{text}");
}
