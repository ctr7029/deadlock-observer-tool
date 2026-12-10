use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use dlobs_extract::{Options, extract};
use dlobs_timeline::EventKind;

const USAGE: &str = "usage: dlobs-extract <replay.dem> [-o timeline.json] [--no-catalog]";

fn main() -> Result<()> {
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut options = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-o" | "--output" => output = Some(args.next().context(USAGE)?.into()),
            "--no-catalog" => options.no_catalog = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            _ if input.is_none() => input = Some(arg.into()),
            _ => bail!(USAGE),
        }
    }
    let input = input.context(USAGE)?;
    let output = output.unwrap_or_else(|| input.with_extension("timeline.json"));

    let started = Instant::now();
    let timeline = extract(&input, &options)?;
    let json = serde_json::to_vec(&timeline)?;
    std::fs::write(&output, &json).with_context(|| format!("writing {}", output.display()))?;

    let count =
        |pred: fn(&EventKind) -> bool| timeline.events.iter().filter(|e| pred(&e.kind)).count();
    let meta = &timeline.meta;
    eprintln!(
        "match {} build {}: {} ticks at {}/s, game start tick {}, game over {:?}, winner {:?}",
        meta.match_id,
        meta.build,
        meta.total_ticks,
        meta.tick_rate,
        meta.game_start_tick,
        meta.game_over_tick,
        meta.winning_team,
    );
    eprintln!(
        "{} players, {} objectives, {} pauses, {} samples",
        timeline.players.len(),
        timeline.objectives.len(),
        timeline.pauses.len(),
        timeline.samples.ticks.len(),
    );
    eprintln!(
        "{} kills, {} objective kills, {} ult casts, {} rejuv pickups, {} rift captures, {} urn returns, {} damage buckets",
        count(|k| matches!(k, EventKind::Kill { .. })),
        count(|k| matches!(k, EventKind::ObjectiveKilled { .. })),
        count(|k| matches!(k, EventKind::UltCast { .. })),
        count(|k| matches!(k, EventKind::RejuvPickup { .. })),
        count(|k| matches!(k, EventKind::RiftCaptured { .. })),
        count(|k| matches!(k, EventKind::UrnReturned { .. })),
        count(|k| matches!(k, EventKind::Damage { .. })),
    );
    eprintln!(
        "wrote {} ({:.1} MB) in {:.1}s",
        output.display(),
        json.len() as f64 / 1e6,
        started.elapsed().as_secs_f64(),
    );
    Ok(())
}
