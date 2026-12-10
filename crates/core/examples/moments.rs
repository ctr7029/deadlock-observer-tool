//! Print a replay's ranked moments from a timeline file.
//!
//! Usage: cargo run --release -p dlobs-core --example moments -- timeline.json [top]

use dlobs_core::{ScoringConfig, build_moments};
use dlobs_timeline::Timeline;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("usage: moments <timeline.json> [top]");
    let top: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(25);
    let json = std::fs::read(&path).expect("could not read the timeline");
    let timeline: Timeline = serde_json::from_slice(&json).expect("not a timeline file");
    let moments = build_moments(&timeline, &ScoringConfig::default());

    let over = |floor: f32| moments.iter().filter(|m| m.score >= floor).count();
    println!(
        "{} moments: {} score 20+, {} score 40+, {} score 60+",
        moments.len(),
        over(20.0),
        over(40.0),
        over(60.0)
    );
    let mut ranked: Vec<_> = moments.iter().collect();
    ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
    for m in ranked.into_iter().take(top) {
        let focus = m
            .focus
            .map_or("-", |p| timeline.players[p as usize].hero.as_str());
        println!(
            "{:>5.1}  {:>6}-{:<6}  {:<34} {:<28} [{}]  watch {}",
            m.score,
            timeline.match_clock(m.start_tick),
            timeline.match_clock(m.end_tick),
            m.title,
            m.place,
            m.reasons.join(" · "),
            focus,
        );
    }
}
