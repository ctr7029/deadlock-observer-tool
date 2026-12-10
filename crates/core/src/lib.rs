//! The observer tool's logic, free of I/O: moments, scoring, the playback clock,
//! the upcoming-card schedule and console-log sync parsing.

pub mod clock;
pub mod moments;
pub mod schedule;
pub mod scoring;
pub mod sync;

pub use clock::{AnchorSource, PlaybackClock, SyncState};
pub use moments::{Moment, MomentKind, build_moments, place_name};
pub use schedule::{Card, CardState, Schedule, Scheduler};
pub use scoring::{FocusWeights, ScoringConfig, Weights};
