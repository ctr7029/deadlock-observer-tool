//! Print a replay's ranked moments from a timeline file.
//!
//! Usage: cargo run --release -p dlobs-core --example moments -- timeline.json [top]

use dlobs_core::{Moment, ScoringConfig, build_moments};
use dlobs_timeline::{EventKind, PlayerIx, Timeline};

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
    // Tuning check for the hero-to-watch rule: a suggested hero who dies is a bad pick.
    // The baseline is the simplest rule: most damage dealt plus taken.
    let dies_in = |player: PlayerIx, m: &Moment| {
        timeline.events.iter().any(|e| {
            e.tick >= m.start_tick
                && e.tick <= m.end_tick
                && matches!(e.kind, EventKind::Kill { victim, .. } if victim == player)
        })
    };
    let busiest = |m: &Moment| {
        let mut totals = vec![0i64; timeline.players.len()];
        for e in &timeline.events {
            if e.tick < m.start_tick || e.tick > m.end_tick {
                continue;
            }
            if let EventKind::Damage {
                attacker,
                victim,
                amount,
                ..
            } = e.kind
                && m.participants.contains(&attacker)
                && m.participants.contains(&victim)
            {
                totals[attacker as usize] += i64::from(amount);
                totals[victim as usize] += i64::from(amount);
            }
        }
        m.participants
            .iter()
            .copied()
            .max_by_key(|&p| totals[p as usize])
    };
    let with_kills: Vec<&Moment> = moments.iter().filter(|m| m.kills > 0).collect();
    let focus_dies = with_kills
        .iter()
        .filter(|m| m.focus.is_some_and(|p| dies_in(p, m)))
        .count();
    let baseline_dies = with_kills
        .iter()
        .filter(|m| busiest(m).is_some_and(|p| dies_in(p, m)))
        .count();
    println!(
        "hero to watch dies in {focus_dies} of {} moments with kills (most-damage baseline: {baseline_dies})",
        with_kills.len()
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
