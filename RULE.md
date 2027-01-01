# How to play with `ffbe`

Rules and know-how for an LLM that plays FINAL FANTASY BRAVE EXVIUS (Exvius Offline) with the
`ffbe` command. `ffbe --help` lists the commands; `README.md` explains the output in detail. This
file tells how to use them to play well. Read it once in full, then act.

## 1. Hard rules

1. **Never spend lapis unless the player told you what to buy.** Anything that asks to spend
   lapis gets `no`: summons, energy refills, more unit slots, a "continue" after a defeat, and
   the unlocking of a summon banner after its free pull. Read the question on the screen before
   every `t yes`.
2. **Never use up a thing that cannot come back without a reason**: rare units (as fusion
   material, in `Convert`, or for EX awakening), summon tickets, trust and ability materials.
   Never sell or convert a unit of `NV`, `NV+`, or `7*` (see `own unit`) without an order.
3. **Never edit the save or the game's files.** `own`, `st`, and `i` only read them.
4. One command plays at a time: a second one that touches the game waits, or ends with an error. Lookups (`i`,
   `own`, `st`, `opt`, `chain`) and looks (`s`, `map`, `hits`, `tour plan`) may run beside it, many at once.
   Lookups never start the game.
5. Believe the screen, not your memory of it. Every call prints the settled screen; act on that.
   If a result surprises you, run `ffbe` again before the next tap.
6. When a command fails twice in the same way, stop repeating it. See section 11.

## 2. Work with few tokens

- **Put a whole plan in one call.** Steps run in order, and each text target waits for its screen:
  `ffbe to quest "Earth Shrine - Exit" t Next`. Ask for a screen only where you need to decide.
- **Prefer ids** of the screen you just saw (`t 4`): exact and short. After any step that changes
  the screen, use names.
- **Type whole words in lists.** `t Cura` finds the skill `Cura` also when it is out of sight. A
  part of a word searches the whole list first, which can take a minute.
- Cut long output with a filter instead of reading all of it: `ffbe i "Red Mage Ingus /LB+"`,
  `ffbe own gear sword`, `ffbe st rain +atk`.
- No waiting is needed between steps. `w MS` is only for effects that never settle.
- Story and dialog (`»` lines, `skip`): `n` goes through all of it, `hear` prints every line, as of somebody who tells where a thing is.
- Results of a quest: `n` goes through all their pages, also those without a button, and
  `ffbe to PLACE` does the same on its way.
- A lost battle: `n` goes on to the question that follows, which wants lapis: `t no`, then `t yes`
  gives up. Before that no `to` works.
- Another page that only shows something goes on with a tap anywhere: `t 450,800`.

## 3. Find your way

