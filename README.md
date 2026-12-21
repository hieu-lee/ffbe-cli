# ffbe-cli

A small, fast CLI that lets an LLM play **FINAL FANTASY BRAVE EXVIUS (Exvius Offline)** in an
Android emulator, using text only.

The game draws everything with cocos2d-x on a GL surface, so neither screenshots nor
`uiautomator` help much: screencap returns black on BlueStacks, and OCR would be slow and
lossy. Instead, `ffbe` injects a small in-process agent through JVMTI (the offline APK is
debuggable). The agent reads the live cocos2d scene graph with fault-safe memory reads.
It prints only what is on screen, one line per tappable or readable item:

```
$ ffbe
WaveBattle
0 Rain
1 »Are we almost to Mitra?
7 Killer Mantis
8 100%
9 Lasswell LB100% 378/378 15
11 Rain LB25% 400/400 15
14 Lan LB11% 24500/24500 1608
15 auto
16 ~memory
18 speed
19 menu
```

## Usage

```
ffbe [-c] [cmd ...]   commands run in order; the settled screen is printed last
 s            screen (default)        t T          tap
 h T [ms]     hold (default 800)      sw T D [ms]  swipe from T, 300ms; D = u|d|l|r[px] (400) or T
 k KEY        key (back|home|menu|enter|N)       w ms         wait (up to 600000)
 n            skip cutscenes / tap through dialog ('»' items) until none is left
 u NAME|ID    unit info (ID = unit master id, as `u` prints it): best match's stats, LB
              and abilities by level, plus other matches ("also:"); takes the rest of the line
 map [R]      exploration map around you, radius R tiles (default 10; no screen, last)
 mv u3 r5 ..  walk tiles on a map: up/down/left/right N (stops early at walls)
 go X,Y       walk to map tile X,Y by the shortest path; a blocked target (NPC, object):
              stop next to it, else within 2 tiles; avoids exits/spots that are not the
              target (use mv to cross one)
 start        launch the game, or unstick a hung one (screen off/on)
 raw          debug node dump
 pull DEV LOCAL  copy a file from the game's /data/data/ directory out (to refresh tables)
T = id from the last printed screen | x,y | label text (case-insensitive; exact, then
    prefix, then substring), looked up on the live screen after earlier steps settle
-c  show item centers (x y) in screen px
```

Any command first launches the game if it is not running and (re)injects the agent when
needed. Errors print one `!message` line and exit with status 1. When the run fetched a
live screen (for example after earlier steps, or while looking up a text target), that
screen follows and becomes the one ids refer to. `u`, `map`, `raw` and `pull` print
other output and end the run; if steps ran before them, the screen comes first.

How to read the output:

- The first line is the scene, for example `Home`, `WaveBattle`, or `BattleAbilityMenu`.
- `~` marks a disabled item and `»` marks dialog. Use `n` to skip all dialog.
- `?x,y` is a button with no label. `[name]` is a picture or sprite, for example
  `[tuto25000_1]` (a tutorial page), or `[foe Ochu]` and `[ally Rain]` in battle.
- `LBn%` is a unit's limit burst gauge. `+clear` and other `+word` suffixes are states
  taken from the panel's art.

Steps run in order:

- Input steps are queued and sent in one round trip. Ids refer to the last printed screen,
  so `ffbe t 14 t 11 t 9` queues three units in one call.
- A text target first runs and settles the earlier steps, then searches the live screen.
  If the text is not there, it waits once more for loading to finish. For example,
  `ffbe t menu t Items` works.
- Exact matches win, then prefixes, then substrings (plain labels before `[pictures]`). On
  the screen above, `t Rain` picks the dialog speaker (item 0). Use the id (`t 11`) or a
  longer text (`t "Rain LB"`) to pick the panel.
- A screen without buttons, such as a result page, continues with a tap anywhere
  (`t 450,800`).

