# ffbe-cli

A small, fast CLI that lets an LLM play **FINAL FANTASY BRAVE EXVIUS (Exvius Offline)**, using
text only: the [Windows version](https://github.com/hieu-lee/ffbe-pc), or the app in an Android emulator.
It also plays the Windows version of FFBE ReVision, see Configuration.

The game draws everything with cocos2d-x on a GL surface, so neither screenshots nor
`uiautomator` help much: screencap returns black on BlueStacks, and OCR would be slow and
lossy. Instead, `ffbe` has a small agent: a program beside the Windows version, or a library that it
injects into the app through JVMTI (the offline APK is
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
9 speed x1
```

`RULE.md` is the guide for an LLM that plays: rules, strategy, and mechanics.

## Usage

`ffbe [-c] [cmd ...]` runs the commands in order and prints the settled screen last. `ffbe help` prints
[cli/help.txt](cli/help.txt), the one list of all commands with their words and limits. In short:

| for | commands |
| --- | --- |
| look and tap | `s` `t` `h` `sw` `k` `w` `num` `n` `hear` `start` |
| go somewhere, walk, and take what lies there | `to` `tour` `map` `mv` `go` |
| fight | `play` `auto` `raid` `arena` `colo` `turn` `x` `hits` |
| make units and parties stronger | `gear` `party` `level` `awaken` `esper` `craft` |
| plan an attack | `chain` `sim` `opt` |
| look something up | `i` `own` `st` `bag` `trophies` `quest` |
| keep an eye on the account | `mon` `ranking` |
| work on this program | `raw` `pull` |

A command that plays or looks at the game first launches it if it is not running, and starts or
replaces the agent when needed. Lookups (`i`, `own`, `st`, `opt`, `chain`, `sim`) never start the Windows version: without it they
read its files. In the emulator they need the running game. Errors print one `!message` line and exit with status 1. When the run fetched a
live screen (for example after earlier steps, or while looking up a text target), that
screen follows and becomes the one ids refer to. `i`, `own`, `st`, `opt`, `chain`, `sim`, `mon`, `hits`,
`map`, `bag`, `trophies`, `quest`, `ranking`, `raw` and `pull` print other output and
end the run; if steps ran before them, the screen comes first.

`mon` starts nothing either: when it cannot see Home, it tells its last reading, in which only the orbs go on by the clock
and a new day of FFBE ReVision ends the finished quests (an emulator has to run).

Several calls can run at the same time: lookups (`i`, `own`, `st`, `opt`, `chain`, `sim`, `mon`, `ranking`) and looks at the game (`s`, `map`,
`hits`, `raw`, `tour plan`) never wait for a call that plays, and do not slow it down. Calls that touch the game go one after the other:
a second one waits up to 20 seconds, then it ends with an error that names the call that holds the game.

### Output

- The first line is the scene, for example `Home`, `WaveBattle`, or `BattleAbilityMenu`.
- `~` marks a disabled item and `»` marks dialog. Use `hear` to read all dialog, `n` to skip it, and to tap through
  the results of a quest, a lost battle, or a fight on a map up to the next question or place.
- `?x,y` is a button with no label. `[name]` is a picture or sprite, for example
  `[tuto25000_1]` (a tutorial page).
- `+clear` and other `+word` suffixes are states taken from the panel's art. `★1/3` counts
  the missions done.
- Decoration is left out: borders, gauges, empty slots, 0% resistances, and disabled buttons
  that only a picture names. The header bar (rank, energy, coins, lapis) shows on `Home` only.

### Steps

- After the last step the CLI waits until the game takes input again: scene changes, server
  calls, sliding layers, and in battle running attacks and the foes' turn. No `w` is needed.
  It also waits, before it reads a page, for the end of a limit burst film, brave shift or
  overdrive that the page of a banner plays by itself (a film takes some 15 seconds).
- Input steps are queued and sent in one round trip. Ids refer to the last printed screen,
  so on the screen above `ffbe t 3 t 4 t 5` sends three units in one call.
- A text target first runs and settles the earlier steps, then searches the live screen.
  Items scrolled out of a map or list are found and scrolled to. If the text is not there,
  it searches the list, or on a page without one waits a few seconds more, or up to a minute
  while a loading screen shows. For example,
  `ffbe t menu t Items` works.
- Exact matches win, then prefixes, then the start of a word in a label (plain labels before
  `[pictures]`): `eo` finds no `Cleome`. If a
  name is on screen twice, use the id (`t 4`) or a longer text (`t "Rain LB"`). In a list,
  type whole words: `Cura` does not take `Curada` before the whole list has been searched,
  which can take a minute or more in a long one.
- A screen without buttons continues with a tap anywhere (`t 450,800`); `n` does that on the
  pages after a battle.

### Web pages over the game

FFBE ReVision shows some pages in a browser inside its window: the lobby and the draft of the duels, events, the tower, news. They are screens like
all others, with the path of the page for a name: `Page/duel/lobby`. `·` marks a text that can only be read, `~` a button that is off, `(field)` one
that takes text, and `(choice: a | b)` a list. A button that stands in each row has the words of its row behind it:

```
Page/duel/reserve
0 Close
1 ·Duel reserve
2 ~Ranked duel
3 Search for a unit (field)
4 Add Cecil Lv. 80
5 Add Kefka Lv. 80
```

The whole page is there, also what is out of sight; only a dialog hides what is below it. `t "Add Leo"` presses a button wherever it is, says what it pressed, and
fails when the button is off or gone by then. The units of a draft are pictures with a name: `t Golbez`. A press can move the page, so a number counts only for the first step of a
call (`t 4`); name the things of the next ones. `type Search Sakura` writes into a field, `type Order Name` takes a choice, `k enter` presses Enter.
`w change 30000` comes back as soon as the screen is another one than the last that was printed (or than that after the steps before it in the
same call), clocks aside. When a page covers only a part of the game,
both are on the screen, the page with what is in sight of it: `sw` on it scrolls. A page that covers all of it has to be left by its own button before `to` goes anywhere.
It needs a version of the PC game that tells of its pages; an older one shows the page of the game below.

### Shops, options, gear, summons

Shops: each product is one line, `Potion Held 0 coin 100 ..`; tapping it opens the page to buy it:
`ffbe t Potion t buy_town t yes t ok`. A slider chooses how many: `num 300` sets it, `num max` moves
it to its far end. A slider without arrows, as for the volumes in the options, says `slider 87%`: swipe from it
to where the handle shall stand, or past the end: `sw "slider 87%" l300` turns the sound off (0%).

Options: `(on)` and `(off)` before a line are marks to tap, and `+unselected` is a choice not taken.
On the start page of a quest, `ffbe t repeatsetting t ON num max t OK t departure` lets the game repeat
the quest by itself, until `t repeatswitch` in a battle. `ffbe auto QUEST N` does all of that and waits for the end.

Gear: `ffbe t unit t Rain t equip t "lhand Empty" t "Leather Shield"` puts on one piece (`(worn by X)`
in the list = another unit has it; of the copies on the screen `t` takes a free one first); `st rain +def`
tells which. The esper slot is under the unit on the `UnitTop` screen (`no esper`). `ffbe to craft t
createequip` lists what can be forged, one recipe per line. In FFBE ReVision, whose Home has no tiles
for them, `to craft` and `to equipment` go over the page of the items.

Summons: `i UNIT /banner` lists the banners that feature a unit, and `i banner ID` its prices,
rates and season. `to banner ID` opens its page from anywhere; there and on the next page the
button says what it takes (`free 1`, `ticket 1`, `summon 500`). For example, `ffbe to banner 9200009
t free t free n` takes a free summon and prints the units, and another `n` goes on to the bonus
items and back. `!.. is used up` means that the limit of the day or week is reached.

Crafts: `ffbe craft "Hyper Wrist" 2 Steal` makes things one after the other, without leaving their list between two of the same kind. Before
the first tap it counts all materials and the gil for the whole order, in the memory of the game, and when something is missing it names all of
that and makes nothing. `keep "Iron Ore=10"` at the end leaves so many of a material alone, `max` in place of a number makes as many as there is
enough for. Before each start it compares the question of the game with what was meant, and says no to one about lapis. What takes gear or materia
has to be made by hand, as somebody may wear that. `ffbe craft list [TEXT]` tells of all recipes you have, without opening a page:

```
can be made now: 2
Hyper Wrist (have 10) x3: 5 Gaia's Tear, 3 Dragon Fang, 5 Quality Stone, 8 Iron Ore, 200 gil each
Potion (have 17) x75: 1 Water Cryst, 1 Life Orb, 20 gil each
not now: 1
Steal (have 1): missing 1 Alcryst (has 0 of 1)
```

### Travel

`ffbe to earth shrine`, `ffbe to "Dalnakya Cavern - Exit"` or `ffbe to raids` (a folder
of vortex events) finds the place on the maps, goes back or Home when it is elsewhere, scrolls,
and changes vortex tabs; where it does not see the place, it sets their season menu to All Events.
`to farplane` takes the vortex's button `another`.
The vortex lists the folder Awakening Quest only while its page is new; `to` then opens another
folder and comes back.
Story places win over their copies in the vortex. `!X is not open (way: ..)` means that the last
known step of the way is still locked. Behind it stands what opens the place, and what you can do now for that when more
lies between: `it opens after the scene at 28,45 in Village of Ambel, door (0,36), a fight with Veritas of the Heavens;
next in the story for that: the quest Whispering Pass - Wicked Temptation`. `to` never leaves a running quest.

### Battle

Foes are items with their HP; tap one to make it the `+target`. A unit panel reads
`name LB-gauge hp/max mp cmd=`. Tap the panel to act with its queued command (`cmd=attack` by
default); no `cmd=` means the unit has acted or cannot act. Ailments follow the HP of units and
foes: `353/581 sleep 2t`. Swiping only changes the command: down for
defend, left for the items packed before the quest (`itemedit` on the departure page), or right
for abilities, magic, and LB (marked `+LB`), then pick an entry. One with `~` cannot be chosen
now; `(unavailable)` and the like say why. `brave shift` is the button that changes the form. What needs a target waits for a tap on a unit or foe. Tap the
panel afterwards. The turn ends once every unit has acted. One call can do a whole turn, for
example an LB, a defend, and an attack: `ffbe sw Rain r250 t +LB t Rain sw Lasswell d150 t
Lasswell t Grim`. The button `auto` (`t auto`) toggles auto battle, `speed` (`speed x1` to `speed x3`) cycles the
battle speed, and `memory` repeats the last turn's commands. `reload` only loads them, also from
the last battle of the same party; `x` then plays them. The skill menu also lists the
target's non-zero resistances (`res Fire -50%`). A skill that casts several times (`Triple
Helt`) takes its picks next, and each shows its order (`+pick1 +pick2`): `t "Triple Helt" t Firaga t
Firaga t Enlightga`. A pick for an ally asks for its target at once, before the next pick. Espers can be evoked at `evoke gauge 10/10` (no line while it is empty).
Use `i <unit name>` to plan: for example, a companion whose abilities "fill LB gauge for all
allies" makes LB missions easy.

### Chains

Hits of different units on the same foe, at most 20 frames apart, chain for more
damage (+10% each, +20% per shared element, +30% when they land on the same frame). Queue the
skills, then tap the units at exact game frames with `x`: `ffbe x Rain@0 Lasswell@0` for the
same skill, or `x Rain@0 Lasswell@32` when the second one's hits come 32 frames sooner. It
follows the game's own tick counter, so neither a slow emulator nor the battle speed shifts
the taps. `ffbe chain
bolting strike / absolute mirror of equity` works the frames out from the game's tables:
`x @22 @0: 17 hits chain 16 spark 8 x3.27 x3.31 peak x4.00` gives the taps, the average
multiplier of each attacker, and the highest one. Weapon elements are not
counted. Pass the chaincap of a unit as `+N`, and mark the attack that matters most with `finish`:
`ffbe chain bolting strike x2 / bolting strike x2 / finish True Octaslash +200`. `~` marks a jump or an unmeasured limit
burst, whose delay is an estimate. `hits` tells when the hits of the last `x` landed and what they did: use it once
with that attack alone, and give the frame of its first hit to the planner (`Omnibus Omega @82`).
An attack that takes a share of the HP (Graviga, Heartless Angel) can be planned like any other.
Chains need Options > Limit Burst Display off, because cutscenes stop the clock.

### Plan a turn

`ffbe turn '1=Auto Crossbow' '2=Auto Crossbow' '3=Auto Crossbow' 4=atk` sets the commands, works out the frames, taps, and
waits, in one call. It takes no chaincap (`+N`), no second round of a unit with two weapons (`x2`), and no measured first hit:
for those run `chain`, and give its frames to every unit as `@FRAME`.

```
1@22 201420 abi Auto Crossbow | 2@22 201420 abi Auto Crossbow | 3@22 201420 abi Auto Crossbow | 4@0 finish 100003906 unit Gilbert | 17 hits chain 16 spark 10 x2.68 x2.98 x3.22 x4.00 peak x4.00
```

then the lines of `hits` and the screen, that of the next turn when all who can act were named. `-` is no attack, `?` is
something of which the tables do not tell enough, like a companion who was chosen by hand or a skill for every third turn:
it acts at once, outside the chain. When a
command cannot be set, nobody acts. When `reload` gives somebody the skill that is meant, `turn` and `play` tap it first and set only
what is still another one by the menus; the game tells by number what each unit holds, so nothing is taken for granted.

A unit with a skill like Dual Black Magic casts two spells: `ffbe turn '5=Thundaga+Thundaga'`, `'5=finish Thundara+Drain'`. Both
count in the frames and in the sum: the second one starts 53 frames after the first, as the game holds a unit for 40 after a spell
and takes 13 to begin. A spell for one enemy goes to the one that is marked, one for an ally to the `>PLACE`, also when both are.
`sim Golem / Sakura 170 L80 Thundaga+Drain` and `chain Thundaga + Drain / Firaga` know such pairs too, and `play` casts its spell
twice against tough enemies. `5=?` leaves the command that a unit holds, as you have set it by hand, and only taps the unit, at
once or at its `@FRAME`; an attack or a defence that it holds counts as `atk` or `def`.

In a live duel of FFBE ReVision the screen has a line about the clock, and in each fight against a player lines about the buffs:

```
duel: your turn, 47 s left, the first one: only 3 units play, 1 did
buffs of Cyan: ATK+50% 2t, mirage 1 3t
buffs of the rival's Golbez: fire res-50% 1t
```

`2t` are the turns that are left; a buff without a name here keeps its number (`buff 54 (30 50) 2t`). `turn` sets nothing while the
rival plays, or for more units than may still play in that first turn, tells how long it took to set the commands, and does not wait for the
turn of the rival: `ffbe w turn` does. The clock comes from variables of `librevivallang.so` without names, so these lines are gone
with a new version of that library until the places are found again (`agent/src/duel.rs`).

`ffbe sim hp=66000 def=25 spr=25 / Edgar 212 lb / Shantotto 136 lb / Edgar 126 lb / finish Kefka 168 L80 lb` tells before a turn what it takes:

```
enemy 66,000 HP, DEF 25, SPR 25
Edgar 212: 1@251 ~206000304 lb King of Machines 22,829
Shantotto 136: 2@224 ~211000104 lb Ruin Impulse 10,512
Edgar 126: 3@251 ~206000304 lb King of Machines 8,540
Kefka 168: 4@0 ~206001705 lb Wings of Ruin 22,556
expected 64,437 of 66,000: 1,563 left, 2% (x1.20 from notes)
```

With the name of an enemy (`ffbe sim Tot Aevis / ..`) its stats and resistances come from the tables, and for FFBE ReVision a last line tells
of poison: `poison: takes 4,700 a turn, a tenth of its HP. By Edgar (bio blaster)`.

Damage = ATK² / DEF (MAG² / SPR for magic) x skill x (1 + level / 100) x killer x resistance x chain, at a mean roll, and
times what the last five turns took more than such a sum with this enemy, or else the middle one of the last nine notes about others, and before the first note 1.2. As `turn` cannot know a killer, its notes about an enemy have it in them: a `sim` with `killer=` goes by its own notes. Limit bursts count at their first level. The element of a weapon is not in it, nor is a break within the turn:
give `def=-20`. Of an enemy with several versions the one with this `hp=` counts, or else the hardest. `turn` tells the same
sum before it acts, and after it what came of it if the enemy still stands, when the target is marked or alone, no unit has a `@FRAME`, the tables have the enemy, and the ATK of all who
attack is known: a battle does not show that, so the CLI keeps it from each unit page that was open and, for a companion, from the list of companions.
Open the page again after a change of gear, or of the party, as each party has its own gear.
It learns only from a turn whose sum has everything: not with an esper, a break or a boost, a late tap or a second strike, a companion whose level the list does not show (FFBE ReVision), or when the enemy fell.

### Lookups

`i` searches every kind of thing by English name (exact, then prefix, then
substring) or id. An owned form of a unit wins, else its highest form. `recipe`, `banner`,
and `event` names are searched when their kind is given (banners and events also when nothing
else matches). For example, `ffbe i excalibur`, `ffbe i 100044937 /stance`, `ffbe i banner
ellesperis`, `ffbe i life orb /drop`.

- `phys x400 ice 8hit` is a damage modifier of 400, `3t` is three turns, `*` cannot be
  dispelled, and `[every 4t]` and `[1/battle]` limit the use. `chain` names the chain family.
  An LB is shown at its highest level; `L1: 12900LB x150, L40: x150` behind it is what is
  different at those levels, or `other effects` when that is much (level 41 to 50 need the
  awakening to NV+). LB costs and fills are in gauge
  points (100 for each crystal).
- A unit's lines start with the condition: rarity (`6*`), level (`L80`), or EX awakening
  (`EX2`). `+` lines are skills that other skills unlock; `enhanced` is the last tier of an
  ability enhancement.
- `from` lines tell how to get something: featured banner with price (`500 lapis`, or one
  `price/summons` for each step), exchange (`permanent` = on a page that never closes), quest
  objective, or drop. `buys at PAGE:` under a currency lists what it pays for. Follow the ids: to get
  "Blood Dancer Ellesperis", look up the unit, then `i banner 9500129` for the rates and
  `i item B.D.Ellesperis` for the ticket that its exchange takes.
- `fought in` names the quests with a monster, the story first. For an esper it names only the
  story quests, where it is won, and its trials (`ffbe i esper golem /fought`), or others if the
  story has none. `ffbe to QUEST` goes there.
- `non-elemental+95%` in the resistances of a monster is for attacks without an element: they do 5%.
  An element that is not listed is at 0%.
- `ffbe i foe 305013001` is for the plan of a boss: one version by its id, with what its skills do inside its rules:
  ```
  305013001 Veritas of the Waters: human L65 hp250,000 mp320 atk285 def25 mag220 spr25, 3 actions a turn
  weak lightning-50%, resists water+100%
  works: all breaks stop charm berserk; immune: all ailments
  2 hp<50% once !F11: Elemental Power (self: all elements+50% res 5t) -> F11
  6 hp<50%: Watera (enemies: mag x1.4 water) 40%, Waterga (enemies: mag x1.8 water) 35%
  7 hp>50% 1x a turn: Mist (enemies: inflict blind+40%) 30%, Mind Blast (enemies: mag x1.3; inflict paralysis+30%) 30%
  ```
  For each action it takes the first rule that holds, and with `30%` only in so many of the cases. Rules with the same condition
  share a line. `1x a turn` stands for a mark of its own, `each once` for rules that hold one time each; `F11` to `F20` are gone when the turn ends, `F1` to `F10` stay. `C1+1` counts, `C1>=2` asks
  for the count, and `T1` is a clock that counts turns.
- `ffbe i foes 13208` names the bosses of each stage of a dungeon with their ids, also of one stage (`1320805`) or by name
  (`water shrine`), several with commas; `min=5000` asks for weaker ones too. A name takes
  the stages and dungeons that fit it best. A stage without a known fight is named in the last line: that is no sign of peace.
- An esper also says what its levels cost and give for each star rank, and which stones count 1.5
  times for it; a stone says its EXP or CP and for which espers it counts more.
- `ffbe i esper odin /board` reads the save: the CP left, the nodes taken, and the cheapest way to
  each killer that is left; each way starts from any node taken by then, those of the ways above it too. `/board atk+` goes
  to all nodes with that text instead. `(1,-2)` is the place of a node; the board on the screen
  names its nodes in the same way, so that `ffbe t "(1,-2)"` taps it. It drags the
  board there first when the node is out of sight.
- FFBE ReVision has no save on this PC: `ffbe esper` reads the pages of the espers instead, and `ffbe esper board`
  counts from the nodes that the board shows as taken. A node opens from its parent in the table, not from any neighbour.
- `ffbe i super trust moogle /new` reads the save: the objectives left with this reward, the biggest
  first, as `x5 QUEST-ID QUEST: objective; energy`; 20 of them, or all with `/new all`. Behind the
  energy stands how much a trust moogle gives (`50%`) or the one unit that it works for (`only for
  X`), and who may join or what the entry costs, if there is such a rule. The quest may still be
  locked; `ffbe to ID` tells.
- Drops need slow tables: they show with `/drop`, or when nothing else gives the item. A
  banner that has a unit in its pool but does not feature it is not listed.
- `x9` before a mission line counts equal missions. `hints:` is what the game itself says about the
  fight, such as a weakness or an early end; `hints: as 2` = the text at `hints 2:`. Long lists end
  with `+N more`; with a `/TEXT` they are complete, and of a quest it keeps whole missions.
- `own trust evade` lists the trust rewards (TMR and STMR) of the owned units that say `evade`, with
  the progress of each; before them stand the trust moogles you have, with `only for X` where they
  work for one reward. `(from 7*)` = the unit has to be 7* or Neo Vision first.
- `own gear sword` lists what the save has. `(2 worn)` counts equipped copies, also of materia,
  vision cards, and the espers of the active party. Each party keeps its own gear, so `own`
  and `st` tell what the units wear in the active one; the rest is free there. The parties of
  Dark Visions are a list of their own: `st dv` and `st dv15`.
- `only for Mage Unit` after a piece of gear, and `for the fifth slot (NV+) only` after a materia,
  are the game's limits: an NV+ unit has four slots for other materia and one for these.

### Towns and dungeons

On a map screen the last line reads like
`map 83x87 at 10,45: npc 14,41; item shop 33,7; obj 7,47`, which gives your tile, everything that
the minimap names (shops, inn, chests, stairs, quests), and the nearest other events, unless they
are already items (see below). A `locked chest` needs a key, a `harvest` point gives materials
(in many areas the game has none for them; such points are not listed), and the `goal` ends the exploration. `ffbe map` draws the area as ASCII,
with `@` for you, `#` blocked, `.` walkable (also hidden paths), and a letter for each event (its first line explains
them).
Plan a route, then send it in one call: `ffbe mv u3 r5 d2`, or `ffbe go 5,22` or
`ffbe go item shop` for the quickest way: it knows the game's slanted steps, stairs and
ladders, and finds a new way when something is in it. Walking into an exit
changes the map. Events on screen are also items (`7 npc 4,23`): when standing next to
one, tap it to talk or open it; from farther away `go` to it, which walks next to it
(or within 2 tiles if nothing nearer is reachable) and taps it, or bumps into it when the
tap has no effect. Conversations then show as
`»` dialog (`n` to advance), and choices as plain items to tap.

### The account

`ffbe mon` tells in at most twelve lines how the account stands and what is due, the greatest waste first:

```
19:39 rank=23 nrg=1086/63 gil=620522 lapis=34490 arena=0/10 arena_full=05:36 raid=7/10 raid_full=22:28 quests=2 mail=0
- claim 2 finished daily quests before 01:00, in 5h, or they are lost: Home, mission
- gil shop: NRG Restore 10 x5 (then: ffbe mon done gilshop)
in 10d 0h: raid ends
NEXT: claim 2 finished daily quests before 01:00, in 5h, or they are lost: Home, mission
```

`read=19:39` at the end of the first line is the time of the reading when Home is not open now. The daily tasks are those of FFBE
ReVision; the game does not say whether they are done, so tell it with `mon done KEY`. Its day begins at 0:00 UTC (01:00 in the example), its week on
Monday. What `mon date` noted stands in `mon-dates` beside the last screen (`FFBE_CACHE`), one line each.

`unused:` lines tell what stands there for nothing in FFBE ReVision while it runs: Megacites for an esper below its highest
level, and units whose materials and gil for the next awakening are there. The items come from the game, the levels from the
last page of each unit or esper that was open (`grown` beside the last screen): one that was never open is not named.

`ffbe bag` tells what the account has, from the memory of the game, without opening a page: gear, materia and items with their
numbers, and with `trust` each unit with its trust, the highest first. A text leaves only the lines with it:

```
$ ffbe bag gear dagger
gear: 2
Dagger x3
Mythril Dagger x1
$ ffbe bag trust cyan
Cyan lv 60: trust 12.3%
```

In FFBE ReVision gear and materia that came since the last look, for example by a trust that is complete, also stand under the
screens outside of fights, maps and web pages for ten minutes (`new: Kaiser Knuckles`). The first look after a start of the game
or a new version of the CLI only notes what is there.

`ffbe quest` tells how far the side quests are, also from the memory of the game, so that a script knows at once whether a talk or a
find has counted. Each step stands with its number, its state (`not begun`, `begun` with what it still asks for, `ready: report it`,
`done`) and its goal. `ffbe quest bombs away` tells of the quests with these words in their name, `ffbe quest 1001001` of the
quest or the step with this number, and `ffbe quest` alone of every step that is begun.

`ffbe trophies` tells how far each trophy is, from the counts that the game keeps in its memory, so without opening a page: first those
whose reward can be claimed, then the nearest ones, each with the next grade that it has to give. `ffbe trophies lapis` leaves those that give
lapis.

```
Quest Champion: 70 of 70 for quests completed, claim it: gold = lapis x500
Forger of Bonds: 9125 of 10000 for friend points received, 875 to go: bronze = gil x500
all grades done: 5 of 34
```

`ffbe quest route` tells where the begun side quests can go on, each land once, that of the player first, the explorations of a land before its
towns. Each line has the tile, the size of its room, and the doors on the way from the entrance:

```
Lapis > Grandshelt (you are here)
 to dungeon "Fulan Pass", its exploration
  50,75 in 80x120: a part of "Return Flight"
 to town "Port City Lydira"
  10,15 in 32x32, doors 24,39: report "Patron of the Arts" (takes 8 White Magicite)
elsewhere, or not now:
  "Bombs Away": 3 of 5 enemies felled; then report it in Port City Lodin
```

The places come from the scripts of all maps (`agent/src/spots.tsv`); where enemies live is not known there.

`ffbe ranking` tells the places in the arena of FFBE ReVision from a copy, so also in the middle of a fight:

```
No. 5 Top 1% s0mple 373,215 points
as of 13:16, 12min ago
record: 377,215 points, 41 wins in 45 fights, 3 in a row, first seen 13:26, 2min ago
    1 1,234,567 Ann Lee
    5 373,215 s0mple (you)
the week ends Fri 00:59 here, in 11h
```

The game drops the list when the arena is left. So the agent looks at its memory each second and keeps what it finds in
`ffbe-cli-ranking.txt`, in the folder with the tables of the game. It has to run when the list comes, as it does after any command
that plays or looks. `ffbe ranking live` lets the game send its own request for the list first (`src/ranking.cpp` of the PC version):
one for each call and never two within a minute. `not live: ..` tells why there is no new list. `before 13:16` = the list was there already when it began to look. The record can be newer than the list.

### Objectives of a quest

`ffbe play QUEST plan` opens the start page of a quest and shows what its open objectives ask for and who can do it, of the units
whose menus an earlier battle has shown (companions stand under the name of their player):

```
Zadehl Westersands - Bug Territory
- evoke ifrit: Shantotto
- defeat an antlion with a limit burst: Edgar, Kefka, Miyuki
- no continues: nothing to do
```

`NOT COVERED` = `play` cannot do it and does not start (without `anyway`). It does not depart either when nobody in the party
could do what is asked for when their menus were seen last; the same command once more departs, and looks again. An enemy that has to fall to a limit burst is hurt first,
until all full gauges together, the companion's too, surely end it: then all of them are set and go off in one chain, on
the frames of the solver. What they take is reckoned from the blows before (how much HP one time ATK²/DEF took), and for the
companion from its ATK in the list and the enemy's DEF in the tables; a fifth is left as a margin. Before anything is known,
45% of the HP counts, or 60% when five bursts can strike together. The burst of the companion comes last, on the top of the chain, when
that takes more. While gauges are missing, cheap skills of many hits fill them, as many as the enemy stands; after
three turns with less than a full volley `play` says that it cannot wait any longer, and strikes. When several
bursts are asked for, they wait for each other in the last wave and come at once, as the first could end it. `play`
does not poison who has to fall to something else or must not fall yet, unless an objective can be met in no other way.

### Take all of a place

`ffbe tour` takes all of a town or an exploration in one call: the agent reads the rooms, doors, chests, harvest
points and people of the whole place from the scripts that the game has loaded, with the switches that say what is taken,
and plans the shortest way through them. `ffbe tour plan` prints it:

```
1 chest at 61,41 (17 s)
2 door 63,48, chest at 41,14 in 72x59 (30 s)
3 door 55,15, quest "Hammer Time" begun at 15,35 in 39x53 (41 s)
left: locked chest at 41,30: 0 keys
```

`in 72x59` is the size of the room behind the door. Under `left` stands what a quest still wants, what has to be done
before one begins (`it needs the side quest The Fabled Warrior Spirit in Town of Sian first`), what needs a key, and what no
open way leads to. Somebody who brings you to a room after a talk is a door too (`talk at 21,9, chest at ..`),
and a talk that opens the way to something is on the plan, unless it starts a fight, costs a thing or belongs to a
quest. A walk that something breaks off is repeated up to three times, and a thing that is still there comes again once
at the end. `ffbe tour skip 40,23` leaves out what is on this tile, for example a chest that does not open from this side.
A talk that only turns on a switch is left to you, with the side quest to which that belongs, if there is one: `left: talk at 8,12 in 16x30: it turns on a step of the side quest ..: go there by hand`.
The time is an estimate. Each line of the walk says what the thing gave, or else its first words, `taken` or `nothing
happened`; a line `also ..` belongs to the thing before, whose page opened late. A thing before which a fight comes gets
its line after the fight.

A tile where a boss asks for a fight is walked around, and what lies behind it is left. Only a fight that a begun quest
waits for is a part of that quest, and `tour` fights it: heal before. The boss stands under `left`,
or in `tour plan`, with its name and HP: `boss Frost Dragon 34,000 HP at 36,78: tour boss fights it`. For FFBE ReVision,
which keeps them on its server, the tables of Exvius Offline tell them, where they know the fight. Heal and choose, then
`ffbe tour boss` takes what is left, says yes to the boss, fights it as `play` fights, goes on exploring for what the
boss kept, and when nothing more can be taken it goes to the goal and says yes to leaving. It does not leave while a
boss is still there, or with the word `story` too a scene of the story: without that word it does. It does not look after the objectives of the quest: it does nothing for "use a limit burst", and may
do what "no magic" forbids, as it knows them only when `play` began the quest within the last hour. Play such a quest with
`play`, or fight the boss by hand and let `tour boss` do the rest.

Where the story goes on in a town by a step or a talk, `left` tells the tile: `the next scene of the story at 28,45 in 49x77:
tour story goes there`. A walk to something else leads around a fight of the story. `ffbe tour story` takes what is left
and then goes there; it says yes, reads the talk, and fights as `play` fights: heal before. When the story leads out of the
place, it ends there. A lift is a door that is there only while it stands on your floor: the plan knows how all of them stand
after each ride.

`play` walks explorations by the same plan, but begins and ends no quests and takes no way that a talk opens. Then it goes
to the goal.

### Optimize burst gear

`opt` reads one save snapshot and prints a plan. It never equips, spends, or changes a party.
Pass five or six names separated by `/`, or space-separated unit IDs. Use the max-form catalog ID
or an unambiguous name. Units can be hypothetical, so a missing unit's STMR is unavailable until you own it.

```sh
ffbe opt stone 810004627 / 810003827 / Phantom Thief Xon / Blade Breaker Esther / Ultimate Regina / 891000001 +3:esper=Lakshmi +dv=ice
ffbe opt stone,human,beast 100045027 100044827 401016307 401016727 810005027 331001527 +element=light +leader=1 +fire=50 +1:petrify
ffbe opt stone Dark Knight Duane / Azure Knight Lasswell / Phantom Thief Xon / Blade Breaker Esther / Ultimate Regina / Crimson Knight Rain +enemy-lightning=200
```

- Use 1–3 different races from `beast avian aquatic demon human machina dragon fairy insect stone plant reaper`. `all` takes all twelve. Killers average over these races.
- `+charm +petrify +fire=100 +dark=50` sets unbuffed minimums for everyone. `+2:sleep +2:ice=80` adds requirements for slot 2. An ailment defaults to 100%. Use the names in `st`. The stricter minimum wins. `+3:esper=Golem` locks slot 3 to an owned esper by name or ID. `+3:card=Fusion of Heroes` does the same with a vision card, the copy with the highest level first. `+4:support` marks a slot whose damage does not count: it takes what its own minimums need, then only gear that the others leave.
- Default search compares leaders and elemental setups. `+enemy-fire=80` gives the target 80% base fire resistance. Omitted resistances are zero. `+dv=ice` adds the matching Dark Visions slot bonus. `+element=light` forces pure light and assumes an external imbue if the team lacks one. `+leader=1`, `+2:form=shift` (base, shift, slb), or `+5:move=Regina Cannon - Final` constrain individual choices.
- Optional floors for active support are `+buff=500 +killer=300 +lb=300 +amp=200 +field=50 +weapon=25`. These are percentages. Prefix any with a slot, e.g. `+4:amp=300`. The stat floor covers ATK, DEF, MAG and SPR. Weapon means weapon imperil.
- `+runs=3` is the default. Try 1 for speed or up to 24 for more search orders. Each extra start keeps the best feasible burst index already found on the same snapshot. `!opt no feasible build found` reports shortfalls from the best attempt. It does not prove impossibility.

The first line gives a **relative damage index** in quadrillions at equal effective DEF and SPR of 1, average variance and capped chains. Use it to compare plans on the same assumptions. It omits breaks, overdrive, boss-specific reductions, chain ramp, damage caps and setup hits. Slot numbers label casters and targets. The element beside each move is the intended final mix. Resistance drops are regular then field. Stats include leadership, then show the active buff separately. `eq` is TDH or TDW, `ramp` is chain / elemental chain speed, `EVO` is EVO MAG / evoke damage. Killer, LB and amp pairs are passive + active, passive + active and active + field respectively.

The search uses maximum upgrades and the actual equipment, materia, card levels and esper boards in your inventory. Each build describes the attacking form. Only one copy of an item is allocated per owned copy. The solver prioritizes resistance requirements, then damage. It compares leaders and support again with the proposed gear equipped. Each pass can reassign a slot across all members at once, including three-way trades. It also tries paired changes within a build, such as replacing an accessory and a materia together to keep TDH capped. When the first start misses a requirement, it can retry with tighter elemental thresholds before optimizing again at the requested values. The final checks use `st` and the original inventory counts.

Each slot assignment is exact for the current forms, support and other slots. The joint search is heuristic. In particular, it shortlists four alternatives per slot for paired moves and can miss combinations that require changing several slots or forms together.

Setup is a burst potential estimate. The planner compares a party imbue or none, individual imbues, elemental weapons, innate elements and one field per side. It optimizes groups of up to four single-target casts together, keeping effects from the same cast on the same recipient. With more than four casts the group order can affect the result. With Phantom Thief, Mastermind or Christmas Thief Xon it models sharing stat buffs and killers, including a one-turn buff copied before expiry. It does not spread amps. Check action order and availability in battle. The planner does not schedule cooldowns, gauges, survival, every skill unlock, or mutually exclusive casts. Modifiers use the fully raised kit, so verify conditional actions and gear-specific move changes. Units with no modeled damaging action show a basic attack estimate.

The generated tables in `agent/src` require no runtime download. Regenerate `spots.tsv` with the test `tour::tests::spots`, and the others with `tools/bursts.py` and the [Offline tools](https://github.com/hieu-lee/ffbe-offline-tools) as described in the script.

### Check one unit

Gearing: `ffbe st rain` prints what the unit really has with its present gear:

```
100000102 Rain 2* lv6/30
R Broadsword; L -; head Bronze Helm; body Leather Plate; acc Iron Gloves; acc -; card -; esper -; materia -
HP558 (508+10%) MP20 (20) ATK33 (18+15) DEF41 (17+24) MAG17 (17) SPR16 (16)
stat% (cap 400): hp 10
Broadsword: sword dmg 105-125%
```

- `-` is an empty slot. `ATK33 (18+15)` is the total, then the base (level, pots, card), the
  passive % and what no % applies to (equipment, esper, flat boosts).
- A total over its cap reads `evade 100(+25 over)`; `lbdmg 200/300` is value/cap. Killers read
  `dragon 75/50` (physical/magic).
- `doublehand%` and `dualwield%` raise equipment stats only, and only with that weapon setup.
- `if bow: mag+20%` lines are passives that do not count now. `-` lines are effects without a
  total (counters, start-of-battle effects), in the game's words.
- `ffbe st rain +def` lists each owned item that would raise the total, with the real change
  against what the unit wears now in that slot: `+7 head Bronze Helm free x2 [Lasswell]`, with
  the unworn copies and the wearers. When all slots of a kind are full, it replaces the item
  that matters least. `worn +12 body Leather Plate` lines at the end are what the unit wears
  for this stat, and what it would lose without them.

## Build

Requirements: Rust, the Android NDK (found through `ANDROID_NDK_HOME`, or the newest
`ndk/*` under `ANDROID_HOME` or `~/Android/Sdk`), and
`rustup target add x86_64-linux-android`. For the Windows version also mingw-w64
(`apt install gcc-mingw-w64-x86-64`) and `rustup target add x86_64-pc-windows-gnu`, and to run it `unzip` in WSL; without the
compiler the release build stops (`FFBE_NO_PC=1` builds a CLI for the emulator only).

```
cargo build --release      # also builds the agent and embeds it in target/release/ffbe
cargo test                 # about a second after the first time; needs neither the NDK nor the game
```

A debug build leaves the agents out, so only a release build can talk to the game.

`ffbe` starts the agent by itself, and replaces it when the agent changes. The game can keep running
during development.

## Configuration

| env | default |
| --- | --- |
| `FFBE_PC` | `/mnt/c/Users/$USER/Exvius`: the folder of the Windows version. With an `Exvius.exe` or a `ReVision.exe` there, the CLI plays that one, else the emulator (`FFBE_PC= ffbe` forces it) |
| `FFBE_TRACE` | when set, each request to the Windows version prints its time on the error output, and `play` each page that it sees. After an input a second line tells when the game was ready again, counted from the first input of the request (for `to` and the stones of an esper from the last step), and how long the screen then took to stand still |
| `FFBE_LOOK` | when set, each request to the Windows version is answered by a program of its own that only looks: a build in the making can so try `s`, `bag`, `quest` and the like while another one plays, whose agent it would otherwise end. Give it its own `FFBE_CACHE` |
| `FFBE_ADB` | `/mnt/c/Program Files/BlueStacks_polar/HD-Adb.exe` (WSL plus BlueStacks) |
| `FFBE_SERIAL` | `127.0.0.1:6610` |
| `FFBE_PKG` | `com.exvius.offline.test` |
| `FFBE_OFFLINE` | `/mnt/c/Users/$USER/Exvius`: the folder whose tables answer questions about monsters while FFBE ReVision is played |
| `FFBE_CACHE` | `~/.cache/ffbe` (last screen, the agent `.so` to push, `tables`: copies of the tables of the Windows games), with `FFBE_PC` a folder in it for each game |

The Windows version has to be newer than 0.2.13-2, which takes no touches from other programs. The CLI
runs in WSL and puts its agent into `ffbe-cli/` in the folder of the game. The window may be covered and
needs no focus; minimised, the game sleeps, and the next command brings it back. The mouse stays free, but a
click into the window counts as a touch as well.

The Windows version of FFBE ReVision is another game in a folder of its own:

```
FFBE_PC=/mnt/c/Users/$USER/ReVision ffbe
```

Everything that works on the screen works there, and `i` for what the tables of the game hold: units, abilities, gear,
materia, recipes, espers, quests with their objectives. The rest is on the server. So `own`, `st`, `opt`, `i banner`, `i event`
and the filters `/new`, `/board` and `/banner`, and `/drop` of an item, say that they cannot know, and `to`
finds no banners and no folders of the vortex.
What it tells about monsters, also `i foe`, `i foes`, `/ai`, `/drop` and `/hpN`, comes from the tables of the Windows version of Exvius Offline
when it is there too and has the monster; it does not have to run. The first line says so: `from Exvius Offline, FFBE
ReVision may differ:`. Otherwise a monster has only its kind and text, and these filters say that they cannot know.
Both games, and copies of them in other folders, can run at the same time.

For the emulator, enable ADB in the BlueStacks settings first. For portrait fullscreen on BlueStacks Desktop,
close BlueStacks and set `bst.freeform_launch="0"` in `Users/<SID>/user.conf` under its data
directory. This affects all apps. Resizing after launch can crop or freeze the game.

## How it works

- `agent/` serves `127.0.0.1:47123` (for a Windows version a port of its folder, 47200 to 48199). In the app it is a `cdylib` loaded with `cmd activity
  attach-agent` (`phone.rs`). For the Windows version, which runs the same `libgame.so`, it is a
  program of its own (`pc.rs`): it reads the memory of the game from outside, and a Windows task starts
  it, and with it the game, on the desktop. It walks `Director::_runningScene`, projects
  each node's transform through the default camera, and classifies nodes: labels,
  bitmap-font glyphs (joined into text), atlas sprites (named from their plist frames),
  touch objects, and buttons. It then hides what large opaque sprites cover and what
  scroll layers clip, and groups texts into the buttons or panels under them. Taps and
  swipes are `MotionEvent`s to the cocos GL view, or messages to the window on the PC. All points
  are in a surface 900 wide (1800 in the wide picture of the PC version, where things keep their
  size), whatever the size of the game's window, and are converted to its pixels for a touch. No
  display rotation or window-offset guessing is needed. Structure offsets come from the exported
  getters of the shipped `libgame.so` (cocos2d-x 3.16).
- `agent/frames.txt` maps (texture, rect) to the atlas frame name, plus the glyphs of the
  bitmap fonts. To regenerate it, copy the packs out with `ffbe pull` (they live under
  `/data/data/<pkg>/files/{en,common_lang}/sd/...`; the APK's built-in packs are in
  `files/exvius/data/static/client/game-assets.apk`). Pass them in the bind order that the
  game logs as `CriUtilFileLoader::lastingBindCpk`:
  `python3 -I tools/frames.py <packs...> > agent/frames.txt`.
- `cli/` talks to the agent through `adb exec-out … | nc` (`phone.rs`), or through the agent program,
  which hands a request on (`pc.rs`). Queued steps go in one round trip; on the phone, key events
  (`input keyevent`) and waits (`sleep`) run in the device shell between the requests.
- `i` and `own` read the files of Exvius Offline where the game runs: the decoded master
  tables (`mst_decoded`, `text_decoded`), the save (`state/campaign.json`, never written), and,
  for banners, events, and drops, the server's rule files inside `game-assets.apk` (through
  `unzip`, on Windows `tar`). `agent/src/data.rs` describes each kind in one table (`KINDS`); `fx.rs` turns
  effect parameters into text with the game's own explain templates. FFBE ReVision loads encrypted
  tables; `tables.rs` writes them in the plain form when the agent starts and when the game has loaded new ones. For the Windows
  games the CLI answers `i` itself with the same code, from copies on the disk of WSL (`files.rs`: `tables` in `FFBE_CACHE`, up to 350 MB,
  made anew when the game has other tables), as starting a Windows program and looking at its drive take most of the time. The
  first lookups after an update take some seconds. To try a query on host
  copies: `ROOT=<exvius dir> Q="i rain" cargo test real -- --ignored --nocapture` in `agent/`.
- `tour` (`agent/src/tour.rs`) reads the scripts as the game's MapDrawManager does, from its memory; `visit`
  (`agent/src/talk.rs`) walks to one thing and reads the talk: it looks at the screen after each frame and taps a line, the skip
  button or the answer as soon as it shows. `n` leaves talks to it too, so a long scene takes one request.
- `to` (`agent/src/route.rs`) takes the way from the master tables (and the vortex's folders from
  the rule file `event_banner_tree.json`) and finds each place on the screen by its id: every
  map scene keeps a list of its places, and the node tag of a tile is its position there. Only the
  stages of a Dark Visions domain are found by their names.
- `st` (`agent/src/stats.rs`) computes stats from the offline save and the master tables. The
  formulas and caps are those of `libgame.so` (`BattleUnitPassive`, `BattleUnit::getTotal*`).