| Want | Do |
| --- | --- |
| Any quest, dungeon, town, event, page | `ffbe to NAME`, from anywhere outside a quest |
| What does this place give? | `ffbe i quest NAME` (energy, EXP, who may join, objectives, lapis, the game's hints about the boss) |
| Where is this monster, item, or material? | `ffbe i NAME /fought`, `/from`, `/drop`; `/new` = quest objectives not met yet that give it |
| What do I have? | `ffbe own unit`, `own gear`, `own card`, `own esper`, `own item NAME` |
| How strong is my party? | `ffbe st` |

`!X is not open (way: ..)` tells, where the game knows it, what opens X (a quest, a scene, a talk) and what comes next in the
story for that: `ffbe to` that quest or town. In a town `ffbe tour story` goes to a scene to which you have to walk. When it
tells nothing, play the story quests marked `NEW` before it. `!finish or leave this quest first` means that a battle or exploration is still
running: finish it, or give it up (`t menu t escape`; what it gave so far is lost).

A quest row reads `★2/3 .. energy 5 battles 3 difficulty 10`: two of three objectives are done.
`NEW` was never played. Energy shows on `Home` (`NRG 45 /62`). A quest that costs more than you
have asks for a refill: answer `no`, and do something without energy.

## 4. Play a quest

`ffbe play QUEST` does this by itself with the party, gear and items that are set, and says at the end which stars are missing.
`ffbe play QUEST plan` first shows whether it can meet each objective, and who can do it. By hand:

1. `ffbe to QUEST` stops at its start page, which lists the **objectives**. Those with `+clear` are
   done. Each open one is worth something (usually 10 lapis; completing the quest 20), so plan the
   fight for them.
2. `t Next`: choose a **companion**. Take one whose skills help with the objectives or whose damage
   carries the fight. An unknown unit: `ffbe i UNIT`. The same companion is not offered again for
   a while.
3. The next page shows the party, espers and items. `t departure` starts. Change the party before
   that if the objectives ask for it.
4. Fight (section 5). `n` skips talks between the waves.
5. After the last wave come the results. Read what you need (`t "Damage Details"`), then
   `ffbe to` the next place: it goes through them. A window that asks to add the companion as a
   friend or to buy something is answered with `no` or `close`.
6. Check the row: is it `★3/3`? If not, look at the objectives again and replay it once with a
   plan for the missing one.

### Objectives and how to meet them

Meet the special ones **early, in the first wave that allows it**: strong units end a fight before
the slow objective is done. If a hit would kill too soon, let the others `defend`
(`sw UNIT d150`), and let the unit with the task act first.

| Objective | How |
| --- | --- |
| Use a limit burst, "N or more" | Wait until `LB100%`, then `sw UNIT r250 t +LB t UNIT`. Fill faster with skills that fill LB (`i UNIT /LB+`) and by defending while foes attack. In the last wave wait until enough gauges are full and use them together: the first one can end it |
| Use a named spell or skill ("Use Fire") | Exactly that one: Fira does not count for Fire. `i Fire` tells who learns it; take that unit along for the quest |
| Use magic / white / black / green magic | Any spell of that colour. The skill list shows it: `mp 10 black 3`. `Cura` counts as white |
| Deal fire (ice, ..) damage | A spell or skill of that element. "2 or more times" counts uses. An `En-` spell (`Enfira`) gives the element to normal attacks |
| Evoke an esper, or a named one | The unit with the esper on it, at `evoke gauge 10/10`: `sw UNIT r250 t ESPER-SKILL t UNIT`. The esper of the companion counts too: the list of companions shows it |
| Defeat X with a limit burst, magic, an esper | Weaken X with the others until all full bursts together surely end it (one that leaves it alive empties the gauge), then set them all and let them go in one chain (`turn`); for magic or an esper to half, then finish it with that. Keep the rest on `defend`. Skills with many hits, all on one frame, fill the limit gauges best; for the evoke gauge let them hit one after the other |
| No magic, no items, no limit bursts, no recovery magic | Do not use the button `auto` with units that would. Plain attacks are safe |
| Clear without an ally being KO'd | Heal in time, `defend` before big attacks; units that are too weak stay home |
| Party of N or less, only units of a kind | Change the party on the start page. With `(companion included)`, and in `5 or less`, the companion counts as one more: `Depart without companion` stands at the end of their list |
| Clear within N turns | Buff on turn 1, then full damage |
| No continues | Never continue; it costs lapis anyway |

## 5. Battle

The screen gives everything: foes with HP, the `+target`, and one line per unit:
`Rain LB75% 531/558 20 cmd=attack` = LB gauge, HP, MP, the queued command. No `cmd=`: this unit has
acted. The turn ends when all have acted; the next screen comes when the foes are done.

- **Attack**: `t UNIT` carries out the queued command. Tap a foe first to aim.
- **Skill, magic, LB**: `sw UNIT r250` opens the list, `t NAME` queues it (a skill for an ally or
  a single foe then waits for a tap on the target), and `t UNIT` casts it.
- **Defend**: `sw UNIT d150 t UNIT`. **Items** (packed before the quest): `sw UNIT l250`.
- **Skills cast several times a turn** ("cast 3/turn"): pick that skill, then the picks, one by
  one: `sw Ingus r250 t "Triple Determined Knight" t Fira t Fira t Fira t Ingus`. Tap the target of a pick
  for an ally right after it: `t Prayer t Rain t Prayer t Clive`. `~` = cannot be chosen now.
- **Brave Shift** (units with it): `sw UNIT r250 t "brave shift" t list_return`. The other form has
  other skills and often its own role; `st "UNIT shift"` shows it.
- **A whole turn in one call**: `ffbe turn 1=Chainsaw 2=Chainsaw '3=Cura>1' 4=def '5=finish Rockbreaker'`. It works the frames
  out, checks each command before anybody acts, and prints the damage. Tap a foe first to aim (`t Golem turn ..`). A skill that
  hits and breaks DEF is an attack for it: to have it before the others, give all of them frames (`'1=Armor Break@0' 2=atk@40`).
- **Repeat**: `t reload` queues everybody's commands of the last turn, `t memory` carries them out.
- The button `auto` (`t auto`) attacks without thought. Use it only for foes that cannot hurt you and when no objective
  is open. Set `speed x3` once; it stays.

### Deal damage

Damage of an attack is the product of these factors. **Because they multiply, one bonus of each kind
beats a second bonus of the same kind.** The formula shows where the next point is worth most:

```
ATK² / DEF  (magic: MAG² / SPR)
 x modifier        what `i` prints as `phys x400`
 x level, weapon damage range, a random 0.85-1
 x (1 + killer)  x (1 + LB damage, for a limit burst)  x (1 + jump or evoke bonus)
 x (1 + element amplify)  x (1 + weapon imperil)  x (1 + element weakness)
 x chain
```

1. **ATK/MAG counts squared.** Passive stat % adds up to a cap (400%, Neo Vision+ 600%); `st` shows
   `(+25 over)` for what is wasted. The leader skill comes on top of that cap.
2. **Buffs and breaks**: of each kind only the highest one counts: ATK buff, LB damage buff, element
   damage buff, killer buff, DEF break, element imperil, weapon imperil. A second caster of the same
   effect, or the same skill twice on one ally, wastes the action. What comes from another source adds
   up: passives (up to their cap), the best buff, and the field.
3. **Break** DEF against physical attackers and SPR against magical ones.
4. **Element**: imperil it, hit a weakness (`res Fire -50%` in the skill list), avoid a
   resistance. Amplify fields are for one element: build the party around one element.
   A field is another kind than a buff or an imperil: both count.
   An attack with several elements, those of the weapon included, meets the average of the resistances.
   A boss with `non-elemental+95%` in `i monster` takes only 5% from attacks without an element: use
   elements whose resistance is lower than that after your imperils.
5. **Killers**: a bonus against a race, capped at 300. `ffbe i MONSTER` tells the race,
   `st UNIT +dragon` the gear that helps. A killer for the wrong race is worth nothing.
6. **Chain**: a hit chains when it comes from **another unit** than the last hit on that foe, at
   most 20 frames later. It adds 10%, +20% for each element that both hits share, and +30% when
   both land on the same frame (spark). Two hits in a row of one unit break the chain, so pair
   units with the same chain family. `ffbe chain SKILL / SKILL` gives the frames for `x`.
7. The **finisher** lands on the top of the chain (next section).

Order in a turn: imperils and breaks, buffs, then the chainers together, then the finisher.

**Limit burst level.** `i UNIT` shows a limit burst at its highest level, and behind it what it does before:
`L1: 12900LB x150, L40: x150` next to `mag x1100` means that this one is seven times weaker up to
level 40, and only the awakened unit (NV+, `awaken to` in `i UNIT`) gets to 50. Many newer ones are nearly at
full strength from level 1 (`L1: x620, L40: x740`); `other effects` there means that too much differs to list. `own unit` shows the level (`LB1`). So look there
before you choose the finisher.

### Kill on turn 1

A boss that is dead after turn 1 does nothing. Build the party for that:

1. **Leader** with the biggest leader skill (+2000%), and party members of its categories. It counts
   more than all gear together.
2. **One finisher**: the limit burst with the highest `x` at its present level. Its gauge has to be full
   on turn 1: an ally has to fill it (`other ally: .. LB+6000`), because `Fill LB` costs the turn.
3. The buffer and breaker: DEF/SPR break, element imperil, weapon imperil on the boss, then the buff
   with LB damage on the finisher. One cast on each unit; use the rest for a second damage dealer.
4. **Companion** for what the party lacks: element damage buff for all, killer against all races, a higher
   imperil. `battle start:` effects cost no action.
5. The others chain with the finisher's element (next section).

Multiply it all before the fight, cut each attack at 10 billion before the chain ("Damage limit" below), and
compare with the HP. With several times the HP in hand nothing can go wrong.

### Land the finisher on the top of the chain

The strongest attack of the party should not start the chain, it should land when the chain is at
its limit, with everything else active: stat buffs, LB damage boosts, DEF or SPR break, element
and weapon imperil, amplify field. Too early, and the chain is still low; more than 20 frames too
late, and the chain is over, so it hits for x1.

1. One turn, or the turns before: all buffs, breaks, imperils, and the field. Check how many turns
   they last (`4t` in `i UNIT`), so that all are active together on the turn of the finisher.
2. Choose two or more chainers with the same family, and let them cast several times. Two that
   hit on the same frames add 50% with each pair of hits, 90% with one shared element. So x4 takes
   about 6 pairs (4 with the element), x6 about 10 (6), and x8 about 14 (8).
3. Let the planner find the frames. Name the finisher last, with its present chaincap from
   `st UNIT`, which is the first number (`chaincap 100/200` is `+100`; none there: no `+N`):
   `ffbe chain bolting strike x2 / bolting strike x2 / finish True Octaslash +200` prints
   `x @391 @391 @0: 37 hits chain 36 spark 18 x3.63 x3.72 x6.00 peak x6.00`: the taps for each,
   then the average multiplier that each gets. The finisher should be near its limit.
   `xN` is how often the unit performs the skill in the turn. The planner does not know the
   weapons: a physical skill of a dual wielder is `x2`, cast three times it is `x6`. The second
   weapon does not repeat magic or a limit burst, but magic cast twice is `x2` too.
4. Queue all commands (`sw UNIT r250 t SKILL ..`), then tap with these frames:
   `ffbe x A@391 B@391 FINISHER@0 hits`. The finisher is often tapped **first**, because a limit
   burst hits seconds after the tap.
5. `hits` tells when the last `x` hit, with a new line after each gap of more than 20 frames:
   `@378-586 1301010401, 58 hit frames, most 1300917600 @565`. The finisher (`most`) has to be in the
   line of the chain, near its end. Alone in a later line it came too late,
   alone in an earlier line too soon.
   Compare its damage with the plan's multiplier: a chain also breaks when one unit hits twice in a
   row, which the lines do not show. (Hits on one frame count as one here.) The numbers are the HP that a
   foe lost: judge a finisher on one that survives it. Of several foes each has its own lines with its name:
   one that covers another (`Cover`) takes its blows later, which ends the chain. `the tap for @174 came 31
   frames late` before them means that the PC was busy: that tap missed its frame.
6. `~` before a name means that its delay is an estimate, and 30 frames are enough to lose the
   chain. Measure it once: `ffbe x UNIT@0 hits` with its attack alone on any foe. The first number
   goes into the plan: `finish Omnibus Omega +400 @82`. A limit burst without `~` was measured before.

- **One-hit finishers** need one exact moment: right after the last chain hit that reaches the limit,
  at most 20 frames later.
- **Finishers with several hits** (for example Supreme Deva Akstar) need the chain to go on *during*
  their attack: two hits in a row of one unit break it, so the chainers' hits must fall in
  between. Take chainers with many hits and more casts (`x3`), and look for a high multiplier of
  the finisher in the plan. If the damage sits in the last hit, only that one has to be on top.
- A finisher with a high share of the party's damage is worth waiting for; a weak one is not. Then
  let all chain.
- Turn Options > Limit Burst Display off: cut scenes stop the clock.

### The fine points of builds

**Chain limit.** A chain stops at x4. "Chain cap" passives raise that by at most +200%, to x6, and
one kind of unit gets further:

| Setup | Limit |
| --- | --- |
| One weapon, magic, or two weapons without the passives below | x4, plus `chain cap+..%` from passives, gear, materia: at most x6 |
| Two weapons with "Dual Wield Boost" (True Dual Wield) | x6 at once; chain cap gear adds nothing |
| Two weapons with the higher form (Master Dual Wield) | x6, **plus** chain cap passives: at most **x8** |
| Both dual wield forms on one unit | x8 at once |

- `st UNIT` prints it: `chaincap 100/200` is x5 now and x6 possible; `300/400` is x7 of x8.
- So a master dual wielder without +200% from passives leaves damage behind: find the rest with
  `st UNIT +chaincap` (materia such as Chain Comprehension +50% or United Souls +100%, some
  accessories). Many units have it in their own passives; then a slot for it is wasted.
- A two-handed unit has nothing to gain past x6. Its strength is the weapon's damage range.
- The two dual wield forms need two real weapons: a shield or an empty hand turns them off. The
  `chain cap+..%` passives work with any weapon, unless `st` shows them behind `if <weapon>:`.
- `chaindmg` and `elemchaindmg` are another thing: how fast the chain grows. The higher the
  limit, the more they help, because a short chain never reaches the limit otherwise.

**Weapon damage range.** Most one-handed weapons do 100-130% (115 on average), two-handed ones about
150% (bows 160%). `st` and `i` show it. This factor (x1.5 against x1.15) shows
in no stat. It counts for physical attacks only.

**One hand, two hands.** `doublehand%` and `dualwield%` multiply only the stats of the equipment (cap
400), and only in their setup: one weapon with an empty hand, or two weapons. A
shield ends both, except for doublehand passives that `st` marks `(shield ok)`.
Some doublehand passives need a one-handed weapon: the line `if ..:` in `st` tells what is missing.
With doublehand at its cap, a weapon with 50 ATK more gives 250.

**Dual wield** makes a unit use its physical abilities once per weapon, but not limit bursts,
magic, or evocations. For an LB attacker one strong setup counts, not the second swing.

**Damage limit: 9,999,999,999 for each attack** (10 billion). The game computes the damage of the whole
attack first, cuts it at this limit, splits it over the hits, and only then multiplies each hit with the
chain. (A limit burst at the limit shows it: each of its hits of 3% does 300,000,000. The hits are not
equal: in many limit bursts the last ones carry a third or more, and those have to be on top of the chain.) So:

- An attack at the limit gains nothing from more ATK, killers, or imperils. **Only the chain still counts**: an
  attack of many hits on top of a chain of x5 does up to 50 billion. (Seen up to 15.6 billion so far, with 24 hits.)
- Then **take gear away from the finisher and give it to the next damage dealer**, as long as the finisher
  still reaches the limit. Damage grows with ATK squared: with twice the needed damage it can lose about 30% of
  its ATK, with four times half.
- Leave a margin for the random 0.85 and the low end of the weapon range: aim at about 1.3 times
  the limit on average, or use a weapon with a narrow range.
- `t "Damage Details"` on the result page lists the sum of each unit's damage. Exactly 9,999,999,999 = one attack at
  the limit without a chain; more = a chain, or several attacks.
- Bosses with hundreds of billions of HP need more attacks at the limit: a skill cast several times, dual wield,
  and more than one finisher.

**Slots that are easy to waste**

- A passive over its cap (`st` prints `over`), a killer over 300, a second item with the same
  ability that does not stack. `st UNIT +STAT` counts all that: it lists the real change.
- Conditional passives (`if katana: atk+140%`): count them before you choose the weapon.
- An element on the weapon changes all physical attacks: it helps with a weakness and ruins
  damage against a foe that resists or absorbs it. Check the boss first.
- One copy of a piece can serve several parties, but only one unit in the same party. Give the
  best pieces to the unit that gains most from them, not to the strongest one.
- Resisting one ailment 100% keeps a unit acting; resisting it 60% does not.

### Survive

- Against bosses bring: one unit that heals and removes ailments, one that lowers damage or
  guards (cover, provoke), one that buffs or breaks, and one or two that deal damage.
- **Read the boss before the fight, not after a defeat**: next section.
- Ailments show behind the HP (`353/581 sleep 2t`). A unit without `cmd=` at the start of a turn
  cannot act: cure it, or plan the turn without it. Gear and materia that resist an ailment:
  `st UNIT +sleep`.
- A defeat asks to continue for lapis: `no`. Then change something: level, gear, companion, or
  plan. Do not try the same again.

### Read a boss

`ffbe sim NAME / UNIT ATK SKILL / ..` tells what a turn takes from it, and in FFBE ReVision whether poison works.
`ffbe i monster NAME` lists each version (find yours by its HP), then its skills. In them
"enemies" are your units. A monster with several versions has the skills of all of them there:
`ffbe i monster NAME /hp306000000` shows only yours, with all its rules.

```
No place in the battle of kings!: enemies: inflict paralysis+100%
Let it be done!: self: dmg taken-100% 1t*
ai: hp<50% once: Dark Aura; hp<10% once: Spectral Charge
```

`ffbe i monster NAME /ai` prints only the rules, all of them. For each action the boss takes the first rule that
holds:

```
ai 3: once: No place in the battle of kings! -> F11 C2+1
ai 9: C1=0 every 4t !F12: Let it be done! -> F12 C2+1
```

- `turn 3` = on turn 3; `every 4t` = on turns 4, 8, 12 ..; `once` = once in the battle; `else` = always.
- `F1` and `G1` = a flag is set, `!F1` = it is not; `C1` and `D1` count, `T1` is a timer. Behind
  `->` stands what the rule changes. The flags `F11` to `F20` start anew each turn.
- `foe 2 dead` speaks of the second monster of its group, `your party`, `your unit 3` of yours.
  `monster 504001005` is the one with that id (`ffbe i monster 504001005` names it); the parts of
  one boss share an id, and their headings count them: `ai of hp40000000 monster 411001001 part 2`.
  `before_turn_lb` = a limit burst was used before this turn (`!before_turn_lb` = none was);
  `magic_fire` = it was hit by fire magic.
- `at atk_max` = hits the unit with the highest ATK. `40%` = the chance of the rule.
  `Dispel (2)` = the second skill of that name in the list. `?` = an effect without a description.

Answer three questions before you enter:

1. **What stops my units?** Compare each `inflict` with the `ailment` line of `ffbe st UNIT` for
   every unit you count on. 100% keeps it acting; else bring the resistance or a cure, and
   know who casts it: that unit must resist by itself.
2. **What can I not survive, and on which turn?** Be done before it, or bring the guard for it.
3. **Where does its HP stop?** Several bosses cannot be brought from above to below a limit in one
   blow. They stop at 49% (Ardyn, Kefka) or 9% (Emperor, Ardyn) and act first. All had a rule
   `hp<50% once` or `hp<10% once` without a flag, with a skill on themselves. Keep a second
   strong attack for the next turn, and do not waste the best limit burst on the first blow.

## 6. Make the party strong

Cheapest first:

1. **Gear**: on `Unit`, `t UNIT t equip t equipment t strongest` opens "Optimize"; select the slots
   and the stat (each shows `+selected`), then `t decide`. Or look for the best single piece:
   `st UNIT +atk`. `ffbe gear 2 1=atk 3=mag` does it for several units of a party in one go, and `ffbe party 2 1=Rain`
   puts units and espers there first.
   **Each party keeps its own gear**, so a unit that is new in a party has other gear there, or none. Changes are
   saved when you go Home. A question about the Brave Shift form means that the other form is still bare: equip it too.
2. **Esper** in the slot below each unit (`no esper` on the Unit page), and a **vision card**
   (`visioncard` tab of the unit). For FFBE ReVision `ffbe esper` lists yours, `esper feed` raises one, and `esper board`
   finds the way to a killer.
3. **Leader**: its leader skill counts for all units that match. `st` marks the leader; the unit
   menu has `leaderchange`. A leader skill of +500% ATK is more than any gear.
4. **Level**: experience units and quests. Spend them on the units that you keep, damage dealers
   first. `ffbe level UNIT` tells the EXP that is missing, and spends it with `go`. `awaken to` in `i UNIT` lists what the
   next step needs; for FFBE ReVision `ffbe awaken UNIT` also counts what is there, and does it with `go`.
5. **Trust rewards** (TMR, STMR): `own trust TEXT` lists those of your units by what they do. A trust moogle of 100%
   gives one at once, whatever the rarity of the unit; a super trust moogle needs an NV or 7* unit. The shops of
   series events sell both for the certificates of 3 or 4 runs. Fuse them at `Enhance/Awaken`, `Awaken Unit/Obtain`.
6. **EX awakening** needs fragments of the same unit (from converting copies) and pearls. Ask
   before you convert.

Choose units by role and by what they share: same element, category (leader skill!), and chain
family. `i UNIT` shows all of it.

## 7. Lapis for free, in order of worth

**Series events first** (`ffbe i event NAME` says `Series Event`; there are about 18). Quests did not cost energy when
this was written. The highest level pays 100 lapis for each run, points with more lapis, and certificates for
the event's shop and box summon. `Exchange Shop` on its page sells pearls, super trust moogles, and
Azure Pearls (awakening to NV+). EX units in the party add points; the first clear of each level pays 100 lapis.
Let the game repeat it by itself: on the start page `t repeatsetting t ON num max t OK t departure` (the far end of
the slider means no limit). In a battle `t repeatswitch` ends it, `t auto` finishes the run. `ffbe auto QUEST N` does the
start, waits for the end, and sums up the drops; to stop it before, end that call first, then `t repeatswitch`.
Orbs come back one an hour and are lost when they are full: `ffbe arena`, `ffbe raid N QUEST ..`, and `ffbe colo N` (the
colosseum, which takes those of the arena) use them up. Give each its turn once (`ffbe help`); it is kept for the next time.
`Gil Snapper Tower` from these shops is an item that sells for 500,000 gil (`to item t Items t sell`).
Point rewards also pay Obnixus Drops and Xenostone Shards. Their pages, always open, sell killer and evasion
materia, units and moogles: `to shop t "Clash of Wills Exchange Shops"`, then `t arrow_large_r` until your currency
shows. `i item "Xenostone Shard" /mystic` finds a product by its name (`buys at ..`) without going there.
Most other exchange shops: `to shop t "Exchange Shop"`; a row is the shop's number (`at shop ..` of `i NAME`) and
what it takes. `t "Elena/Morgana"` scrolls to the shop that takes it and opens it. When a currency has two shops,
add the number: `t "900157 Dark Matter"` (`t` with only a number picks a row of the last screen).
A shop that is not in that list is under `to shop t "Permanent Exchange Shops"`, for example those for the Perma-VC
Select Ticket (7000216, 7000574), Star Quartz (7000456 to 7000458), Mystery Crystal, Log Quartz and beginner's tickets.

1. **Story quests**: 20 for completing each, 10 for each objective. They also open the maps,
   espers, and features (arena, expeditions). `NEW` rows and rows below `★3/3` are your list.
2. **Explorations** (`.. - Exploration`): the same objectives, plus treasure (section 8).
3. **Story events and raids in the vortex** (`ffbe to vortex`, tabs `event`, `special`, ..): each
   quest pays like the story. `i event NAME` lists the quests; `i quest NAME` the lapis. Easy
   difficulty first; many ask for no energy.
4. **Daily**: login bonus, `mission` and `panel quests` on Home, the mail (`mail`), the
   `Chamber of Riches` (`yes` only if the question says that the unlock is free, which it is once
   a day; else `no`), and the free summon of each banner (`to gacha`; the button says `free`).
5. **Trials** and towns' quests when the party can do them. Old series bosses pay 500 to 20,000
   lapis each, once. In the `Chamber of the Fallen` the button `Attack/Scorn trials` turns the
   list to the Scorn trials, which give strong gear.

Collect what is ready each time you pass Home: a number before `mission`, `mail`, or `news` says
that something waits. `ffbe to home mon` says it all in one report, and `ffbe mon` alone tells from the last reading what is
due next (`NEXT:`), like orbs that will be full: then no more come. It does not see what you spent or claimed since. Note a daily task that is done with `ffbe mon done KEY`.

## 8. Explorations and towns

**`ffbe tour`** first: it takes all chests and harvest points and begins or ends the quests of the place, on the shortest way.
`tour keys` also opens locked chests while the keys last. Read its `left:` lines: they say what a quest still wants.
`ffbe quest route` tells where all begun quests go on, land by land: plan a round of them with it, not one quest after the other.
It also talks to people who only open a way, but not when that starts a fight, costs a thing or belongs to a quest: a
boss that waits for such a talk is yours. The talk of a quest that it begins or ends can lead to a fight, so come with a
party that is ready.
In an exploration it walks around the boss, says its name and HP under `left:`, and leaves it and the goal to you (but it fights one that a begun quest waits for). Look the boss
up, heal, then `tour boss`: it fights the boss, takes what lies behind it, and leaves by the goal, which gives the stars that are met. It does
not look after objectives, neither "use a limit burst" nor "no magic": then play the quest with `play`, or fight the boss by hand
(`turn`) before. `play` does
the whole exploration, but begins and ends no quests and takes no way that a talk opens. The rest of this section is for what it leaves.
Both fight what comes on the way and stop when an ally stays down. Bring a unit with a heal for all allies, one that
revives and one that cures petrify: they use it.

The last line of a map screen lists the places with their tiles. `ffbe go chest`, `go harvest`,
`go 25,13`; `ffbe map 20` draws the surroundings when a way is unclear.

- Order: all chests, then harvest points, then the boss, then `goal`. The goal ends the visit;
  the question "end your exploration" gets `yes` only when you are done.
- Fights come up on the way: win them and send the same `go` again. A fight that ends without a
  command (some units attack as it starts) does not stop the walk. Save MP for the boss, heal
  between fights from the unit menu or with items.
- `locked chest` needs a key; leave it when you have none.
- No `harvest` listed on a map: it has none, all are taken, or the game has no materials for them.
  When no map of an exploration lists one, its harvest objective cannot be met; do not search.
- `!still on the way`: on a slow device a walk across a big map takes longer than 5 minutes. Send the
  same `go` again.
- `!no path` or `!no way to 'chest'` although the screen lists one: something lies across the way
  (`#` on `map`), or the way leads through another exit. Go through the exits that you can reach
  (`go X,Y`) first; a boss, a person, or a switch often clears it.
- Some walls are hidden paths: `map` shows them as `.`. A chest that seems out of reach usually
  has one.
- Talk to people in towns when a quest asks for it; `Quest Report` on the area page tells which.

## 9. Espers

`ffbe i esper NAME /fought` tells the story quest where an esper is won, `ffbe own esper` what you
have. All but Siren are in hidden dungeons that no story quest opens: the same line, and `ffbe to`
that dungeon, tell the steps that open them, mostly a person to talk to. Doors are
named in order from the entrance of the town, each on the map behind the one before: `ffbe go X,Y`
one by one. The story must have reached that town. In the order of the story:

| Where | Espers |
|---|---|
| Lapis: Grandshelt | Siren, Ifrit, Golem, Shiva, Ramuh |
| Dirnado, Olderion, Zoldaad | Diabolos; Carbuncle; Odin |
| Mysidia, Gronoa, Pharm, Land of the Crystals | Titan; Lakshmi; Kokuryu; Tetra Sylphid |
| Realm of the Dragon King | Bahamut |
| Paladia (after The Abyss): Georl, Gungan, Crystallis | Fenrir; Leviathan; Phoenix |
| Visectrum, Rubiena | Alexander, Anima; Asura |
| Levonia, Season 5 (after the finale of Season 3) | Garuda; Bismarck |

1. Before the fight: `ffbe i esper NAME` and `ffbe i MONSTER` for its element, weakness, and
   attacks. Use the weakness, resist its element, and never attack with its own element.
2. Bring a healer. Defend on the turn before its big attack.
3. The esper joins after the win. Put it on a unit, and evoke it when an objective asks for it.
4. Esper page (`ffbe to espers`): stones raise its level, points (CP) open its board. First the stats
   of the unit that wears it, then killers; `ffbe i esper NAME /board` tells the way to them.
   - In FFBE ReVision `ffbe esper feed NAME` and `ffbe esper board NAME NODE go` do all of this, and
     `ffbe esper` lists levels, CP and stones.
   - `sumpowerup`, then `ffbe t "Red Supercite"` turns the stones to that one and opens the choice of
     the number (`ffbe num N`); `powerup` uses them. An ore gives CP instead of EXP.
   - A stone counts 1.5 times for the espers of its color: the screen says `EXP x1.5` on it, and
     `ffbe i Red Supercite` names them.
   - Each level takes its EXP anew, so the last levels of a rank cost by far the most; `ffbe i esper
     NAME` has the sums. What goes beyond the highest level is lost: end a rank with small stones.
5. Its trials (`Trial of ..`) raise its rank. They are much harder than the story fight.

## 10. Plan like a player

Keep a short list and work it from the top: (a) what the player asked for, (b) what opens it (a
locked place: which quest is next?), (c) free lapis on the way. Before each quest ask: which
objectives are open, who meets them, is the party strong enough? After each quest: did it work,
and what is `NEW` now?

- Note what you learn about a fight in one line, so that a second try starts from it.
- Prefer quests that serve two goals, such as a `NEW` story quest with objectives that you can
  meet.
- When all is blocked by strength, do section 6 for the main party, then try again.

## 11. When something goes wrong

| Symptom | Do |
| --- | --- |
| `!no item matching '..'` | Read the screen printed below it; use the id or the exact name |
| The screen does not change | `ffbe w 1500`, then `ffbe`. Still the same: `t 450,800` or `k back` |
| `!no way out of ..Scene` | Back was tried already: look at the screen and tap what leaves it; tell the maintainer |
| `the game does not respond` | `ffbe start` relaunches it; what a running quest gave so far is lost |
| `the game slept and is awake again` | The message says whether something was done, and the screen as it is now follows. Compare it before you go on: never repeat a `yes` blindly |
| A tap did the wrong thing | `k back` or `cancel`; never `yes` to a question you did not want |
| A battle seems stuck | `ffbe s`: a dialog (`n`), an unfinished pick (`t list_return`), or a unit with `cmd=` left |
| Wrong or missing information | Compare with `ffbe raw` (all sprites and texts), then tell the maintainer |

A useful report has: the command, its full output, what you expected, and the scene name (first
line). Then go on with something else that does not need the broken part.
