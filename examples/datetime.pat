"""std.datetime: Python's dates, times and durations.

One line per case, `key value`, the same as Python's (tests/
datetime_expected.txt, made by tools/datetime_refs.py; the test
datetime_matches_python compares every mode with it): durations' text
forms, calendar arithmetic across month, year and leap boundaries, ISO
8601 parsing (and Python's error messages), aware arithmetic across
offsets, timestamps.
"""

from std.datetime import (
    TimeDelta,
    Date,
    Time,
    DateTime,
    make_timedelta,
    timedelta_from_seconds,
    make_date,
    make_time,
    make_datetime,
    date_fromisoformat,
    time_fromisoformat,
    datetime_fromisoformat,
    date_fromordinal,
    date_fromisocalendar,
    date_today,
    datetime_now,
    datetime_fromtimestamp,
    datetime_combine,
)

def td(
    days: int = 0,
    seconds: int = 0,
    microseconds: int = 0,
    milliseconds: int = 0,
    minutes: int = 0,
    hours: int = 0,
    weeks: int = 0,
) -> TimeDelta:
    """A duration, as Python's timedelta(...) (make_timedelta).

    days: days.
    seconds: seconds.
    microseconds: microseconds.
    milliseconds: milliseconds.
    minutes: minutes.
    hours: hours.
    weeks: weeks.
    returns: the duration.
    """
    return make_timedelta(days, seconds, microseconds, milliseconds, minutes, hours, weeks)

def iso_date(key: str, s: str):
    """Print a date's parse, or its error.

    key: the case's key.
    s: the text.
    """
    try:
        print(key, date_fromisoformat(s))
    except ValueError as e:
        print(key, "error: " + e.message())

def iso_time(key: str, s: str):
    """Print a time's parse, or its error.

    key: the case's key.
    s: the text.
    """
    try:
        print(key, time_fromisoformat(s))
    except ValueError as e:
        print(key, "error: " + e.message())

def iso_datetime(key: str, s: str):
    """Print a datetime's parse as its isoformat, or its error.

    key: the case's key.
    s: the text.
    """
    try:
        print(key, datetime_fromisoformat(s).isoformat())
    except ValueError as e:
        print(key, "error: " + e.message())

def durations():
    """TimeDelta: normalization, text forms, arithmetic, comparisons."""
    print("td.neg1s", td(seconds = -1))
    print("td.mix", td(days = 2, hours = 3, microseconds = 5))
    print("td.neg_us", td(microseconds = -1))
    print("td.neg_mix", td(days = -3, hours = -5, minutes = -7))
    print("td.weeks", td(weeks = 3, milliseconds = 1500))
    print("td.zero", td())
    print("td.one_day", td(days = 1))
    print(
        "td.big",
        td(days = 999999999, hours = 23, minutes = 59, seconds = 59, microseconds = 999999),
    )
    var n = td(days = -3, hours = -5, minutes = -7)
    print(f"td.fields {n.days} {n.seconds} {n.microseconds}")
    print("td.total1", td(seconds = -1).total_seconds())
    print("td.total2", td(days = 2, hours = 3, microseconds = 5).total_seconds())
    print("td.total3", n.total_seconds())
    print("td.add", td(hours = 20) + td(hours = 5, microseconds = 999999) + td(microseconds = 1))
    print("td.sub", td(hours = 1) - td(hours = 2, seconds = 30))
    print("td.neg", -td(days = 1, seconds = 1))
    print("td.mul", td(hours = 7, minutes = 13) * 5)
    print("td.mul_neg", td(hours = 7, minutes = 13) * -3)
    print("td.lt", td(seconds = -1) < td())
    print("td.eq", td(hours = 24) == td(days = 1))
    print("td.ge", td(minutes = 59) >= td(hours = 1))
    print("td.repr", td(seconds = -1).repr())
    print("td.repr0", td().repr())
    print("td.abs", n.abs())
    print("td.from_s1", timedelta_from_seconds(1.5))
    print("td.from_s2", timedelta_from_seconds(-2.25))
    print("td.from_s3", timedelta_from_seconds(0.0000005))
    print("td.from_s4", timedelta_from_seconds(0.0000015))
    print("td.from_s5", timedelta_from_seconds(86399.9999999))

