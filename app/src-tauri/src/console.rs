//! Experimental: follow the game's console log and anchor the clock from it.
//!
//! Needs the game started with `-condebug`. The line formats are unconfirmed (see
//! `dlobs_core::sync`), so manual sync stays the baseline.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use dlobs_core::AnchorSource;
use dlobs_core::sync::{ConsoleSignal, parse_console_line};
use tauri::{AppHandle, Manager};

use crate::AppState;

pub struct Tail {
    pub path: PathBuf,
    offset: u64,
}

impl Tail {
    /// Follow `path` from its current end, ignoring what is already in it.
    pub fn start_at_end(path: PathBuf) -> Result<Self> {
        let offset = std::fs::metadata(&path)
            .with_context(|| format!("reading {}", path.display()))?
            .len();
        Ok(Self { path, offset })
    }

    /// Complete lines appended since the last call.
    fn read_new_lines(&mut self) -> Vec<String> {
        let Ok(mut file) = File::open(&self.path) else {
            return Vec::new();
        };
        let Ok(length) = file.metadata().map(|m| m.len()) else {
            return Vec::new();
        };
        if length < self.offset {
            // The game rewrites the log when it starts.
            self.offset = 0;
        }
        if length == self.offset || file.seek(SeekFrom::Start(self.offset)).is_err() {
            return Vec::new();
        }
        let mut bytes = Vec::new();
        if file.take(1 << 20).read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        // Leave a partly written last line for next time.
        let Some(end) = bytes.iter().rposition(|&b| b == b'\n') else {
            return Vec::new();
        };
        self.offset += end as u64 + 1;
        String::from_utf8_lossy(&bytes[..end])
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

fn pump(app: &AppHandle) {
    let state = app.state::<AppState>();
    let lines = match state.console.lock() {
        Ok(mut tail) => tail.as_mut().map(Tail::read_new_lines).unwrap_or_default(),
        Err(_) => return,
    };
    let signals: Vec<ConsoleSignal> = lines
        .iter()
        .filter_map(|line| parse_console_line(line))
        .collect();
    if signals.is_empty() {
        return;
    }
    let now = state.now();
    let Ok(mut guard) = state.session.lock() else {
        return;
    };
    let Some(session) = guard.as_mut() else {
        return;
    };
    for signal in signals {
        match signal {
            ConsoleSignal::Paused { tick } => {
                session
                    .clock
                    .anchor(f64::from(tick), now, AnchorSource::ConsoleLog);
                session.clock.set_paused(true, now);
            }
            ConsoleSignal::Seeked { tick } => {
                session
                    .clock
                    .anchor(f64::from(tick), now, AnchorSource::ConsoleLog);
                session.scheduler.reset();
            }
        }
    }
}

/// Poll the log a few times a second for the life of the app.
pub fn spawn(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            pump(&app);
        }
    });
}
