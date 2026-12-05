"""Python's outputs for examples/datetime.pat's cases: tests/datetime_expected.txt.

    python3 tools/datetime_refs.py > tests/datetime_expected.txt

One line per case, `key value`, in the example's order; a bool is
written in pat's spelling (`true` / `false`), an error as `error: <message>`.
The local time zone does not enter: every case is naive arithmetic or at
an explicit offset.
"""

from datetime import date, datetime, time, timedelta, timezone


def tz(o):
    """A fixed offset in seconds as a tzinfo (None stays None)."""
    return None if o is None else timezone(timedelta(seconds=o))


def out(key, v):
    """Print a case."""
    if isinstance(v, bool):
        v = "true" if v else "false"
    print(key, v)


def err(key, f):
    """Print a case that may raise ValueError."""
    try:
        v = f()
    except ValueError as e:
        print(key, "error: " + str(e))
        return
    out(key, v)


td = timedelta
# TimeDelta
out("td.neg1s", td(seconds=-1))
out("td.mix", td(days=2, hours=3, microseconds=5))
out("td.neg_us", td(microseconds=-1))
out("td.neg_mix", td(days=-3, hours=-5, minutes=-7))
out("td.weeks", td(weeks=3, milliseconds=1500))
out("td.zero", td())
out("td.one_day", td(days=1))
out("td.big", td(days=999999999, hours=23, minutes=59, seconds=59, microseconds=999999))
n = td(days=-3, hours=-5, minutes=-7)
out("td.fields", f"{n.days} {n.seconds} {n.microseconds}")
out("td.total1", td(seconds=-1).total_seconds())
out("td.total2", td(days=2, hours=3, microseconds=5).total_seconds())
out("td.total3", td(days=-3, hours=-5, minutes=-7).total_seconds())
out("td.add", td(hours=20) + td(hours=5, microseconds=999999) + td(microseconds=1))
out("td.sub", td(hours=1) - td(hours=2, seconds=30))
out("td.neg", -td(days=1, seconds=1))
out("td.mul", td(hours=7, minutes=13) * 5)
out("td.mul_neg", td(hours=7, minutes=13) * -3)
out("td.lt", td(seconds=-1) < td())
out("td.eq", td(hours=24) == td(days=1))
out("td.ge", td(minutes=59) >= td(hours=1))
out("td.repr", repr(td(seconds=-1)))
out("td.repr0", repr(td()))
out("td.abs", abs(td(days=-3, hours=-5, minutes=-7)))
out("td.from_s1", td(seconds=1.5))
out("td.from_s2", td(seconds=-2.25))
out("td.from_s3", td(seconds=0.0000005))
out("td.from_s4", td(seconds=0.0000015))
out("td.from_s5", td(seconds=86399.9999999))

# Date
out("date.leap1", date(2024, 2, 28) + td(days=1))
out("date.leap2", date(2024, 2, 28) + td(days=2))
out("date.noleap", date(2023, 2, 28) + td(days=1))
out("date.1900", date(1900, 2, 28) + td(days=1))
out("date.2000", date(2000, 2, 28) + td(days=1))
out("date.newyear", date(2023, 12, 31) + td(days=1))
out("date.back", date(2024, 1, 1) - td(days=1))
out("date.back_month", date(2024, 3, 1) - td(days=1))
out("date.hours", date(2024, 1, 31) + td(hours=25))
out("date.neg_hours", date(2024, 1, 31) + td(hours=-1))
out("date.diff", date(2024, 3, 1) - date(2023, 3, 1))
out("date.diff_neg", date(2023, 3, 1) - date(2024, 3, 1))
out("date.ord1", date(1, 1, 1).toordinal())
out("date.ord_max", date(9999, 12, 31).toordinal())
out("date.ord_now", date(2026, 11, 18).toordinal())
out("date.from_ord", date.fromordinal(738000))
out("date.from_ord_max", date.fromordinal(3652059))
err("date.from_ord_bad", lambda: date.fromordinal(0))
for d in [date(2021, 1, 3), date(2024, 12, 30), date(2026, 11, 18), date(2020, 12, 31), date(1, 1, 1)]:
    k = d.isoformat()
    out("date.wd." + k, f"{d.weekday()} {d.isoweekday()} {tuple(d.isocalendar())}")
out("date.small_year", date(5, 1, 9))
out("date.lt", date(2024, 2, 29) < date(2024, 3, 1))
out("date.eq", date(2024, 2, 29) == date(2024, 2, 29))
err("date.make_feb29", lambda: date(2023, 2, 29))
err("date.make_year0", lambda: date(0, 1, 1))
err("date.make_m13", lambda: date(2023, 13, 1))
err("date.replace", lambda: date(2024, 1, 31).replace(month=2))
out("date.replace_ok", date(2024, 1, 31).replace(day=1))
out("date.isocal", date.fromisocalendar(2020, 53, 7))
err("date.isocal_bad", lambda: date.fromisocalendar(2021, 53, 1))
for s in ["2019-12-04", "20191204", "2021-W01-1", "2021W011", "2021-W52", "2023-02-30", "2023-13-01",
          "2023-01", "2023-1-02", "0000-01-01", "2023-01-0x", "2023/01/02", "2023-0102"]:
    err("date.iso." + s, lambda: date.fromisoformat(s))

# Time
out("time.plain", time(15, 30))
out("time.us", time(15, 30, 0, 250))
out("time.off", time(15, 30, 0, 250, tz(3600)))
out("time.off_neg", time(9, 5, 7, tzinfo=tz(-19800)))
out("time.off_sec", time(9, 5, 7, tzinfo=tz(30)))
out("time.utc", time(23, 59, 59, 999999, tz(0)))
for spec in ["auto", "hours", "minutes", "seconds", "milliseconds", "microseconds"]:
    out("time.spec." + spec, time(7, 8, 9, 123456).isoformat(timespec=spec))