def dates() throws ValueError:
    """Date: calendar arithmetic, ordinals, weekdays, ISO parsing.

    throws ValueError: a case's date is invalid (none is: errors print).
    """
    print("date.leap1", Date(2024, 2, 28) + td(days = 1))
    print("date.leap2", Date(2024, 2, 28) + td(days = 2))
    print("date.noleap", Date(2023, 2, 28) + td(days = 1))
    print("date.1900", Date(1900, 2, 28) + td(days = 1))
    print("date.2000", Date(2000, 2, 28) + td(days = 1))
    print("date.newyear", Date(2023, 12, 31) + td(days = 1))
    print("date.back", Date(2024, 1, 1).minus(td(days = 1)))
    print("date.back_month", Date(2024, 3, 1) + (-td(days = 1)))
    print("date.hours", Date(2024, 1, 31) + td(hours = 25))
    print("date.neg_hours", Date(2024, 1, 31) + td(hours = -1))
    print("date.diff", Date(2024, 3, 1) - Date(2023, 3, 1))
    print("date.diff_neg", Date(2023, 3, 1) - Date(2024, 3, 1))
    print("date.ord1", Date(1, 1, 1).toordinal())
    print("date.ord_max", Date(9999, 12, 31).toordinal())
    print("date.ord_now", Date(2026, 11, 18).toordinal())
    print("date.from_ord", date_fromordinal(738000))
    print("date.from_ord_max", date_fromordinal(3652059))
    try:
        print("date.from_ord_bad", date_fromordinal(0))
    except ValueError as e:
        print("date.from_ord_bad", "error: " + e.message())
    for d in [
        Date(2021, 1, 3),
        Date(2024, 12, 30),
        Date(2026, 11, 18),
        Date(2020, 12, 31),
        Date(1, 1, 1),
    ]:
        print("date.wd." + d.isoformat(), f"{d.weekday()} {d.isoweekday()} {d.isocalendar()}")
    print("date.small_year", Date(5, 1, 9))
    print("date.lt", Date(2024, 2, 29) < Date(2024, 3, 1))
    print("date.eq", Date(2024, 2, 29) == Date(2024, 2, 29))
    try:
        print("date.make_feb29", make_date(2023, 2, 29))
    except ValueError as e:
        print("date.make_feb29", "error: " + e.message())
    try:
        print("date.make_year0", make_date(0, 1, 1))
    except ValueError as e:
        print("date.make_year0", "error: " + e.message())
    try:
        print("date.make_m13", make_date(2023, 13, 1))
    except ValueError as e:
        print("date.make_m13", "error: " + e.message())
    try:
        print("date.replace", Date(2024, 1, 31).replace(month = 2))
    except ValueError as e:
        print("date.replace", "error: " + e.message())
    print("date.replace_ok", Date(2024, 1, 31).replace(day = 1))
    print("date.isocal", date_fromisocalendar(2020, 53, 7))
    try:
        print("date.isocal_bad", date_fromisocalendar(2021, 53, 1))
    except ValueError as e:
        print("date.isocal_bad", "error: " + e.message())
    for s in [
        "2019-12-04",
        "20191204",
        "2021-W01-1",
        "2021W011",
        "2021-W52",
        "2023-02-30",
        "2023-13-01",
        "2023-01",
        "2023-1-02",
        "0000-01-01",
        "2023-01-0x",
        "2023/01/02",
        "2023-0102",
    ]:
        iso_date("date.iso." + s, s)

