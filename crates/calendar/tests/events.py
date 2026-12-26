#!/usr/bin/env python3
"""Works out when the events of data/*.ics take place, with the libraries icalendar and recurring-ical-events and not with our own code.

nix shell --impure --expr '(import <nixpkgs> {}).python3.withPackages (p: [ p.recurring-ical-events ])' -c ./events.py
writes data/*.txt. One line each: start|end|title, in seconds since 1970, or as days for whole days.
"""
import pathlib
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo
import icalendar
import recurring_ical_events

HERE = ZoneInfo("Europe/Berlin")
FROM, TO = datetime(2026, 12, 1, tzinfo=HERE), datetime(2028, 1, 1, tzinfo=HERE)


def show(t):
    if not isinstance(t, datetime):
        return t.isoformat()
    # Without a zone it is the clock of the user that counts.
    return str(int((t if t.tzinfo else t.replace(tzinfo=HERE)).timestamp()))


for file in sorted((pathlib.Path(__file__).parent / "data").glob("*.ics")):
    calendar = icalendar.Calendar.from_ical(file.read_bytes())
    lines = []
    for event in recurring_ical_events.of(calendar).between(FROM, TO):
        start, end = event["DTSTART"].dt, event.get("DTEND")
        end = end.dt if end else start + event["DURATION"].dt if "DURATION" in event else start
        if str(event.get("STATUS")) != "CANCELLED":
            lines.append(f"{show(start)}|{show(end)}|{event['SUMMARY']}")
    file.with_suffix(".txt").write_text("\n".join(sorted(lines)) + "\n")
    print(file.name, len(lines))
