#!/usr/bin/env python3
# audits one finished run from its own files
"""Join people, transport requests, trips and outcomes of a finished run, from its files alone.

Usage: audit-demand.py RUN_DIRECTORY [--json OUT] [--strict]

RUN_DIRECTORY is what lco simulate, lco branch or the app's "Engine files" export wrote. Nothing
here calls the engine: every count is rebuilt from scenario.toml, persons.csv and trips.json, and is
then compared with summary.json. --strict also fails if somebody who depends on transport has
neither a request nor another ride (the defect this script was written for).
"""
import argparse, collections, csv, json, pathlib, sys, tomllib

a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
a.add_argument("run", type=pathlib.Path)
a.add_argument("--json", type=pathlib.Path)
a.add_argument("--strict", action="store_true")
o = a.parse_args()
sc = tomllib.loads((o.run / "scenario.toml").read_text())
rows = list(csv.DictReader((o.run / "persons.csv").open()))
trips = json.loads((o.run / "trips.json").read_text())
summary = json.loads((o.run / "summary.json").read_text())
deadline = sc["run"].get("deadline_s", sc["run"]["horizon_s"])
problems = []
def check(ok, message):
    if not ok: problems.append(message)

person = {p["id"]: p for p in sc["person"]}
house = {h["id"]: h for h in sc["household"]}
requests = {r["id"]: r for r in sc.get("request", [])}
vehicle = {v["id"]: v for v in sc.get("vehicle", [])}
crew = {c["id"]: c for c in sc.get("crew", [])}
building = {b["id"]: b for b in sc["building"]}
alias = {n: p["id"] for p in sc.get("provider", []) for n in [p["id"], *p.get("aliases", [])]}
contracts = collections.defaultdict(set)
for c in sc.get("contract", []): contracts[c["facility"]].add(alias[c["provider"]])
at_risk = {i for i, p in person.items() if p.get("present", True) and p.get("kind", "resident") != "background"}

# every person exactly once in the scenario and in the outcome table
seen = collections.Counter(r["person"] for r in rows)
check(all(n == 1 for n in seen.values()), "people listed twice: %s" % [k for k, n in seen.items() if n > 1][:5])
check(set(seen) == at_risk, "people missing from persons.csv: %d, unknown: %d" % (len(at_risk - set(seen)), len(set(seen) - at_risk)))

booked = collections.defaultdict(list)
for r in requests.values():
    for p in r["party"]: booked[p].append(r["id"])
check(all(len(v) == 1 for v in booked.values()), "people in two requests")
check(set(booked) <= at_risk, "requests name people who are not at risk")

# trips have to respect capacity and provider and driver
# and each request gets delivered at most once
delivered, collected, unfinished = {}, {}, set()
busy = collections.defaultdict(list)
for t in trips:
    v = vehicle.get(t["vehicle"])
    if v is None: problems.append("trip of unknown vehicle " + t["vehicle"]); continue
    need = v.get("required_qualification", "")
    check(not need or need in crew[t["crew"]].get("qualifications", []), f"{t['crew']} may not drive {t['vehicle']}")
    aboard = []
    for s in t["stops"]:
        if s["kind"] == "pickup":
            for r in s["requests"]:
                q = requests[r]
                check(q["pickup"] == s["site"], f"{r} collected at the wrong place")
                check(r not in collected, f"{r} collected twice")
                check(s["start_s"] >= q["earliest_s"], f"{r} collected before it was ready")
                check(not contracts[q["pickup"]] or alias[v["provider"]] in contracts[q["pickup"]], f"{r} carried by a provider without a contract")
                collected[r] = s["start_s"]; aboard.append(r)
            who = [person[p].get("assistance", "none") for r in aboard for p in requests[r]["party"]]
            w = who.count("wheelchair")
            check(any(len(who) - w <= l["seats"] and w <= l["wheelchairs"] for l in v["seat_layouts"]), f"{t['vehicle']} over capacity: {len(who)}")
        else:
            for r in s["requests"]:
                check(r in aboard, f"{r} delivered without being aboard")
                check(r not in delivered, f"{r} delivered twice")
                check(s["destination"] in requests[r]["eligible_destinations"], f"{r} delivered to an ineligible place")
                if s["end_s"] <= sc["run"]["horizon_s"]: delivered[r] = s["end_s"]
                else: unfinished.add(r)
                if r in aboard: aboard.remove(r)
    ends = [s["end_s"] for s in t["stops"]]
    busy["vehicle " + t["vehicle"]].append((t["depart_s"], max(ends)))
    busy["driver " + t["crew"]].append((t["depart_s"], max(ends)))
