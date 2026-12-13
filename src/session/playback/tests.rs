use super::{PlaybackAction::*, *};
use crate::session::{import, Kind};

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
