//! Reading the replay position out of the game's console log.
//!
//! The patterns come from format strings found in Deadlock's `engine2.dll`
//! (client version 6895). They have **not** been confirmed against a real log yet,
//! so this adapter is experimental: see SPEC.md, open question 1.

/// What a console line says about playback.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConsoleSignal {
    /// Playback paused at this demo tick.
    Paused { tick: i32 },
    /// Playback jumped to this demo tick.
    Seeked { tick: i32 },
}

/// The integer that follows `marker` in `line`.
fn number_after(line: &str, marker: &str) -> Option<i32> {
    let rest = &line[line.find(marker)? + marker.len()..];
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Parse one console log line. Returns `None` for lines that say nothing about playback.
pub fn parse_console_line(line: &str) -> Option<ConsoleSignal> {
    // "Demo paused at engine time %g, demo tick %d"
    if line.contains("Demo paused at engine time") {
        return number_after(line, "demo tick").map(|tick| ConsoleSignal::Paused { tick });
    }
    // "Demo Skipping: skipping forward to demo tick %d (game tick %d) from current %d (%d)"
    // "Demo Skipping: skipping to demo tick %d (game tick %d) from full packet %d (%d). ..."
    if line.contains("Demo Skipping:") {
        return number_after(line, "to demo tick").map(|tick| ConsoleSignal::Seeked { tick });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_tick_from_a_pause_line() {
        assert_eq!(
            parse_console_line("Demo paused at engine time 1234.5, demo tick 88231"),
            Some(ConsoleSignal::Paused { tick: 88231 })
        );
    }

    #[test]
    fn reads_the_target_tick_from_both_seek_lines() {
        assert_eq!(
            parse_console_line(
                "Demo Skipping: skipping forward to demo tick 5000 (game tick 12668) from current 4000 (11668)"
            ),
            Some(ConsoleSignal::Seeked { tick: 5000 })
        );
        assert_eq!(
            parse_console_line(
                "[Demo] Demo Skipping: skipping to demo tick 900 (game tick 8568) from full packet 0 (7668).  Current playback is 4000 (11668)"
            ),
            Some(ConsoleSignal::Seeked { tick: 900 })
        );
    }

    #[test]
    fn ignores_unrelated_and_malformed_lines() {
        assert_eq!(parse_console_line("Playing Demo (replays/1.dem)"), None);
        assert_eq!(
            parse_console_line("Demo paused at engine time 3, demo tick"),
            None
        );
        assert_eq!(parse_console_line(""), None);
    }
}
