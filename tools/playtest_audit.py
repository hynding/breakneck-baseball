#!/usr/bin/env python3
"""Rules audit over realism_sim JSONL logs (tests/realism_sim.rs, BB_OUT=...).

Usage: python3 tools/playtest_audit.py /tmp/rs/g_*.jsonl

Every row carries the scoreboard snapshot (inn/top/b/s/o/bases/h/a), so each
banner can be checked against the state at the pitch that produced it. The
checks are the newcomer rule set (walk, strikeout, force, home run, three outs,
who bats when, when the game ends) plus bookkeeping every play must satisfy:
runners before + batter = runners after + runs + outs.
Prints a count per check and up to 5 examples of each failure.
"""
import collections
import glob
import json
import math
import sys

fails = collections.defaultdict(list)
seen = collections.Counter()


def bad(name, row, why):
    fails[name].append(f"g{row['g']} t={row['t']:.1f} inn={row['inn']}{'T' if row['top'] else 'B'} {why}")


def runners(b):
    return b.count("1")


def audit_game(rows):
    pitch = None  # snapshot at the last pitch
    hit = None
    prev_half = None
    last_landed = None
    pitches_in_half = 0
    for i, r in enumerate(rows):
        k = r["k"]
        if k == "game_end":
            inn, top, h, a = r["inn"], r["top"], r["h"], r["a"]
            seen["game_end"] += 1
            if h == a:
                bad("game ends tied", {**r, "t": r["t"]}, f"final {a}-{h}")
            continue
        if r["b"] > 3 or r["s"] > 2 or r["o"] > 2:
            bad("count out of range", r, f"b{r['b']} s{r['s']} o{r['o']}")
        if k == "half":
            if prev_half is not None:
                pi, pt = prev_half
                ok = (pt and r["inn"] == pi and not r["top"]) or (not pt and r["inn"] == pi + 1 and r["top"])
                if not ok:
                    bad("half innings out of order", r, f"after inn {pi} {'top' if pt else 'bottom'}")
            if r["bases"] != "000" or r["o"] != 0 or r["b"] or r["s"]:
                bad("half starts dirty", r, f"bases {r['bases']} o{r['o']}")
            prev_half = (r["inn"], r["top"])
            pitches_in_half = 0
            continue
        if k == "pitch":
            pitch = r
            hit = None
            pitches_in_half += 1
            if r["inn"] >= 9 and not r["top"] and r["h"] > r["a"]:
                bad("home bats while already ahead in the 9th+", r, f"{r['a']}-{r['h']}")
            if r["inn"] > 9 and r["top"] and False:
                pass
            continue
        if k == "hit":
            hit = r
            continue
        if k == "live":
            if r.get("ev") == "landed":
                last_landed = r
            elif r.get("ev") == "thrown" and last_landed is not None:
                dt = r["t"] - last_landed["t"]
                seen["landed->thrown"] += 1
                if dt > 6.0:
                    bad("ball on the ground over 6 s before a throw", r, f"{dt:.1f}s")
                last_landed = None
            elif r.get("ev") in ("caught", "settled"):
                last_landed = None
            continue
        if k != "banner" or pitch is None:
            continue
        t = r["text"]
        fu = r.get("fu", "")
        base = t.split("  +")[0]
        plus = int(t.split("  +")[1]) if "  +" in t else 0
        seen[base] += 1
        p = pitch
        if base == "INTENTIONAL WALK":
            # no pitch is thrown: the state before is the previous pitch-less row
            p = next(x for x in reversed(rows[:i]) if x["k"] == "phase" and x.get("p") == "PrePitch")
        ended_half = fu == "OUT 3"
        outs_after = int(fu.split()[1]) if fu.startswith("OUT ") else (p["o"] if ended_half else r["o"])
        d_outs = outs_after - p["o"]
        bat_away = p["top"]
        runs = (r["a"] - p["a"]) if bat_away else (r["h"] - p["h"])
        if runs != plus and not base.startswith(("PITCHING", "SQUARES", "STOLEN", "CAUGHT", "WILD", "SAFE AT", "BALL", "STRIKE", "SWING", "FOUL")):
            bad("banner +N differs from runs scored", r, f"'{t}' runs {runs}")
        if base == "BALL":
            if r["b"] != p["b"] + 1:
                bad("BALL did not add a ball", r, f"{p['b']}->{r['b']}")
        elif base in ("STRIKE", "SWING & MISS"):
            if r["s"] != p["s"] + 1:
                bad("strike did not add a strike", r, f"{p['s']}->{r['s']}")
        elif base == "FOUL":
            if r["s"] != min(p["s"] + 1, 2):
                bad("FOUL strike count wrong", r, f"{p['s']}->{r['s']}")
        elif base == "STRIKEOUT!":
            if p["s"] != 2 or d_outs != 1:
                bad("STRIKEOUT without 2 strikes or without an out", r, f"s{p['s']} outs+{d_outs}")
        elif base in ("WALK", "INTENTIONAL WALK", "HIT BY PITCH"):
            if base == "WALK" and p["b"] != 3:
                bad("WALK without 3 balls", r, f"b{p['b']}")
            b = p["bases"]
            exp = "1" + (b[1] if b[0] == "0" else "1") + (b[2] if b[:2] != "11" else "1")
            exp_runs = 1 if b == "111" else 0
            if r["bases"] != exp or runs != exp_runs or d_outs:
                bad("walk/HBP moved runners wrongly", r, f"{b}->{r['bases']} runs {runs}")
        elif base == "HOME RUN!":
            if plus != runners(p["bases"]) + 1 or (not ended_half and r["bases"] != "000"):
                bad("HOME RUN run count/bases wrong", r, f"before {p['bases']} +{plus} after {r['bases']}")
        elif base in ("FLY OUT", "GROUND OUT", "POP OUT", "FOUL POP OUT", "SAC FLY", "SAC BUNT"):
            if d_outs != 1:
                bad("out banner without exactly one out", r, f"'{t}' outs+{d_outs}")
            if base == "SAC FLY" and (plus < 1 or p["o"] > 1):
                bad("SAC FLY without a run or with 2 outs", r, f"+{plus} o{p['o']}")
            if base == "FLY OUT" and hit is not None:
                vx, vy, vz = hit["v"]
                ang = math.degrees(math.atan2(vy, math.hypot(vx, vz)))
                if ang < 10:
                    bad("FLY OUT on a ball hit under 10 degrees (a line out)", r, f"{ang:.0f} deg")
            if base == "GROUND OUT" and hit is not None:
                vx, vy, vz = hit["v"]
                ang = math.degrees(math.atan2(vy, math.hypot(vx, vz)))
                if ang > 25:
                    bad("GROUND OUT on a ball hit over 25 degrees", r, f"{ang:.0f} deg")
        elif base == "DOUBLE PLAY!":
            if d_outs != 2:
                bad("DOUBLE PLAY called with only one out made", r, f"o{p['o']} before, bases {p['bases']}")
        elif base == "FIELDER'S CHOICE":
            if d_outs != 1:
                bad("FIELDER'S CHOICE without one out", r, f"outs+{d_outs}")
            if ended_half:
                bad("FIELDER'S CHOICE on the third out (batter never reaches)", r, f"before {p['bases']} o{p['o']}")
            elif r["bases"][0] != "1":
                bad("FIELDER'S CHOICE but batter not on first", r, f"{p['bases']}->{r['bases']}")
            if hit is None:
                bad("FIELDER'S CHOICE with no batted ball", r, f"{p['bases']}->{r['bases']}")
        elif base in ("SINGLE", "DOUBLE", "TRIPLE") or base.startswith(("SINGLE,", "DOUBLE,", "TRIPLE,")):
            if d_outs and not ended_half:
                pass  # a trailing runner thrown out is legal; conservation below covers it
        # conservation: runners before + batter = runners after + runs + outs
        pa_enders = ("WALK", "INTENTIONAL WALK", "HIT BY PITCH", "HOME RUN!", "FLY OUT", "GROUND OUT", "POP OUT",
                     "FOUL POP OUT", "SAC FLY", "SAC BUNT", "DOUBLE PLAY!", "FIELDER'S CHOICE", "SINGLE", "DOUBLE",
                     "TRIPLE", "STRIKEOUT!", "ERROR!", "DOUBLED OFF!", "OUT AT THE PLATE!")
        if not ended_half and (base in pa_enders or base.startswith(("SINGLE,", "DOUBLE,", "TRIPLE,"))):
            lhs = runners(p["bases"]) + 1
            rhs = runners(r["bases"]) + runs + d_outs
            if base == "STRIKEOUT!" :
                lhs = runners(p["bases"]) + 1
            if lhs != rhs:
                bad("runner bookkeeping does not add up", r, f"'{t}' {p['bases']} o{p['o']} -> {r['bases']} o{outs_after} runs {runs}")
        if ended_half and pitches_in_half == 0:
            pass


def main(paths):
    games = collections.defaultdict(list)
    for path in paths:
        for line in open(path):
            d = json.loads(line)
            games[d["g"]].append(d)
    for g in sorted(games):
        audit_game(games[g])
    print(f"games: {len(games)}")
    print("events seen:", dict(seen.most_common()))
    if not fails:
        print("no rule failures")
    for name, items in sorted(fails.items(), key=lambda kv: -len(kv[1])):
        print(f"\n[{len(items)}] {name}")
        for it in items[:5]:
            print("   ", it)
    return 1 if fails else 0


if __name__ == "__main__":
    args = sys.argv[1:] or glob.glob("/tmp/rs/g_*.jsonl")
    sys.exit(main(sorted(args)))
