//! Loading a replay: extract it (or reuse a cached timeline) and build its moments.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, bail};
use dlobs_core::{Moment, ScoringConfig, build_moments};
use dlobs_timeline::{SCHEMA_VERSION, Timeline};

pub struct Loaded {
    pub timeline: Timeline,
    pub moments: Vec<Moment>,
    pub from_cache: bool,
}

fn read_timeline(path: &Path) -> Result<Timeline> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let timeline: Timeline =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    if timeline.schema != SCHEMA_VERSION {
        bail!(
            "{} has timeline schema {}, this build reads {SCHEMA_VERSION}",
            path.display(),
            timeline.schema
        );
    }
    Ok(timeline)
}

/// Where the timeline for this exact file (name, size, modified time) is cached.
fn cache_path(source: &Path, cache_dir: &Path) -> Result<PathBuf> {
    let metadata = fs::metadata(source).with_context(|| format!("reading {}", source.display()))?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("replay");
    Ok(cache_dir.join(format!(
        "{stem}-{}-{modified}.timeline.json",
        metadata.len()
    )))
}

/// Load a `.dem` replay or an already extracted `.timeline.json`.
pub fn load(source: &Path, cache_dir: &Path) -> Result<Loaded> {
    let is_timeline = source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    let (timeline, from_cache) = if is_timeline {
        (read_timeline(source)?, true)
    } else {
        let cached = cache_path(source, cache_dir)?;
        let reusable = read_timeline(&cached)
            .ok()
            .filter(|timeline| timeline.meta.extractor == dlobs_extract::extractor_id());
        match reusable {
            Some(timeline) => (timeline, true),
            None => {
                let timeline = dlobs_extract::extract(source, &dlobs_extract::Options::default())?;
                // The cache is an optimisation: failing to write it must not fail the load.
                if fs::create_dir_all(cache_dir).is_ok()
                    && let Ok(json) = serde_json::to_vec(&timeline)
                {
                    let _ = fs::write(&cached, json);
                }
                (timeline, false)
            }
        }
    };
    let moments = build_moments(&timeline, &ScoringConfig::default());
    Ok(Loaded {
        timeline,
        moments,
        from_cache,
    })
}
