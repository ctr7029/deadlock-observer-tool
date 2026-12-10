//! Golden test against the project's reference replay (match 147312234, build 10932).
//!
//! Replays are not committed, so this only runs when `DLOBS_SAMPLE_REPLAY` points at
//! the file:
//!
//! ```text
//! DLOBS_SAMPLE_REPLAY=/path/to/147312234.dem cargo test --release -p dlobs-extract
//! ```

use std::path::PathBuf;

use dlobs_extract::{Options, extract};
use dlobs_timeline::{EventKind, ObjectiveKind};

#[test]
fn the_reference_replay_extracts_to_known_counts() {
    let Some(path) = std::env::var_os("DLOBS_SAMPLE_REPLAY").map(PathBuf::from) else {
        eprintln!("DLOBS_SAMPLE_REPLAY is not set; skipping the golden test");
        return;
    };
    let timeline = extract(&path, &Options { no_catalog: true }).expect("the sample extracts");
    let count =
        |pred: fn(&EventKind) -> bool| timeline.events.iter().filter(|e| pred(&e.kind)).count();
    let objectives = |kind| {
        timeline
            .objectives
            .iter()
            .filter(|o| o.kind == kind)
            .count()
    };

    assert_eq!(timeline.meta.match_id, 147312234);
    assert_eq!(timeline.meta.tick_rate, 64);
    assert_eq!(timeline.meta.game_over_tick, Some(217_829));
    assert_eq!(timeline.meta.winning_team, Some(2));
    assert_eq!(timeline.players.len(), 12);
    assert_eq!(timeline.pauses, vec![[66_752, 67_989]]);

    assert_eq!(count(|k| matches!(k, EventKind::Kill { .. })), 76);
    assert_eq!(
        count(|k| matches!(k, EventKind::Kill { killer: None, .. })),
        0
    );
    assert_eq!(
        count(|k| matches!(
            k,
            EventKind::Kill {
                first_blood: true,
                ..
            }
        )),
        1
    );
    assert_eq!(
        count(|k| matches!(k, EventKind::ObjectiveKilled { .. })),
        34
    );
    assert_eq!(count(|k| matches!(k, EventKind::RiftCaptured { .. })), 7);
    assert_eq!(count(|k| matches!(k, EventKind::UrnReturned { .. })), 9);
    assert_eq!(count(|k| matches!(k, EventKind::MidbossSpawn)), 5);

    assert_eq!(objectives(ObjectiveKind::Guardian), 6);
    assert_eq!(objectives(ObjectiveKind::Walker), 6);
    assert_eq!(objectives(ObjectiveKind::BaseGuardian), 12);
    assert_eq!(objectives(ObjectiveKind::Shrine), 4);
    assert_eq!(objectives(ObjectiveKind::Patron), 2);
    assert_eq!(objectives(ObjectiveKind::MidBoss), 5);

    // Every sample column is as long as the tick column.
    let samples = &timeline.samples;
    assert!(samples.ticks.len() > 13_000);
    assert!(
        samples
            .players
            .iter()
            .all(|p| p.x.len() == samples.ticks.len() && p.alive.len() == samples.ticks.len())
    );
    assert!(
        timeline
            .events
            .windows(2)
            .all(|pair| pair[0].tick <= pair[1].tick)
    );
}
