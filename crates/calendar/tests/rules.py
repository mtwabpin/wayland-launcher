#!/usr/bin/env python3
"""Makes the times that the rules in our tests have to give, with python-dateutil and not with our own code.

nix shell --impure --expr '(import <nixpkgs> {}).python3.withPackages (p: [ p.python-dateutil ])' -c ./rules.py > data/rules.txt
With a number behind it, it makes that many more rules by chance: ./rules.py 20000 > more.txt, then
RULES=more.txt cargo test -p launcher-calendar -- --ignored many_rules

One line each: start|rule|from|to|how many|the first eight and the last one
Rules that take too long are left out, so another computer may leave out others.
About one in a thousand differs from ours, each time where dateutil has something of its own: BYWEEKNO=52 or -53 for days at the turn of a year
(1 January 2022 is in week 52, says date.isocalendar), and BYSETPOS in the week of the start, of which it only sees the days after the start.
"""
import random
import signal
import sys
from datetime import datetime, timedelta
from itertools import islice, takewhile
from dateutil.rrule import rrulestr

# From the examples for RRULE in RFC 5545, and what Google, Outlook, Apple and Nextcloud write.
WRITTEN = """
19970902T090000 FREQ=DAILY;COUNT=10
19970902T090000 FREQ=DAILY;UNTIL=19971224T000000
19970902T090000 FREQ=DAILY;INTERVAL=2
19970902T090000 FREQ=DAILY;INTERVAL=10;COUNT=5
19980101T090000 FREQ=YEARLY;UNTIL=20000131T140000;BYMONTH=1;BYDAY=SU,MO,TU,WE,TH,FR,SA
19980101T090000 FREQ=DAILY;UNTIL=20000131T140000;BYMONTH=1
19970902T090000 FREQ=WEEKLY;COUNT=10
19970902T090000 FREQ=WEEKLY;UNTIL=19971224T000000
19970902T090000 FREQ=WEEKLY;INTERVAL=2;WKST=SU
19970902T090000 FREQ=WEEKLY;UNTIL=19971007T000000;WKST=SU;BYDAY=TU,TH
19970901T090000 FREQ=WEEKLY;INTERVAL=2;UNTIL=19971224T000000;WKST=SU;BYDAY=MO,WE,FR
19970902T090000 FREQ=WEEKLY;INTERVAL=2;COUNT=8;WKST=SU;BYDAY=TU,TH
19970905T090000 FREQ=MONTHLY;COUNT=10;BYDAY=1FR
19970905T090000 FREQ=MONTHLY;UNTIL=19971224T000000;BYDAY=1FR
19970907T090000 FREQ=MONTHLY;INTERVAL=2;COUNT=10;BYDAY=1SU,-1SU
19970922T090000 FREQ=MONTHLY;COUNT=6;BYDAY=-2MO
19970928T090000 FREQ=MONTHLY;BYMONTHDAY=-3
19970902T090000 FREQ=MONTHLY;COUNT=10;BYMONTHDAY=2,15
19970930T090000 FREQ=MONTHLY;COUNT=10;BYMONTHDAY=1,-1
19970910T090000 FREQ=MONTHLY;INTERVAL=18;COUNT=10;BYMONTHDAY=10,11,12,13,14,15
19970902T090000 FREQ=MONTHLY;INTERVAL=2;BYDAY=TU
19970610T090000 FREQ=YEARLY;COUNT=10;BYMONTH=6,7
19970310T090000 FREQ=YEARLY;INTERVAL=2;COUNT=10;BYMONTH=1,2,3
19970101T090000 FREQ=YEARLY;INTERVAL=3;COUNT=10;BYYEARDAY=1,100,200
19970519T090000 FREQ=YEARLY;BYDAY=20MO
19970512T090000 FREQ=YEARLY;BYWEEKNO=20;BYDAY=MO
19970313T090000 FREQ=YEARLY;BYMONTH=3;BYDAY=TH
19970605T090000 FREQ=YEARLY;BYDAY=TH;BYMONTH=6,7,8
19980213T090000 FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13
19970913T090000 FREQ=MONTHLY;BYDAY=SA;BYMONTHDAY=7,8,9,10,11,12,13
19961105T090000 FREQ=YEARLY;INTERVAL=4;BYMONTH=11;BYDAY=TU;BYMONTHDAY=2,3,4,5,6,7,8
19970904T090000 FREQ=MONTHLY;COUNT=3;BYDAY=TU,WE,TH;BYSETPOS=3
19970929T090000 FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-2
19970902T090000 FREQ=HOURLY;INTERVAL=3;UNTIL=19970902T170000
19970902T090000 FREQ=MINUTELY;INTERVAL=15;COUNT=6
19970902T090000 FREQ=MINUTELY;INTERVAL=90;COUNT=4
19970902T090000 FREQ=DAILY;BYHOUR=9,10,11,12,13,14,15,16;BYMINUTE=0,20,40
19970902T090000 FREQ=MINUTELY;INTERVAL=20;BYHOUR=9,10,11,12,13,14,15,16
19970805T090000 FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO
19970805T090000 FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU
20070115T090000 FREQ=MONTHLY;BYMONTHDAY=15,30;COUNT=5
20240229T000000 FREQ=YEARLY
20240131T083000 FREQ=MONTHLY
20240131T083000 FREQ=MONTHLY;INTERVAL=5
20201228T090000 FREQ=YEARLY;BYWEEKNO=53;BYDAY=MO
20201231T090000 FREQ=YEARLY;BYWEEKNO=-1;BYDAY=TH
20200105T090000 FREQ=YEARLY;BYWEEKNO=1,52;BYDAY=SU;WKST=SU
20211231T090000 FREQ=YEARLY;BYYEARDAY=-1
20200101T090000 FREQ=YEARLY;BYYEARDAY=1,60,-306
20210101T090000 FREQ=SECONDLY;INTERVAL=86400
20210101T093030 FREQ=SECONDLY;BYSECOND=30;BYMINUTE=30;BYHOUR=9
20210101T090000 FREQ=HOURLY;BYDAY=MO;BYHOUR=9;INTERVAL=1
20210104T090000 FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR
19700105T090000 FREQ=WEEKLY;BYDAY=MO;INTERVAL=3
20210131T230000 FREQ=MONTHLY;BYDAY=-1SU
20210101T000000 FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYSETPOS=1,-1
20210301T200000 FREQ=MONTHLY;BYDAY=1MO,3MO;BYHOUR=10,15
20210101T200000 FREQ=DAILY;COUNT=5000
""".split("\n")
DAYS = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]