out("time.eq_off", time(12, 0, tzinfo=tz(3600)) == time(11, 0, tzinfo=tz(0)))
out("time.lt_off", time(12, 0, tzinfo=tz(7200)) < time(11, 0, tzinfo=tz(0)))
out("time.eq_naive_aware", time(12, 0) == time(12, 0, tzinfo=tz(0)))
err("time.make_bad", lambda: time(1, 60))
err("time.make_us", lambda: time(1, 0, 0, 1000000))
for s in ["24:00", "24:00:01", "12:00+24:00", "12", "1230", "12:30:15,5", "T12:00Z", "12:00Z", "12:00-00:00",
          "12:00:00.1234567", "12:00+0130", "12:60", "04:23:01.000384", "04:23:01+04:00", "T042301", "1:00",
          "12:00:00.", "12:3", "12:30:", "12:00+1", "12:00Z+01:00", "25:00"]:
    err("time.iso." + s, lambda: time.fromisoformat(s))

# DateTime
a = datetime(2018, 12, 22, 14, tzinfo=tz(0))
out("dt.iso", a.isoformat())
out("dt.str", a)
out("dt.naive_us", datetime(2024, 2, 29, 23, 59, 59, 5))
out("dt.sep", datetime(2024, 2, 29, 8, 1).isoformat(sep="_", timespec="minutes"))
out("dt.end_year", datetime(2023, 12, 31, 23, 59, 59, 999999) + td(microseconds=1))
out("dt.leap", datetime(2024, 2, 28, 12) + td(days=1, hours=12))
out("dt.leap_back", datetime(2024, 3, 1, 0, 30) - td(hours=1))
out("dt.2100", datetime(2100, 2, 28, 6) + td(days=1))
out("dt.big_add", datetime(2000, 1, 1) + td(days=10000, seconds=12345, microseconds=678))
out("dt.neg_add", datetime(2000, 1, 1) + td(days=-1, microseconds=-1))
out("dt.keep_off", datetime(2024, 12, 31, 23, tzinfo=tz(-18000)) + td(hours=2))
b = datetime(2018, 12, 22, 16, 30, tzinfo=tz(7200))
out("dt.sub_off", b - a)
out("dt.sub_off_neg", datetime(2020, 6, 1, 9, tzinfo=tz(-18000)) - datetime(2020, 6, 1, 9, tzinfo=tz(32400)))
out("dt.sub_naive", datetime(2020, 1, 1) - datetime(2020, 1, 2, 0, 0, 1))
out("dt.sub_us", datetime(2020, 1, 1, 0, 0, 0, 1) - datetime(2019, 12, 31, 23, 59, 59, 999999))
out("dt.eq_off", datetime(2018, 12, 22, 16, tzinfo=tz(7200)) == a)
out("dt.lt_off", datetime(2018, 12, 22, 15, tzinfo=tz(7200)) < a)
out("dt.gt_off", datetime(2018, 12, 22, 13, tzinfo=tz(-3600)) > a)
out("dt.eq_naive_aware", datetime(2018, 12, 22, 14) == a)
out("dt.lt_naive", datetime(2018, 12, 22, 14) < datetime(2018, 12, 22, 14, 0, 0, 1))
out("dt.ts", a.timestamp())
out("dt.ts_us", datetime(2023, 11, 14, 22, 13, 20, 123456, tz(0)).timestamp())
out("dt.ts_old", datetime(1900, 1, 1, tzinfo=tz(3600)).timestamp())
for ts in [0.0, -1.5, 0.0000005, 0.0000015, 1e9, 1700000000.123456, -86400.25, 1544493600.999999]:
    out(f"dt.fromts.{ts}", datetime.fromtimestamp(ts, tz(0)))
out("dt.fromts_off", datetime.fromtimestamp(1544493600, tz(19800)))
out("dt.astz", a.astimezone(tz(-28800)))
out("dt.astz2", datetime(2024, 1, 1, 1, tzinfo=tz(3600)).astimezone(tz(0)))
out("dt.date", a.date())
out("dt.time", a.time())
out("dt.timetz", a.timetz())
out("dt.combine", datetime.combine(date(2024, 2, 29), time(1, 2, 3, 4, tz(3600))))
out("dt.replace", a.replace(year=2020, minute=45))
err("dt.replace_bad", lambda: datetime(2024, 2, 29).replace(year=2023))
out("dt.naive", a.replace(tzinfo=None))
out("dt.weekday", f"{a.weekday()} {a.isoweekday()}")
err("dt.make_bad", lambda: datetime(2023, 1, 1, 25))
err("dt.make_off", lambda: datetime(2023, 1, 1, tzinfo=timezone(td(hours=24))))
for s in ["2018-12-22T14:00:00+00:00", "2023-02-30T00:00", "2023-12-31T24:00", "2023-02-29T24:00", "2023-01-01 12:00",
          "2023-01-01T12:00+25:00", "2023-01-01x12", "2023-01-01T", "2023-01-01", "2023-01-01T12:00:00.000001-05:30",
          "20230101T1200Z", "2023-W52-7T23:59", "2023-01-01T12:00:00+01:00:30", "2011-11-04T00:05:23.283",
          "2011-W01-2T00:05:23.283", "2011-11-04T00:05:23Z", "20111104T000523", "2011-11", "2011-11-04T24:00:00.1",
          "9999-12-31T24:00", "2011-11-04T12:30:45.123+05:00", "2011-11-04 12:30:45,5", "2011-11-04T1230"]:
    err("dt.iso." + s, lambda: datetime.fromisoformat(s).isoformat())
