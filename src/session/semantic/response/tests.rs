use super::*;
use crate::session::{import, semantic::Content, Ingestor};
use serde_json::json;
use std::path::Path;

fn sample(rows: impl IntoIterator<Item = Value>) -> Ingestor {
    let mut reader = Ingestor::new("codex", Path::new("tests/fixtures/codex.jsonl")).unwrap();
    for row in rows {
        push(&mut reader, row);
    }
    reader
}

fn push(r: &mut Ingestor, row: Value) {
    r.push(format!("{row}\n").as_bytes());
}

fn item(ms: u64, seq: u64, payload: Value) -> Value {
    json!({"timestamp":ms,"type":"response_item","metadata":{"history_sequence":seq},"payload":payload})
}

fn user(ms: u64, seq: u64) -> Value {
    item(
        ms,
        seq,
        json!({"type":"message","role":"user","content":"question"}),
    )
}

fn output(ms: u64, seq: u64, cutoff: u64, key: &str) -> Value {
    let mut row = item(ms, seq, json!({"type":"reasoning","response_id":key}));
    row["metadata"]["sampled_through_sequence"] = cutoff.into();
    row
}

fn usage(ms: u64, key: &str) -> Value {
    json!({"timestamp":ms,"type":"token_usage_record","payload":{"response_id":key,"usage":{}}})
}

fn timing(s: &Session, n: usize) -> Box<ResponseTiming<'_>> {
    s.semantic()
        .filter_map(|v| match v.content {
            Content::Model(m) => m.response_timing,
            _ => None,
        })
        .nth(n - 1)
        .unwrap()
}

#[test]
fn usage_first_and_revisions_recompute_from_current_membership() {
    let mut r = sample([user(100, 1), usage(200, "a")]);
    let id = r.snapshot().activities[1].id.clone();
    let t = timing(r.snapshot(), 1);
    assert_eq!(t.accounting.elapsed, Err(NoSample));
    assert_eq!(t.accounting.observation.unwrap().line, 2);
    push(&mut r, output(300, 2, 1, "a"));
    let t = timing(r.snapshot(), 1);
    assert_eq!(t.input.unwrap().line, 1);
    assert_eq!(t.sampled_through, Some(1));
    assert_eq!(t.accounting.elapsed, Ok(Duration::from_millis(100)));
    assert_eq!(t.first_output.elapsed, Ok(Duration::from_millis(200)));
    assert_eq!(t.warning, Some(TimingWarning::AccountingBeforeOutput));
    assert!(!t.heatmap_eligible());
    push(&mut r, usage(400, "a"));
    let s = r.finish();
    assert_eq!(s.semantic_activity(&id).unwrap().duration(), None);
    let t = timing(&s, 1);
    assert_eq!(t.accounting.elapsed, Err(AmbiguousOwnership));
    assert!(t.first_output.elapsed.is_ok());
}

#[test]
fn delay_uses_last_output_and_the_unrounded_provisional_threshold() {
    for (ms, eligible) in [(6000, true), (6001, false)] {
        let mut end = usage(ms, "a");
        end["payload"]["duration_ms"] = 0.into();
        let mut r = sample([user(0, 1), output(0, 2, 1, "a"), output(5000, 3, 1, "a")]);
        let t = timing(r.snapshot(), 1);
        assert_eq!(t.first_output.elapsed, Ok(Duration::ZERO));
        assert_eq!(t.accounting.elapsed, Err(MissingEndpoint));
        assert!(!t.heatmap_eligible());
        push(&mut r, end);
        let t = timing(r.snapshot(), 1);
        assert_eq!(t.accounting.elapsed, Ok(Duration::from_millis(ms)));
        assert_eq!(t.heatmap_eligible(), eligible);
        assert_eq!(
            t.warning,
            (!eligible).then_some(TimingWarning::AccountingDelay(Duration::from_millis(1001)))
        );
        assert_eq!(
            r.snapshot()
                .semantic()
                .nth(1)
                .unwrap()
                .duration()
                .unwrap()
                .0,
            Duration::ZERO
        );
        push(&mut r, output(7000, 4, 1, "a"));
        assert_eq!(
            timing(r.snapshot(), 1).warning,
            Some(TimingWarning::AccountingBeforeOutput)
        );
        push(&mut r, output(8000, 5, 2, "a"));
        assert_eq!(
            timing(r.snapshot(), 1).accounting.elapsed,
            Err(AmbiguousOwnership)
        );
    }
}