def chance(r):
    """A rule that nobody thought of."""
    every = r.choice(["YEARLY", "MONTHLY", "WEEKLY", "DAILY", "HOURLY", "MINUTELY"])
    some = lambda all, most: ",".join(str(x) for x in r.sample(all, r.randint(1, most)))
    parts = ["FREQ=" + every]
    add = lambda often, name, value: parts.append(f"{name}={value()}") if r.random() < often else None
    add(0.4, "INTERVAL", lambda: r.choice([2, 3, 4, 5, 7, 13]))
    add(0.3, "WKST", lambda: r.choice(["MO", "SU", "SA", "WE"]))
    add(0.25, "BYMONTH", lambda: some(range(1, 13), 4))
    add(0.25, "BYMONTHDAY", lambda: some([*range(1, 32), -1, -2, -5, -31], 5))
    if every in ("YEARLY", "MONTHLY") and r.random() < 0.4:
        parts.append("BYDAY=" + ",".join(r.choice(["1", "2", "3", "5", "-1", "-2"]) + d for d in r.sample(DAYS, r.randint(1, 3))))
    else:
        add(0.4, "BYDAY", lambda: some(DAYS, 4))
    if every == "YEARLY":
        add(0.15, "BYYEARDAY", lambda: some([*range(1, 367), -1, -100, -366], 20))
        # Without a day dateutil takes all seven, and RFC 5545 that of the start.
        if any(p.startswith("BYDAY=") and p[6].isalpha() for p in parts):
            add(0.5, "BYWEEKNO", lambda: some([*range(1, 54), -1, -2, -53], 6))
    add(0.15, "BYHOUR", lambda: some(range(24), 3))
    add(0.1, "BYMINUTE", lambda: some(range(60), 3))
    if len(parts) > 2:
        add(0.25, "BYSETPOS", lambda: some([1, 2, 3, -1, -2, 5], 2))
    if r.random() < 0.3:
        parts.append(f"COUNT={r.randint(1, 60)}")
    elif r.random() < 0.3:
        parts.append("UNTIL=" + (datetime(2020, 1, 1) + timedelta(days=r.randint(0, 3000), hours=r.randint(0, 23))).strftime("%Y%m%dT%H%M%S"))
    start = datetime(2015, 1, 1) + timedelta(days=r.randint(0, 3000), minutes=r.randint(0, 1439))
    return start, ";".join(parts)


def line(start, text, most=3000):
    rule = rrulestr(text, dtstart=start)
    if "FREQ=YEARLY" in text or "FREQ=MONTHLY" in text:
        after, days = start + timedelta(days=400), 3000
    elif "MINUTELY" in text or "HOURLY" in text or "SECONDLY" in text:
        after, days = start + timedelta(days=20), 45
    else:
        after, days = start + timedelta(days=100), 700
    if "COUNT" in text or "UNTIL" in text:
        after, days = start + timedelta(days=1), days + 5000
    before = after + timedelta(days=days)
    # The first event is always one, whether the rule says so or not, and counts as one of COUNT.
    times = []
    count = next((int(p[6:]) for p in text.split(";") if p.startswith("COUNT=")), None)
    if count is not None:
        rule = rrulestr(";".join(p for p in text.split(";") if not p.startswith("COUNT=")), dtstart=start)
        limit = start + timedelta(days=40000)
        times = [t for t in islice(rule.xafter(start, count=count), count - 1) if t < limit] if count > 1 else []
        times = [t for t in times if after <= t < before]
    else:
        times = list(islice(takewhile(lambda t: t < before, rule.xafter(after, inc=True)), most))
        times = [t for t in times if t > start]
    if len(times) >= most:
        raise ValueError("too many")
    show = lambda t: t.strftime("%Y%m%dT%H%M%S")
    some = times[:8] + times[-1:]
    return "|".join([show(start), text, show(after), show(before), str(len(times)), ",".join(map(show, some))])


def too_long(*_):
    raise TimeoutError


def main():
    print("# Made by rules.py with python-dateutil. Don't change it by hand.")
    for written in filter(None, WRITTEN):
        start, text = written.split(" ")
        print(line(datetime.strptime(start, "%Y%m%dT%H%M%S"), text, 20000))
    r = random.Random(5545)
    signal.signal(signal.SIGALRM, too_long)
    left = int(sys.argv[1]) if len(sys.argv) > 1 else 150
    while left:
        # Some never give anything: dateutil says so (ValueError), or looks for it until the year 9999.
        signal.setitimer(signal.ITIMER_REAL, 0.5)
        try:
            made = line(*chance(r))
        except (TimeoutError, ValueError):
            made = None
        signal.setitimer(signal.ITIMER_REAL, 0)
        if made:
            print(made)
            left -= 1


main()
