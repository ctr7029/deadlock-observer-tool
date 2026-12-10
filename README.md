# Deadlock Observer Tool

A second-screen tool for people observing Deadlock replays. It parses the replay
file ahead of time and tells you what is about to happen, about 15 seconds before
it does, so the camera can be on a fight before the first shot instead of after the
last one.

> Early and experimental. It has been developed against a single replay and the
> in-game sync has not been tested in the game yet. See [Status](#status).

Not affiliated with or endorsed by Valve. Deadlock is a trademark of Valve Corporation.

![The tool 14 seconds into a fight, with the next one four seconds away](docs/screenshot.png)

## What it does

- **Parses a `.dem` replay** in a few seconds into a timeline of kills, hero damage,
  objective damage and deaths (guardians, walkers, base guardians, shrines, patron,
  mid boss), rejuvenator pickups, urn and rift events, ultimate casts, pauses, and
  hero positions, health and net worth four times a second.
- **Groups that into moments** (fights, picks, objective pushes, mid boss attempts)
  and gives each an interest score from 0 to 100 with the reasons for it.
- **Shows upcoming moments as cards** with a countdown, where it happens, who is
  involved, and which hero to watch; plus a full-match timeline and a schematic minimap.
- **Follows your replay playback** with its own clock, which you sync by hotkey.

## Using it

1. Start the app and open a replay (`.dem`), or drop one on the window. Replays are
   usually in `Deadlock\game\citadel\replays`.
2. Start the same replay in Deadlock.
3. Type the match clock you see in the replay into **Replay is at**, and press
   **Sync** (or `Ctrl+Alt+S`) at that instant.
4. Whenever you pause, change speed or jump in the replay, mirror it with the hotkeys
   below. Nudge the clock if the cards feel early or late.

Clicking **Jump** on a card or a row moves the tool's clock to just before that
moment and copies `demo_gototick <tick>` to the clipboard, to paste into the game's
console. The tool does not control the game.

### Hotkeys

Global, so they work while the game has focus. All are `Ctrl+Alt` plus:

| Key | Action |
|---|---|
| `S` | Sync: the replay is at the typed clock now |
| `Space` | Mirror pause / resume |
| `[` `]` | Nudge the clock 0.25 s back / forward |
| `-` `=` | Mirror playback speed down / up |
| `J` `→` `←` | Jump to the primary / next / previous moment |
| `P` `X` | Pin / dismiss the primary card |
| `,` `.` | Warn 5 s later / earlier |
| `O` | Compact overlay (cards only, always on top) |
| `T` | Always on top |

The **Keys** button in the app shows which of these Windows let it register.

## Building

Needs [Rust](https://rustup.rs) (stable, MSVC toolchain on Windows), Node 20+, and on
Windows the WebView2 runtime (preinstalled on Windows 11).

```sh
cd app
npm install
npm run tauri dev          # run from source
npm run tauri build        # release build and installer, under target/release
npm run tauri build -- --no-bundle   # just target/release/deadlock-observer.exe
```

The extractor also works on its own:

```sh
cargo run --release -p dlobs-extract -- match.dem -o match.timeline.json
cargo run --release -p dlobs-core --example moments -- match.timeline.json 30
```

Tests:

```sh
cargo test --workspace
# The golden test needs the reference replay (match 147312234), which is not in the repo:
DLOBS_SAMPLE_REPLAY=/path/to/147312234.dem cargo test --release -p dlobs-extract
```

## Layout

| Path | What |
|---|---|
| `crates/timeline` | The timeline file format: the contract between the extractor and everything else |
| `crates/extract` | `.dem` to timeline, on top of [boon](https://github.com/pnxenopoulos/boon). The only code that knows about a parser |
| `crates/core` | Moments, scoring, the playback clock and the card scheduler. Pure logic |
| `app/src-tauri` | Desktop backend (Tauri 2): loading, caching, hotkeys, clipboard |
| `app/src` | The window (TypeScript, canvas) |
| `spike/` | The Python and Node probes used to evaluate parsers |
| [`SPEC.md`](SPEC.md) | Design, parser evaluation, what a replay does and does not contain, open questions |

## Status

Working, checked against one 57-minute replay (game build 10932):

- Extraction, with a golden test: 76 kills, 34 objective kills, 12 of 12 players'
  kill and death counts matching the scoreboard.
- Moments, scoring, clock and scheduler, with unit tests.
- The desktop app, run on that replay: parsing and caching, cards, timeline, minimap,
  and the clock started from the command line
  (`deadlock-observer.exe match.dem --at 26:38`).

Not verified yet:

- **Sync in the game.** Nobody has yet run the tool beside the replay viewer. Whether
  global hotkeys reach the tool while Deadlock is focused, how well a manual anchor
  holds, and whether `demo_gototick` behaves as expected are all untested.
- **The hotkeys, buttons and compact mode** have not been exercised by hand yet.
- **Console-log sync** is implemented from format strings found in the game's
  binaries and has never seen a real log. Treat it as a guess.
- **Scoring weights** are first guesses, not tuned against anyone's judgement.
- **Some event meanings** are inferred: rejuvenator status codes, urn and rift team
  messages, which entity class is the guardian, and ultimate casts (detected from
  cooldown changes).
- Other game builds, modes and match lengths.

## Privacy and assets

Everything runs locally. Replays contain player names and Steam IDs; timeline files
keep names and leave out Steam IDs and chat. No replays and no Valve assets are in
this repository: the minimap is drawn from replay coordinates, and hero names come
from boon's catalog.

## Licence

[MIT](LICENSE). Built on [boon](https://github.com/pnxenopoulos/boon) (MIT) and
[Tauri](https://tauri.app) (MIT or Apache-2.0).