Battle basics: tap a unit panel to attack. Swipe down on a panel to defend, and swipe right
to open its abilities, magic, and LB (`sw 11 r250`). Pick an entry, then tap the panel to
act. A panel shows its queued command (`cmd=attack`, `cmd=defense`, `cmd=limit`, ...).
`auto` toggles auto battle and `speed` cycles the battle speed. One call can do a whole
turn, for example LB then two attacks: `ffbe sw "Lasswell LB" r250 t "blade flash" t
"Lasswell LB" t "Rain LB" t "Grim. LB"`. Field sprites are named `[foe Ochu]`,
`[ally Rain]`; tap a foe to target it. Use `u <unit name>` to plan: for
example, a companion whose abilities "fill LB gauge for all allies" makes LB missions easy.

Exploration (towns, dungeons): on a map screen the last line reads like
`map 83x87 at 10,45: npc 14,41; exit 5,22; obj 7,47`, which gives your tile and the
nearest events. `ffbe map` draws the area as ASCII, with `@` for you, `#` blocked, `.`
walkable, `n` NPC, `x` exit, `o` object, and `s` spot. Plan a route, then send it in one
call: `ffbe mv u3 r5 d2`, or `ffbe go 5,22` for the shortest path. Walking into an exit
changes the map. To interact with an NPC or an object, stand next to it and tap it.

## Build

Requirements: Rust, the Android NDK (found through `ANDROID_NDK_HOME`, or the newest
`ndk/*` under `ANDROID_HOME` or `~/Android/Sdk`), and
`rustup target add x86_64-linux-android`.

```
cargo build --release      # also builds the agent and embeds it in target/release/ffbe
```

`ffbe` pushes and attaches the agent by itself, and replaces it when the agent changes.
The agent stays loaded until the game restarts.

## Configuration

| env | default |
| --- | --- |
| `FFBE_ADB` | `/mnt/c/Program Files/BlueStacks_polar/HD-Adb.exe` (WSL plus BlueStacks) |
| `FFBE_SERIAL` | `127.0.0.1:6610` |
| `FFBE_PKG` | `com.exvius.offline.test` |
| `FFBE_CACHE` | `~/.cache/ffbe` (last screen, the agent `.so` to push) |

Enable ADB in the BlueStacks settings first.

## How it works

- `agent/` is a `cdylib` loaded with `cmd activity attach-agent`. It serves
  `127.0.0.1:47123` inside the game process. It walks `Director::_runningScene`, projects
  each node's transform through the default camera, and classifies nodes: labels,
  bitmap-font glyphs (joined into text), atlas sprites (named from their plist frames),
  touch objects, and buttons. It then hides what large opaque sprites cover and what
  scroll layers clip, and groups texts into the buttons or panels under them. Taps and
  swipes are delivered in-process as `MotionEvent`s to the cocos GL view, in the same
  coordinates the screen reports. No display rotation or window-offset guessing is
  needed. Structure offsets come from the exported
  getters of the shipped `libgame.so` (cocos2d-x 3.16).
- `agent/frames.txt` maps (texture, rect) to the atlas frame name, plus the glyphs of the
  bitmap fonts. To regenerate it, copy the packs out with `ffbe pull` (they live under
  `/data/data/<pkg>/files/{en,common_lang}/sd/...`; the APK's built-in packs are in
  `files/exvius/data/static/client/game-assets.apk`). Pass them in the bind order that the
  game logs as `CriUtilFileLoader::lastingBindCpk`:
  `python3 -I tools/frames.py <packs...> > agent/frames.txt`.
- `cli/` talks to the agent through `adb exec-out … | nc`. Queued steps go in one
  round trip: consecutive gestures share one agent request, while key events
  (`input keyevent`) and waits (`sleep`) run in the device shell between them.
- `u` reads the decoded master tables shipped with Exvius Offline (`mst_decoded`,
  `text_decoded`) on the device itself.