for k, v in busy.items():
    v.sort()
    check(all(b[0] >= a[1] for a, b in zip(v, v[1:])), f"{k} is in two places at once")

# the ledger lists every request no matter what the search did with it
ledger = o.run / "requests.csv"
if ledger.exists():
    rows_r = {r["request"]: r for r in csv.DictReader(ledger.open())}
    check(set(rows_r) == set(requests), "requests.csv does not list every request of the scenario")
    for i, r in rows_r.items():
        check(int(r["people"]) == len(requests[i]["party"]), f"{i}: people differ from the party")
        check((r["status"] == "done") == (i in delivered), f"{i}: ledger says {r['status']}, trips say otherwise")

# people who cannot leave in a car of their own household
def depends(p):
    h = house[person[p]["household"]]
    return h.get("policy", "self_drive") != "self_drive" or h["vehicles"] == 0 or h["drivers"] == 0 or person[p].get("assistance") == "wheelchair"
dependent = {p for p in at_risk if depends(p)}
without = sorted(dependent - set(booked))
if o.strict: check(not without, f"{len(without)} people depend on a ride and no request names them")

out = {r["person"]: r for r in rows}
def on_time(r): return r["accepted_s"] != "" and float(r["accepted_s"]) <= deadline
def tally(group):
    g = [out[p] for p in group if p in out]
    return {"people": len(g), "accepted_by_deadline": sum(map(on_time, g)), "accepted_by_horizon": sum(r["accepted_s"] != "" for r in g)}
for r, t in delivered.items():
    for p in requests[r]["party"]:
        x = out[p]
        check(x["accepted_s"] != "" or x["reason"].startswith("destination"), f"{p} was delivered and is not accepted")
for p, rs in booked.items():
    check(out[p]["accepted_s"] == "" or rs[0] in delivered or house[person[p]["household"]].get("policy") == "self_drive", f"{p} was accepted without a trip")

total = tally(at_risk)
check([total["people"], total["accepted_by_deadline"], total["accepted_by_horizon"]] == [summary["persons"][k] for k in ("total", "accepted_by_deadline", "accepted")], "summary.json disagrees with persons.csv")

# the engine writes its own tables of mutually exclusive outcomes
# older versions may not have them
tables = {}
for column in ("at_deadline", "at_horizon"):
    if rows and column in rows[0]:
        n = collections.Counter(r[column] for r in rows)
        tables[column] = dict(sorted(n.items()))
        check(sum(n.values()) == len(at_risk) and "" not in n, f"{column} does not cover everybody exactly once")
        want = total["accepted_by_deadline" if column == "at_deadline" else "accepted_by_horizon"]
        check(n.get("accepted", 0) == want, f"{column}: accepted {n.get('accepted', 0)} but the times say {want}")
        check(tables[column] == {k: v for k, v in summary["standing"][column].items() if v}, f"summary.json disagrees with {column}")

result = {
    "scenario": sc["run"]["id"], "seed": summary["seed"], "deadline_s": deadline, "horizon_s": sc["run"]["horizon_s"],
    "everyone": total,
    "depend_on_transport": tally(dependent), "in_a_request": tally(booked), "dependent_without_request": tally(without),
    "without_request_examples": without[:5],
    "requests": len(requests), "requests_collected": len(collected), "requests_delivered": len(delivered), "requests_unloading_at_end": len(unfinished), "trips": len(trips),
    "no_ride_available": sum(r["reason"] == "no_ride_available" for r in rows),
    "no_ride_available_without_request": sum(r["reason"] == "no_ride_available" and r["person"] not in booked for r in rows),
    **tables, "problems": problems,
}
print(json.dumps(result, indent=1))
if o.json: o.json.write_text(json.dumps(result, indent=1) + "\n")
sys.exit(1 if problems else 0)