#[test]
fn parallel_results_follow_scoped_calls_and_cutoff_without_falling_back() {
    for (bound, stamp, expected) in [
        (5, json!(700), Some(300)),
        (6, json!(700), Some(200)),
        (5, Value::Null, None),
        (5, json!(400), None),
        (5, json!(1100), None),
    ] {
        let call = |ms, seq, id| {
            let mut v = output(ms, seq, 1, "a");
            v["payload"] = json!({"type":"function_call","call_id":id,"response_id":"a"});
            v
        };
        let result = |ms, seq, id| {
            item(
                ms,
                seq,
                json!({"type":"function_call_output","call_id":id,"output":"ok"}),
            )
        };
        let mut x = result(700, 5, "x");
        x["timestamp"] = stamp;
        let mut r = sample([
            user(0, 1),
            call(100, 2, "x"),
            call(200, 3, "y"),
            usage(300, "a"),
            result(500, 4, "y"),
            x,
            user(800, 6),
            output(900, 7, bound, "b"),
            usage(1000, "b"),
        ]);
        let t = timing(r.snapshot(), 2);
        assert_eq!(
            t.accounting.elapsed.ok(),
            expected.map(Duration::from_millis)
        );
        if expected.is_some() {
            assert_eq!(t.input.unwrap().line, bound as usize + 1);
            push(&mut r, result(1050, 8, "x"));
            assert_eq!(
                timing(r.snapshot(), 2).accounting.elapsed,
                Err(AmbiguousOwnership)
            );
        }
    }
}

#[test]
fn no_unknown_newer_input_or_unmatched_result_or_reused_trigger() {
    for unknown in [
        json!({"type":"response_item","payload":{"type":"message","role":"user"}}),
        item(
            200,
            2,
            json!({"type":"function_call_output","call_id":"orphan"}),
        ),
        item(200, 2, json!({"type":"unknown"})),
    ] {
        let r = sample([
            user(100, 1),
            unknown,
            output(300, 3, 2, "a"),
            usage(350, "a"),
        ]);
        assert!(timing(r.snapshot(), 1).accounting.elapsed.is_err());
    }
    let r = sample([
        user(0, 1),
        output(1, 2, 1, "a"),
        usage(2, "a"),
        output(3, 3, 2, "b"),
        usage(4, "b"),
    ]);
    assert_eq!(
        timing(r.snapshot(), 2).accounting.elapsed,
        Err(NoFreshInput)
    );
}

#[test]
fn compaction_keeps_delayed_accounting_with_old_sample_and_requires_fresh_input() {
    let s=sample([user(0,1),output(10,2,1,"a"),
        json!({"type":"compacted","timestamp":20,"payload":{"previous_window_id":"old","window_id":"new","replacement_history":[{"type":"message","role":"user"}],"replacement_history_metadata":[{"history_sequence":3}]}}),
        output(30,4,3,"b"),usage(40,"b"),usage(50,"a"),user(60,5),output(70,6,5,"c"),usage(80,"c")]).finish();
    let old = timing(&s, 1);
    assert_eq!(old.accounting.elapsed, Ok(Duration::from_millis(50)));
    assert_eq!(old.warning, Some(TimingWarning::CompetingWork));
    assert_eq!(timing(&s, 2).accounting.elapsed, Err(NoFreshInput));
    assert!(timing(&s, 3).heatmap_eligible());
}