def times():
    """Time: text forms, offsets, comparisons, ISO parsing."""
    print("time.plain", Time(15, 30))
    print("time.us", Time(15, 30, 0, 250))
    print("time.off", Time(15, 30, 0, 250, Some(3600)))
    print("time.off_neg", Time(9, 5, 7, offset = Some(-19800)))
    print("time.off_sec", Time(9, 5, 7, offset = Some(30)))
    print("time.utc", Time(23, 59, 59, 999999, Some(0)))
    for spec in ["auto", "hours", "minutes", "seconds", "milliseconds", "microseconds"]:
        print("time.spec." + spec, Time(7, 8, 9, 123456).isoformat(spec))
    print("time.eq_off", Time(12, 0, offset = Some(3600)) == Time(11, 0, offset = Some(0)))
    print("time.lt_off", Time(12, 0, offset = Some(7200)) < Time(11, 0, offset = Some(0)))
    print("time.eq_naive_aware", Time(12, 0) == Time(12, 0, offset = Some(0)))
    try:
        print("time.make_bad", make_time(1, 60))
    except ValueError as e:
        print("time.make_bad", "error: " + e.message())
    try:
        print("time.make_us", make_time(1, 0, 0, 1000000))
    except ValueError as e:
        print("time.make_us", "error: " + e.message())
    for s in [
        "24:00",
        "24:00:01",
        "12:00+24:00",
        "12",
        "1230",
        "12:30:15,5",
        "T12:00Z",
        "12:00Z",
        "12:00-00:00",
        "12:00:00.1234567",
        "12:00+0130",
        "12:60",
        "04:23:01.000384",
        "04:23:01+04:00",
        "T042301",
        "1:00",
        "12:00:00.",
        "12:3",
        "12:30:",
        "12:00+1",
        "12:00Z+01:00",
        "25:00",
    ]:
        iso_time("time.iso." + s, s)

