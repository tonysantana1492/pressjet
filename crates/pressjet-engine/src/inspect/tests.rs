use std::time::Duration;

use super::*;

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn time_of(recording: &Recording, phase: Phase) -> f64 {
    recording.phases.iter().find(|(seen, _)| *seen == phase).map(|(_, ms)| *ms).expect("phase")
}

#[test]
fn off_by_default() {
    assert!(!is_on());
    assert_eq!(span(Phase::Layout, || 1), 1);
}

#[test]
fn record_switches_on_and_off() {
    let (on, _) = record(is_on);

    assert!(on);
    assert!(!is_on());
}

#[test]
fn off_after_panic() {
    let _ = std::panic::catch_unwind(|| record(|| panic!("boom")));

    assert!(!is_on());
}

#[test]
fn exclusive_time() {
    let ((), recording) = record(|| {
        span(Phase::Pagination, || {
            sleep(20);
            span(Phase::Layout, || sleep(30));
        });
    });
    let layout = time_of(&recording, Phase::Layout);
    let pagination = time_of(&recording, Phase::Pagination);

    assert!(layout >= 25.0, "layout {layout}");
    assert!((15.0..45.0).contains(&pagination), "pagination {pagination}");
    assert!(recording.total_ms >= layout + pagination);
}

#[test]
fn phases_in_fixed_order() {
    let layout: serde_json::Value =
        serde_json::from_str(include_str!("../../../../spec/fixtures/invoice.document.json"))
            .expect("fixture");
    let (pdf, recording) =
        record(|| crate::layout::generate(Some(&layout), None, &crate::limits::Limits::default()));

    assert!(pdf.expect("a PDF").starts_with(b"%PDF-"));
    let phases: Vec<Phase> = recording.phases.iter().map(|(phase, _)| *phase).collect();

    assert!(phases.windows(2).all(|pair| pair[0] < pair[1]), "{phases:?}");
    for phase in [Phase::Build, Phase::Layout, Phase::Pagination, Phase::Paint] {
        assert!(phases.contains(&phase), "{phase:?} missing");
    }
    assert!(recording.phases.iter().all(|(_, ms)| *ms >= 0.0));
}