#[test]
fn independent_clocks_and_ambiguous_usage() {
    let mut out = output(200, 2, 1, "a");
    out["timestamp"] = Value::Null;
    let r = sample([user(100, 1), out, usage(300, "a")]);
    let t = timing(r.snapshot(), 1);
    assert_eq!(t.first_output.elapsed, Err(InvalidClock));
    assert_eq!(t.accounting.elapsed, Ok(Duration::from_millis(200)));
    assert!(!t.heatmap_eligible());
    for clock in [
        json!(50),
        json!(150),
        json!("invalid"),
        json!("2026-01-01T00:00:01Z"),
        Value::Null,
    ] {
        let mut end = usage(300, "a");
        end["timestamp"] = clock;
        let r = sample([user(100, 1), output(200, 2, 1, "a"), end]);
        let t = timing(r.snapshot(), 1);
        assert!(t.accounting.elapsed.is_err());
        assert_eq!(t.first_output.elapsed, Ok(Duration::from_millis(100)));
    }
    let r = sample([
        user(0, 1),
        output(1, 2, 1, ""),
        user(2, 3),
        output(3, 4, 3, ""),
        usage(4, "x"),
    ]);
    for n in [1, 2] {
        assert_eq!(
            timing(r.snapshot(), n).accounting.elapsed,
            Err(AmbiguousOwnership)
        );
    }
}

#[test]
fn fixture_and_incremental_model_views_agree() {
    let path = Path::new("tests/fixtures/codex.jsonl");
    let mut r = sample([]);
    for chunk in std::fs::read(path).unwrap().chunks(97) {
        r.push(chunk);
    }
    let live = r.snapshot();
    let s = import("codex", path).unwrap();
    let mut count = 0;
    for v in s.semantic() {
        if let Content::Model(m) = &v.content {
            count += 1;
            assert_eq!(v.duration(), None);
            let t = m.response_timing.as_ref().unwrap();
            assert!(t.heatmap_eligible());
            assert_eq!(t.first_output.endpoint, Endpoint::FirstProjectedOutput);
            assert_eq!(t.accounting.evidence, Evidence::Inferred);
            assert_eq!(t, &timing(live, count));
            assert_eq!(s.projection(Some(count)), live.projection(Some(count)));
            assert!(live.resolve(v.id).is_some());
        }
    }
    assert_eq!(count, 42);
    assert_eq!(timing(&s, 1).input.unwrap().line, 14);
    assert_eq!(
        timing(&s, 22).accounting.elapsed,
        Ok(Duration::from_millis(9030))
    );
}

#[test]
#[ignore = "requires GEVH_REFERENCE pointing at the private rollout"]
fn private_reference_response_intervals() {
    let path = std::env::var_os("GEVH_REFERENCE").unwrap();
    let s = import("codex", Path::new(&path)).unwrap();
    let mut count = [0; 4];
    for view in s.semantic() {
        let Content::Model(m) = &view.content else {
            continue;
        };
        assert_eq!(view.duration(), None);
        let t = m.response_timing.as_ref().unwrap();
        count[0] += 1;
        count[1] += usize::from(t.accounting.elapsed.is_ok());
        count[2] += usize::from(t.first_output.elapsed.is_ok());
        count[3] += usize::from(t.heatmap_eligible());
        assert_eq!(t.heatmap_eligible(), !matches!(count[0], 7 | 38));
        if count[0] == 7 {
            assert_eq!(t.accounting.observation.unwrap().line, 54);
            assert_eq!(t.accounting.elapsed, Err(NoSample));
        }
    }
    assert_eq!(count, [45, 44, 44, 43]);
    for (n, line, first, end, output_ms, total_ms) in [
        (1, 12, 15, 17, 2136, 2909),
        (27, 212, 215, 217, 35645, 60929),
        (38, 312, 315, 316, 5425, 35929),
        (39, 318, 321, 325, 1876, 45119),
    ] {
        let t = timing(&s, n);
        assert_eq!(t.input.unwrap().line, line);
        assert_eq!(t.first_output.observation.unwrap().line, first);
        assert_eq!(t.accounting.observation.unwrap().line, end);
        assert_eq!(t.first_output.elapsed, Ok(Duration::from_millis(output_ms)));
        assert_eq!(t.accounting.elapsed, Ok(Duration::from_millis(total_ms)));
    }
    assert_eq!(
        timing(&s, 38).warning,
        Some(TimingWarning::AccountingDelay(Duration::from_millis(30504)))
    );
}