def datetimes() throws ValueError:
    """DateTime: text forms, arithmetic, aware subtraction and
    comparison across offsets, timestamps, ISO parsing.

    throws ValueError: a case's offset is invalid (none is: errors print).
    """
    var a = DateTime(2018, 12, 22, 14, offset = Some(0))
    print("dt.iso", a.isoformat())
    print("dt.str", a)
    print("dt.naive_us", DateTime(2024, 2, 29, 23, 59, 59, 5))
    print("dt.sep", DateTime(2024, 2, 29, 8, 1).isoformat("_", "minutes"))
    print("dt.end_year", DateTime(2023, 12, 31, 23, 59, 59, 999999) + td(microseconds = 1))
    print("dt.leap", DateTime(2024, 2, 28, 12) + td(days = 1, hours = 12))
    print("dt.leap_back", DateTime(2024, 3, 1, 0, 30).minus(td(hours = 1)))
    print("dt.2100", DateTime(2100, 2, 28, 6) + td(days = 1))
    print(
        "dt.big_add",
        DateTime(2000, 1, 1) + td(days = 10000, seconds = 12345, microseconds = 678),
    )
    print("dt.neg_add", DateTime(2000, 1, 1) + td(days = -1, microseconds = -1))
    print("dt.keep_off", DateTime(2024, 12, 31, 23, offset = Some(-18000)) + td(hours = 2))
    var b = DateTime(2018, 12, 22, 16, 30, offset = Some(7200))
    print("dt.sub_off", b - a)
    print(
        "dt.sub_off_neg",
        DateTime(2020, 6, 1, 9, offset = Some(-18000)) - DateTime(2020, 6, 1, 9, offset = Some(32400)),
    )
    print("dt.sub_naive", DateTime(2020, 1, 1) - DateTime(2020, 1, 2, 0, 0, 1))
    print(
        "dt.sub_us",
        DateTime(2020, 1, 1, 0, 0, 0, 1) - DateTime(2019, 12, 31, 23, 59, 59, 999999),
    )
    print("dt.eq_off", DateTime(2018, 12, 22, 16, offset = Some(7200)) == a)
    print("dt.lt_off", DateTime(2018, 12, 22, 15, offset = Some(7200)) < a)
    print("dt.gt_off", DateTime(2018, 12, 22, 13, offset = Some(-3600)) > a)
    print("dt.eq_naive_aware", DateTime(2018, 12, 22, 14) == a)
    print("dt.lt_naive", DateTime(2018, 12, 22, 14) < DateTime(2018, 12, 22, 14, 0, 0, 1))
    print("dt.ts", a.timestamp())
    print("dt.ts_us", DateTime(2023, 11, 14, 22, 13, 20, 123456, Some(0)).timestamp())
    print("dt.ts_old", DateTime(1900, 1, 1, offset = Some(3600)).timestamp())
    var stamps = [
        0.0,
        -1.5,
        0.0000005,
        0.0000015,
        1e9,
        1700000000.123456,
        -86400.25,
        1544493600.999999,
    ]
    var names = [
        "0.0",
        "-1.5",
        "5e-07",
        "1.5e-06",
        "1000000000.0",
        "1700000000.123456",
        "-86400.25",
        "1544493600.999999",
    ]
    for i in range(len(stamps)):
        print("dt.fromts." + names[i], datetime_fromtimestamp(stamps[i], Some(0)))
    print("dt.fromts_off", datetime_fromtimestamp(1544493600.0, Some(19800)))
    print("dt.astz", a.astimezone(-28800))
    print("dt.astz2", DateTime(2024, 1, 1, 1, offset = Some(3600)).astimezone(0))
    print("dt.date", a.date())
    print("dt.time", a.time())
    print("dt.timetz", a.timetz())
    print("dt.combine", datetime_combine(Date(2024, 2, 29), Time(1, 2, 3, 4, Some(3600))))
    print("dt.replace", a.replace(year = 2020, minute = 45))
    try:
        print("dt.replace_bad", DateTime(2024, 2, 29).replace(year = 2023))
    except ValueError as e:
        print("dt.replace_bad", "error: " + e.message())
    print("dt.naive", a.with_offset(None))
    print("dt.weekday", f"{a.weekday()} {a.isoweekday()}")
    try:
        print("dt.make_bad", make_datetime(2023, 1, 1, 25))
    except ValueError as e:
        print("dt.make_bad", "error: " + e.message())
    try:
        print("dt.make_off", make_datetime(2023, 1, 1, offset = Some(86400)))
    except ValueError as e:
        print("dt.make_off", "error: " + e.message())
    for s in [
        "2018-12-22T14:00:00+00:00",
        "2023-02-30T00:00",
        "2023-12-31T24:00",
        "2023-02-29T24:00",
        "2023-01-01 12:00",
        "2023-01-01T12:00+25:00",
        "2023-01-01x12",
        "2023-01-01T",
        "2023-01-01",
        "2023-01-01T12:00:00.000001-05:30",
        "20230101T1200Z",
        "2023-W52-7T23:59",
        "2023-01-01T12:00:00+01:00:30",
        "2011-11-04T00:05:23.283",
        "2011-W01-2T00:05:23.283",
        "2011-11-04T00:05:23Z",
        "20111104T000523",
        "2011-11",
        "2011-11-04T24:00:00.1",
        "9999-12-31T24:00",
        "2011-11-04T12:30:45.123+05:00",
        "2011-11-04 12:30:45,5",
        "2011-11-04T1230",
    ]:
        iso_datetime("dt.iso." + s, s)

def clock():
    """The clock: today and now agree, and now round-trips through its
    timestamp (printed to stderr: the values change from run to run)."""
    var now = datetime_now(Some(0))
    var local = datetime_now()
    var back = datetime_fromtimestamp(now.timestamp(), Some(0))
    var ok = now.year >= 2024 and (back - now).abs() < make_timedelta(milliseconds = 1)
    ok = ok and (date_today() - local.date()).abs() <= make_timedelta(days = 1)
    ok = (
        ok
        and (datetime_fromtimestamp(local.timestamp()) - local).abs() < make_timedelta(milliseconds = 1)
    )
    if not ok:
        eprint("clock: " + str(now) + " " + str(local) + " " + str(back))

def main() throws ValueError:
    """Every case.

    throws ValueError: an invalid case (none is: errors print).
    """
    durations()
    dates()
    times()
    datetimes()
    clock()
