"""Parser spike: what boon (boon-deadlock 0.19.0) extracts from a Deadlock replay.

Usage:  .venv\\Scripts\\python.exe spike\\probe.py path\\to\\match.dem

Prints one line per event category the observer tool needs, with counts and the
first occurrence stamped as demo tick + match clock. Numbers quoted in SPEC.md
("Parser findings") come from running this on 147312234.dem.
"""
import sys
import time

import boon
import polars as pl
from boon import Demo

SAMPLE_EVERY = 16  # ticks between player-state samples (4 Hz at 64 ticks/s)


def main(path: str) -> None:
    t0 = time.time()
    d = Demo(path, preload=False)
    d.load("kills", "damage", "abilities", "objectives", "mid_boss", "world_ticks")
    hero = boon.hero_names()

    def stamp(tick: int) -> str:
        return f"tick {tick} / {d.tick_to_match_clock(tick)}"

    def row(name: str, count, first_tick=None, note: str = "") -> None:
        first = stamp(first_tick) if first_tick is not None else "-"
        print(f"{name:<26} {str(count):>8}   first: {first:<24} {note}")

    print(f"match {d.match_id}  build {d.build}  {d.tick_rate} ticks/s  "
          f"{d.total_ticks} ticks  clock {d.total_clock_time}  winner team {d.winning_team_num}")
    print(f"game_start_tick {d.game_start_tick}  game_over_tick {d.game_over_tick}\n")

    kills, dmg, ab, ob, mb, world = d.kills, d.damage, d.abilities, d.objectives, d.mid_boss, d.world_ticks

    # Kills and assists. Position is not in the kill message: join pawn state at the kill tick.
    pos = d.snapshots("player_ticks", ticks=kills["tick"].to_list())
    located = kills.join(
        pos.select("tick", pl.col("hero_id").alias("victim_hero_id"), "x", "y"),
        on=["tick", "victim_hero_id"], how="left",
    ).filter(pl.col("x").is_not_null()).height
    unattributed = kills.filter(pl.col("attacker_hero_id") == 0).height
    row("hero kills", kills.height, kills["tick"][0],
        f"{located} located via pawn state; {unattributed} with non-hero attacker entity")
    row("assists", kills["assister_hero_ids"].list.len().sum())

    # Damage: victim_class 1 = hero pawn, 5 = guardian, 29 = walker, 30 = barracks boss,
    # 28 = shrine, 31 = patron, 8 = mid boss (mapping verified against entity classes).
    hero_dmg = dmg.filter((pl.col("victim_class") == 1) & (pl.col("attacker_class") == 1))
    row("damage events (all)", dmg.height, dmg["tick"][0])
    row("  hero -> hero", hero_dmg.height, hero_dmg["tick"][0])
    for label, cls in (("guardian", 5), ("walker", 29), ("barracks", 30), ("shrine", 28), ("patron", 31), ("mid boss", 8)):
        sub = dmg.filter(pl.col("victim_class") == cls)
        row(f"  -> {label}", sub.height, sub["tick"][0] if sub.height else None)

    # Objective deaths from health reaching 0 (boon's table has no guardians).
    dead = ob.filter(pl.col("health") == 0).group_by("entity_id", "entity_serial", "objective_type").agg(pl.col("tick").min())
    for typ, n in sorted(dead.group_by("objective_type").len().rows()):
        row(f"objective destroyed: {typ}", n, dead.filter(pl.col("objective_type") == typ)["tick"].min())

    for ev, n in sorted(mb.group_by("event").len().rows()):
        row(f"mid_boss event: {ev}", n, mb.filter(pl.col("event") == ev)["tick"].min())

    row("rift (koth) captures", d.rift.height, d.rift["capture_tick"].min())
    urn = d.urn
    row("urn returns", urn.filter(pl.col("event") == "returned").height,
        urn.filter(pl.col("event") == "returned")["tick"].min())

    # Abilities: ImportantAbilityUsed is not one row per cast and names are internal ids.
    row("ImportantAbilityUsed", ab.height, ab["tick"][0], f"{ab['ability'].n_unique()} distinct names")
    at = d.ability_ticks.filter(pl.col("slot") == 6).sort("hero_id", "tick")
    ult = at.filter(
        (pl.col("cooldown_end") > pl.col("cooldown_end").shift(1).over("hero_id") + 1.0)
        & (pl.col("cooldown_end") > pl.col("cooldown_start"))
    )
    row("ult cooldown restarts", ult.height, ult["tick"].min(), "derived from ability slot 6; needs dedupe + viewer check")

    # Pauses.
    edges = world.with_columns(pl.col("is_paused").cast(pl.Int8).diff().alias("d")).filter(pl.col("d") == 1)
    row("pauses", edges.height, edges["tick"][0] if edges.height else None,
        f"{world['is_paused'].sum()} paused ticks")

    # Positions and net worth, sampled.
    ps = d.snapshots("player_ticks", every=SAMPLE_EVERY)
    row(f"player samples (/{SAMPLE_EVERY} ticks)", ps.height, ps["tick"][0], f"{ps['hero_id'].n_unique()} heroes, x/y/z + health + net worth")
    teams = d.players.select("hero_id", "team_num")
    nw = (
        ps.join(teams, on="hero_id").group_by("tick", "team_num")
        .agg(pl.col("gold_net_worth").sum(), pl.len().alias("n")).filter(pl.col("n") == 6)
        .pivot(on="team_num", index="tick", values="gold_net_worth").sort("tick").drop_nulls()
    )
    window = 30 * d.tick_rate // SAMPLE_EVERY
    nw = nw.with_columns((pl.col("2") - pl.col("3")).alias("lead"))
    nw = nw.with_columns((pl.col("lead") - pl.col("lead").shift(window)).alias("swing")).drop_nulls()
    peak = nw.sort(pl.col("swing").abs(), descending=True).row(0, named=True)
    row("largest 30s net worth swing", peak["swing"], peak["tick"], "team 2 minus team 3")

    fights = d.teamfights()
    row("teamfights (boon default)", fights.height, fights["start_tick"][0],
        f"{fights.filter(pl.col('kills') > 0).height} with kills, covering {fights['kills'].sum()}/{kills.height} kills")

    print("\nroster:", ", ".join(f"{hero.get(h, h)} (team {t})" for h, t in d.players.select("hero_id", "team_num").rows()))
    print(f"done in {time.time() - t0:.1f}s")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else "147312234.dem")
