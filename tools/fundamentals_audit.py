#!/usr/bin/env python3
"""Fundamentals audit: how the players MOVE, counted from movement snapshots.

Input: JSONL from `BB_SNAPS=1 cargo test --test realism_sim -- --ignored`
(ten snapshots a second of every fielder, runner and the ball).

    python3 tools/fundamentals_audit.py /tmp/fs/g_*.jsonl

The rules audit (`playtest_audit.py`) asks "was the call legal". This asks
what a coach asks: did all nine move, was the bag covered, was the throw
backed up, was there a cutoff man, did the runner lead, tag, and slide only
when there was a play on him. Classic Stadium only (the bag coordinates
below are its diamond).
"""
import json
import math
import sys
from collections import Counter, defaultdict

H = 19.4  # half diagonal of the diamond, metres
BAGS = {0: (-H, H), 1: (0.0, 2 * H), 2: (H, H), 3: (0.0, 0.0)}
BAG_NAME = {0: "1st", 1: "2nd", 2: "3rd", 3: "home"}
POS = ["C", "1B", "2B", "SS", "3B", "LF", "CF", "RF", "P"]


def d(a, b):
    return math.hypot(a[0] - b[0], a[1] - b[1])


def nearest_bag(p):
    return min(BAGS, key=lambda b: d(p, BAGS[b]))


def load(paths):
    games = defaultdict(list)
    for path in paths:
        for line in open(path):
            try:
                r = json.loads(line)
            except ValueError:
                continue
            games[r.get("g", 0)].append(r)
    return games


def plays(rows):
    """Yields one dict per ball in play: its rows from the wind-up before
    contact to the next PrePitch."""
    start = None
    cur = None
    for i, r in enumerate(rows):
        if r["k"] == "phase" and r["p"] == "WindUp":
            start = i
        if r["k"] == "bip" and start is not None:
            cur = {"bip": r, "rows": rows[start:i]}
        if cur is not None:
            cur["rows"].append(r)
            if r["k"] == "phase" and r["p"] == "PrePitch":
                yield cur
                cur = None
                start = None


def pct(n, total):
    return f"{n}/{total} ({100 * n / total:.0f}%)" if total else "0/0"


