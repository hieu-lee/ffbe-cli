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
0 turn 2
1 Hornet A 130/130 +target
2 Hornet B 47/130
3 Lasswell LB100% 480/480 17 cmd=attack
4 Rain LB75% 531/558 20 cmd=attack
5 Grim. LB19% 8000/8000 480 cmd=limit
6 auto
7 memory
8 reload
9 speed
```

## Usage

```
ffbe [-c] [cmd ...]   commands run in order; the settled screen is printed last
 s            screen (default)        t T          tap
 h T [ms]     hold (default 800)      sw T D [ms]  swipe from T, 300ms; D = u|d|l|r[px] (400) or T
 x T@F ..     tap several targets at exact game frames (60/s) from now, for chaining: x 3@0 4@22
 k KEY        key (back|home|menu|enter|N)       w ms         wait (up to 600000)
 n            skip cutscenes / tap through dialog ('»' items) until none is left
 u NAME|ID    unit info (ID = unit master id, as `u` prints it): best match's stats, LB
              and abilities by level, plus other matches ("also:"); takes the rest of the line
 map [R]      exploration map around you, radius R tiles (default 10; no screen, last)
 mv u3 r5 ..  walk tiles on a map: up/down/left/right N (stops early at walls)
 go X,Y       walk to map tile X,Y by the shortest path; a blocked target (NPC, object):
              stop next to it (else within 2 tiles) and tap it to talk/open; avoids
              exits/spots that are not the target (use mv to cross one)
 start        launch the game, or unstick a hung one (screen off/on; relaunch if windowed)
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
  `[tuto25000_1]` (a tutorial page).
- `+clear` and other `+word` suffixes are states taken from the panel's art. `★1/3` counts
  the missions done.
- Decoration is left out: borders, gauges, empty slots, 0% resistances, and disabled buttons
  that only a picture names. The header bar (rank, energy, coins, lapis) shows on `Home` only.

Steps run in order:

- Input steps are queued and sent in one round trip. Ids refer to the last printed screen,
  so on the screen above `ffbe t 3 t 4 t 5` sends three units in one call.
- A text target first runs and settles the earlier steps, then searches the live screen.
  If the text is not there, it waits a few seconds more, or up to a minute while a loading
  screen shows. For example, `ffbe t menu t Items` works.
- Exact matches win, then prefixes, then substrings (plain labels before `[pictures]`). If a
  name is on screen twice, use the id (`t 4`) or a longer text (`t "Rain LB"`).
- A screen without buttons, such as a result page, continues with a tap anywhere
  (`t 450,800`).

Battle: foes are items with their HP; tap one to make it the `+target`. A unit panel reads
`name LB-gauge hp/max mp cmd=`. Tap the panel to act with its queued command (`cmd=attack` by
default); no `cmd=` means the unit has acted. Swiping only changes the command: down for
defend, or right for abilities, magic, and LB (marked `+LB`), then pick an entry. Tap the
panel afterwards. The turn ends once every unit has acted. One call can do a whole turn, for
example an LB, a defend, and an attack: `ffbe sw Rain r250 t +LB t Rain sw Lasswell d150 t
Lasswell t Grim`. `auto` toggles auto battle, `speed` cycles the battle speed, and `memory`
repeats the last turn's commands. The skill menu also lists the target's non-zero
resistances. Use `u <unit name>` to plan: for example, a companion whose abilities "fill LB
gauge for all allies" makes LB missions easy.

Chaining: hits of different units on the same foe, at most 20 frames apart, chain for more
damage (+10% each, +20% per shared element, +30% when they land on the same frame). Queue the
skills, then tap the units at exact game frames with `x`: `ffbe x Rain@0 Lasswell@0` for the
same skill, or `x Rain@0 Lasswell@32` when the second one's hits come 32 frames sooner. It
follows the game's own frame counter, so a slow emulator does not shift the taps.

Exploration (towns, dungeons): on a map screen the last line reads like
`map 83x87 at 10,45: npc 14,41; exit 5,22; obj 7,47`, which gives your tile and the
nearest events that are not already items (see below). `ffbe map` draws the area as ASCII,
with `@` for you, `#` blocked, `.` walkable, `n` NPC, `x` exit, `o` object, and `s` spot. Plan a route, then send it in one
call: `ffbe mv u3 r5 d2`, or `ffbe go 5,22` for the shortest path. Walking into an exit
changes the map. Events on screen are also items (`7 npc 4,23`): when standing next to
one, tap it to talk or open it; from farther away `go` to it, which walks next to it
(or within 2 tiles if nothing nearer is reachable) and taps it. Conversations then show as
`»` dialog (`n` to advance), and choices as plain items to tap.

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
