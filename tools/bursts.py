"""Regenerate the compact opt catalog with ffbe-offline-tools (be546d9).
PYTHONPATH=../ffbe-offline-tools/tools python3 tools/bursts.py /path/to/data/static
No save or player inputs.
"""
from collections import defaultdict
from pathlib import Path
import sys

import burst
import support
from game import Game, BURST, BURST_ELEMENTS, GROUP, IS_SHIFT, MAX_LEVEL, PASSIVE, RARITY, SERIES, STATS, UNIT_ID, VISION

def forms(game):
    groups = defaultdict(list)
    for u in game.units.values():
        if u[UNIT_ID][:4] not in ('7000', '8000') and u[GROUP] != '347000107':
            groups[u[GROUP] if u[GROUP] != '0' else u[UNIT_ID]].append(u)
    by_series = {}
    for group in groups.values():
        base = next((f for f in group if f[IS_SHIFT] != '1'), None)
        if base and game.names.get(base[UNIT_ID]) and int(base[MAX_LEVEL]) > 1 and not base[UNIT_ID].startswith('90'):
            key = int(base[VISION] or 0), int(base[RARITY])
            if base[SERIES] not in by_series or key > by_series[base[SERIES]][0]:
                by_series[base[SERIES]] = key, base, group
    return sorted(by_series.values(), key=lambda x: x[1][UNIT_ID])


def move(a):
    # Stats are zero-based. -1 means no secondary stat. Empty element list = locked neutral.
    els = '*' if a['elements'] is None else ''.join(map(str, a['elements'])) or '-'
    values = [a['mod'] + a['boost'], a['stat'], a.get('second', -1), a['attack_class'],
              a['evocation'], a.get('skill', 0), a.get('twice', 0), a['mp'], a.get('jump', 0),
              a['lb'], a['evoke'], a['buff'], a.get('buff2', 0), a['focus'], a.get('focus2', 0),
              a['killer'], els, *a['amplify']]
    return ','.join(map(str, values)) + ' ' + ' '.join(a['name'].split())


def build(game):
    for _, base, group in forms(game):
        for u in group:
            if u is not base and u[IS_SHIFT] != '1':
                continue
            other = next((x for x in group if x is not u), None)
            attacks = burst.attacks(game, u, other) if u[BURST] in game.bursts else []
            # burst.attacks weights the innate jump bonus by the jumping hit's
            # share. Apply the same share to the actual gear-dependent bonus.
            if any(a.get('jump') for a in attacks):
                innate = sum(e[1] for e in game.kit(u) if e.passive and e.kind == '17')
                for a in attacks:
                    if a.get('jump'):
                        a['jump'] = round(a['jump'] / innate, 8)
            # Selectable identical-power elemental LBs verified on the Offline versions.
            for a in list(attacks):
                if not a.get('skill'):
                    for alt in {'840000330': range(331, 334), '840000305': range(306, 309)}.get(u[BURST], ()):
                        row = game.bursts[str(840000000 + alt)]
                        el = [i for i, x in enumerate(row[BURST_ELEMENTS].split(',')) if x == '1']
                        attacks.append(dict(a, elements=el))
                if base[UNIT_ID] == '401016307':
                    a['lb'] = 0  # Night Awakening requires morale
                if base[UNIT_ID] == '401014527':
                    a['buff'] = min(300, a['buff'])  # Arcane Supplementation requires morale
            slb = game.lasts_for_burst(u)
            unit = base if slb else u
            stats = []
            for s, col in enumerate((*STATS, 'em5hx4FX', 'L0MX7edB')):
                order = (s + 2) % 6
                vals = list(map(int, unit[col].split(',')))
                total = sum(vals[1:]) + (vals[1] // 10 if unit[VISION] in ('1', '2') else 0)
                total += sum(int(r['3X2V5mxS'].split(',')[order]) for r in game.ex_steps[unit[GROUP]])
                total += sum(int(r['xHZj7Va5']) * int(r['es0Yun3Z']) for r in game.bonuses(unit) if r['xm7c08IS'] == str(order + 1))
                stats.append(total)
            skills = [k for k in game.skills(unit) if game.abilities.get(k, {}).get(PASSIVE) == '1']
            kind = 'slb' if slb else 'base' if u is base else 'shift'
            yield '\t'.join([base[UNIT_ID], game.names[base[UNIT_ID]], unit[UNIT_ID], kind, unit[MAX_LEVEL],
                             ','.join(map(str, stats)), ','.join(skills) or '0', *map(move, attacks)])



def supports(game):
    for _, base, group in forms(game):
        if base[BURST] not in game.bursts:
            continue
        used = set()
        for u in group:
            effects = list(support.effects(game, u))
            clears = {use.name for e, _, use in effects if e.kind == '141' and '27' in e.text(1).split('&')}
            for effect, who, use in effects:
                if use.src not in ('ability', 'super', 'burst') or who == 'r':
                    continue
                if use.name in ('Take Your Treasure', 'Night Awakening', 'Arcane Supplementation'):
                    continue
                if any('morale' in need or 'in the party' in need or 'own trust gear' in need for need in use.needs):
                    continue
                for kind, values, length, notes, _ in support.values(game, effect, who):
                    if not any(values) or kind not in ('imbue', 'imperil', 'amp', 'field', 'ifield', 'killer', 'stat', 'weapon', 'lbdmg'):
                        continue
                    if length < 2 and not (length == 1 and kind in ('stat', 'killer') and who in 'ox'):
                        continue
                    if kind == 'amp' and effect.text(1) == '1':
                        continue  # attacks and LBs use the ability half
                    if kind == 'killer':
                        kind = 'kp' if effect.kind == '92' else 'km'
                    if kind == 'field' and notes:
                        kind = 'pm' if notes[0].startswith('physical') else 'mm'
                    flags = who + ('1' if length == 1 else '')
                    if kind == 'imbue' and use.name in clears:
                        flags += 'c'
                    if use.src == 'super' and kind in ('stat', 'lbdmg') and who == 's':
                        continue
                    row = (kind, flags, ','.join(str(int(x)) for x in values))
                    if row not in used:
                        used.add(row)
                        yield '\t'.join((base[UNIT_ID], *row, ' '.join(use.name.split())))


if __name__ == '__main__':
    game = Game(sys.argv[1])
    dest = Path(__file__).resolve().parents[1] / 'agent/src'
    for filename, gen in [('support.tsv', supports), ('bursts.tsv', build)]:
        (dest / filename).write_text('\n'.join(gen(game)) + '\n')