def main(paths):
    games = load(paths)
    out = []
    n_plays = 0
    moved = Counter()
    seen = Counter()
    statues = []  # fielders standing still per play
    cover = defaultdict(lambda: [0, 0])  # bag -> [covered, needed]
    cover_who = defaultdict(Counter)
    backup = defaultdict(lambda: [0, 0])  # bag -> [backed up, throws]
    cutoff = [0, 0]
    on_way = Counter()
    tag_by_base = defaultdict(Counter)
    relay_throws = 0
    leads = defaultdict(list)  # base -> lead metres at release
    secondary = defaultdict(list)
    slides = Counter()  # (bag, contested?) -> n
    no_slide_close = Counter()
    fly_tag = Counter()
    kinds = Counter()
    examples = defaultdict(list)

    for g, rows in sorted(games.items()):
        # Leads on every pitch, not only balls in play.
        last_windup_snap = None
        for r in rows:
            if r["k"] == "snap" and r["p"] == "WindUp":
                last_windup_snap = r
            if r["k"] == "pitch" and last_windup_snap is not None:
                for base, x, z, _clip in last_windup_snap["r"]:
                    if base in (0, 1, 2):
                        leads[base].append(d((x, z), BAGS[base]))
                last_windup_snap = None

        for play in plays(rows):
            bip = play["bip"]
            snaps = [r for r in play["rows"] if r["k"] == "snap"]
            live = [r for r in play["rows"] if r["k"] == "live"]
            t0 = bip["t"]
            after = [s for s in snaps if s["t"] >= t0]
            if len(after) < 5:
                continue
            n_plays += 1
            kinds[bip["kind"]] += 1
            first = after[0]
            where = f"g{g} t={t0:.0f} inn {bip['inn']}{'T' if bip['top'] else 'B'} {bip['bases']} {bip['kind']}"

            # 1. Did all of them move?
            still = 0
            for i, f0 in enumerate(first["f"]):
                far = max(d(s["f"][i][:2], f0[:2]) for s in after if i < len(s["f"]))
                seen[i] += 1
                if far >= 2.0:
                    moved[i] += 1
                else:
                    still += 1
            statues.append(still)

            # Secondary lead: runner's distance off his bag at contact.
            for base, x, z, _clip in first["r"]:
                if base in (0, 1, 2):
                    secondary[base].append(d((x, z), BAGS[base]))

            # 2. Coverage: every bag a runner or the batter can go to.
            occupied = [i for i, c in enumerate(bip["bases"]) if c == "1"]
            need = {0} | {b + 1 for b in occupied}
            caught = next((l for l in live if l["ev"] == "caught"), None)
            if caught is None or True:
                for bag in need:
                    best = (99.0, None, None)
                    for s in after:
                        for i, f in enumerate(s["f"]):
                            dist = d(f[:2], BAGS[bag])
                            if dist < best[0]:
                                best = (dist, i, s["t"] - t0)
                    cover[bag][1] += 1
                    if best[0] <= 1.5:
                        cover[bag][0] += 1
                        cover_who[bag][POS[best[1]] if best[1] < len(POS) else str(best[1])] += 1
                    elif len(examples[f"uncovered {BAG_NAME[bag]}"]) < 4:
                        examples[f"uncovered {BAG_NAME[bag]}"].append(f"{where}: nearest fielder {best[0]:.1f} m")

            # 3 and 4. Each throw: backed up? cut off?
            for l in live:
                if l["ev"] != "thrown":
                    continue
                src = (l["pos"][0], l["pos"][2])
                bag = l["base"] if l["base"] in BAGS else 3
                dst = BAGS[bag]
                length = d(src, dst)
                if length < 1.0:
                    continue
                ux, uz = (dst[0] - src[0]) / length, (dst[1] - src[1]) / length
                arrive = l["t"] + min(max(l.get("race", 1.0), 0.3), 4.0)
                snap = min(after, key=lambda s: abs(s["t"] - arrive))
                backed = False
                coming = False
                cut = False
                at_throw = min(after, key=lambda s: abs(s["t"] - l["t"]))
                spot = (dst[0] + ux * 9.0, dst[1] + uz * 9.0)
                for i, f in enumerate(snap["f"]):
                    along = (f[0] - src[0]) * ux + (f[1] - src[1]) * uz
                    side = abs((f[0] - src[0]) * uz - (f[1] - src[1]) * ux)
                    if along > length + 3.0 and along < length + 25.0 and side < 8.0:
                        backed = True
                    # On his way: closing on the spot behind the bag, and
                    # not the man taking the throw.
                    if i < len(at_throw["f"]):
                        was = d(at_throw["f"][i][:2], spot)
                        now = d(f[:2], spot)
                        if was - now > 2.0 and now < 25.0 and d(f[:2], dst) > 3.0:
                            coming = True
                    if 0.25 * length < along < 0.8 * length and side < 6.0 and i in (1, 2, 3, 4):
                        cut = True
                on_way[bag] += (coming or backed)
                backup[bag][1] += 1
                backup[bag][0] += backed
                if not backed and len(examples[f"no backup at {BAG_NAME[bag]}"]) < 3:
                    examples[f"no backup at {BAG_NAME[bag]}"].append(where)
                if length > 45.0:
                    relay_throws += 1
                    cutoff[1] += 1
                    cutoff[0] += cut

            # 6. Slides: who slid, where, and was there a play on him?
            throws_to = defaultdict(list)
            for l in live:
                if l["ev"] == "thrown":
                    throws_to[l["base"] if l["base"] in BAGS else 3].append(l["t"])
            sliding = set()
            arrived_running = defaultdict(bool)
            for s in after:
                # Only this play: a steal on a later pitch is not this slide.
                if s["p"] not in ("InPlay", "Result"):
                    break
                for idx, (base, x, z, clip) in enumerate(s["r"]):
                    if clip == "Slide":
                        bag = nearest_bag((x, z))
                        tag = (bag, idx)
                        if tag in sliding:
                            continue
                        sliding.add(tag)
                        contested = any(-0.5 <= s["t"] - t <= 9.0 for t in throws_to[bag])
                        slides[(BAG_NAME[bag], "play on him" if contested else "no throw")] += 1
                        if not contested and len(examples[f"slide, no throw, {BAG_NAME[bag]}"]) < 3:
                            examples[f"slide, no throw, {BAG_NAME[bag]}"].append(where)
            for bag, ts in throws_to.items():
                if not any(b == bag for b, _ in sliding):
                    no_slide_close[BAG_NAME[bag]] += 1

            # 7. Caught fly with a runner on: where was he at the catch?
            if caught is not None and occupied:
                snap = min(after, key=lambda s: abs(s["t"] - caught["t"]))
                for base, x, z, _clip in snap["r"]:
                    if base in (0, 1, 2):
                        off = d((x, z), BAGS[base])
                        where_off = "on the bag" if off < 1.5 else "under 6 m off" if off < 6 else "6 m or more off"
                        fly_tag[where_off] += 1
                        if bip["o"] < 2:
                            tag_by_base[base][where_off] += 1

    out.append(f"{len(games)} games, {n_plays} balls in play: {dict(kinds)}")
    out.append("\n1. Fielders who moved 2 m or more during a ball in play")
    for i in sorted(seen):
        name = POS[i] if i < len(POS) else f"#{i}"
        out.append(f"   {name:3} {pct(moved[i], seen[i])}")
    if statues:
        out.append(f"   fielders standing still per play: mean {sum(statues) / len(statues):.1f}, "
                   f"plays where 4 or more stood still: {pct(sum(1 for s in statues if s >= 4), len(statues))}")
    out.append("\n2. Bags a runner or the batter could go to: a fielder got within 1.5 m")
    for bag in sorted(cover):
        c, n = cover[bag]
        out.append(f"   {BAG_NAME[bag]:4} {pct(c, n)}  by {dict(cover_who[bag].most_common(4))}")
    out.append("\n3. Throws with a fielder backing up behind the bag")
    for bag in sorted(backup):
        c, n = backup[bag]
        out.append(f"   {BAG_NAME[bag]:4} in place {pct(c, n)}, in place or on his way {pct(on_way[bag], n)}")
    out.append(f"\n4. Throws of 45 m or more with an infielder lined up as the cutoff: {pct(cutoff[0], cutoff[1])}")
    out.append("\n5. Leads (metres off the bag)")
    for base in sorted(leads):
        v = sorted(leads[base])
        s2 = sorted(secondary[base]) or [0.0]
        out.append(f"   {BAG_NAME[base]:4} at release: median {v[len(v) // 2]:.1f}, max {v[-1]:.1f} (n={len(v)});"
                   f" at contact: median {s2[len(s2) // 2]:.1f}")
    out.append("\n6. Slides")
    for (bag, why), n in sorted(slides.items()):
        out.append(f"   into {bag:4} {why}: {n}")
    out.append(f"   throws to a bag where nobody slid: {dict(no_slide_close)}")
    out.append(f"\n7. Runner at the moment a fly was caught: {dict(fly_tag)}")
    out.append("   under two outs, by the base he started on:")
    for base in sorted(tag_by_base):
        out.append(f"      {BAG_NAME[base]:4} {dict(tag_by_base[base])}")
    out.append("\nExamples")
    for k, v in examples.items():
        for e in v:
            out.append(f"   {k}: {e}")
    print("\n".join(out))


if __name__ == "__main__":
    main(sys.argv[1:])
