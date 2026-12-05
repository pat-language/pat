# names: TimeDelta Date Time DateTime make_timedelta timedelta_from_seconds make_date make_time make_datetime date_fromisoformat time_fromisoformat datetime_fromisoformat date_fromordinal date_fromisocalendar date_today datetime_now datetime_fromtimestamp datetime_combine
# calls: builtins
"""std.datetime: dates, times and durations, as Python's datetime module.

`TimeDelta` (a duration), `Date` (a day of the proleptic Gregorian
calendar, years 1 to 9999), `Time` (a time of day) and `DateTime` (a
date and a time). A `Time` or a `DateTime` carries an optional fixed
UTC offset in seconds, `offset`: `None` makes it naive (no zone, as
Python's `tzinfo=None`), `Some(0)` makes it UTC, `Some(3600)` one hour
east of UTC; an offset lies strictly between -86400 and 86400.

The classes are constructed by their fields, by position or by name, the
trailing ones defaulting as Python's constructors do:
`DateTime(2018, 12, 22, 14, offset = Some(0))`. The constructor stores
the fields as given; `make_date`, `make_time`, `make_datetime` and
`make_timedelta` check the ranges (and normalize a duration) and raise
Python's `ValueError` messages. Every operation returns checked,
normalized values.

The text forms are Python's: `isoformat()` (`2018-12-22T14:00:00+00:00`,
microseconds as `.ffffff` when they are not zero), `str()`
(`2018-12-22 14:00:00+00:00`, `-1 day, 23:59:59`), and the
`*_fromisoformat` functions read what Python 3.11+'s `fromisoformat`
reads. Arithmetic follows Python: `DateTime + TimeDelta`,
`DateTime - DateTime` (aware values are compared and subtracted in
UTC), `Date + TimeDelta` (its whole days), `Date - Date`; subtract a
duration with `minus(delta)` or by adding its negation. Mixing a naive
and an aware value in a subtraction or an ordering panics (Python's
TypeError); `==` between them is false, as in Python. A result outside
years 1..9999 panics (Python's OverflowError). Pure pat: the same text
in the interpreter and every compiled mode.
"""

# ---------------------------------------------------------------- helpers

def __dt_fdiv(a: int, b: int) -> int:
    """Floor division (Python's `//`).

    a: the dividend.
    b: the divisor, not zero.
    returns: the quotient rounded toward minus infinity.
    """
    return a // b

def __dt_fmod(a: int, b: int) -> int:
    """Floor modulo (Python's `%`).

    a: the dividend.
    b: the divisor, not zero.
    returns: the remainder, of the divisor's sign.
    """
    return a % b

def __dt_pad(n: int, width: int) -> str:
    """A non-negative number in decimal, zero-padded.

    n: the number.
    width: the least number of digits.
    returns: its digits, zeros in front up to width.
    """
    var s = str(n)
    while len(s) < width:
        s = "0" + s
    return s

def __dt_quote(s: str) -> str:
    """A string as Python's repr quotes it (single quotes unless it holds one
    and no double quote).

    s: the string.
    returns: the quoted string.
    """
    if s.contains("'") and not s.contains("\""):
        return "\"" + s + "\""
    return "'" + s.replace("\\", "\\\\").replace("'", "\\'") + "'"

def __dt_is_leap(year: int) -> bool:
    """Is a year a leap year (proleptic Gregorian)?

    year: the year.
    returns: whether February has 29 days.
    """
    return year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)

def __dt_days_in_month(year: int, month: int) -> int:
    """The days of a month.

    year: the year.
    month: the month, 1 to 12.
    returns: 28 to 31.
    """
    if month == 2:
        if __dt_is_leap(year):
            return 29
        return 28
    if month == 4 or month == 6 or month == 9 or month == 11:
        return 30
    return 31

def __dt_days_before_month(year: int, month: int) -> int:
    """The days of a year before the first of a month.

    year: the year.
    month: the month, 1 to 12.
    returns: 0 for January, 31 for February, ...
    """
    var n = 0
    for m in range(1, month):
        n = n + __dt_days_in_month(year, m)
    return n

def __dt_days_before_year(year: int) -> int:
    """The days before January 1st of a year, from January 1st of year 1.

    year: the year.
    returns: the count.
    """
    var y = year - 1
    return y * 365 + __dt_fdiv(y, 4) - __dt_fdiv(y, 100) + __dt_fdiv(y, 400)

def __dt_ymd2ord(year: int, month: int, day: int) -> int:
    """A date's ordinal, January 1st of year 1 being 1.

    year, month, day: the date, valid.
    returns: the ordinal.
    """
    return __dt_days_before_year(year) + __dt_days_before_month(year, month) + day

def __dt_ord2date(n: int) -> Date:
    """The date of an ordinal (Python's `_ord2ymd`).

    n: the ordinal, January 1st of year 1 being 1.
    returns: the date.
    """
    var k = n - 1
    var n400 = __dt_fdiv(k, 146097)
    k = __dt_fmod(k, 146097)
    var year = n400 * 400 + 1
    var n100 = k / 36524
    k = k % 36524
    var n4 = k / 1461
    k = k % 1461
    var n1 = k / 365
    k = k % 365
    year = year + n100 * 100 + n4 * 4 + n1
    if n1 == 4 or n100 == 4:
        return Date(year - 1, 12, 31)
    var month = 1
    while k >= __dt_days_in_month(year, month):
        k = k - __dt_days_in_month(year, month)
        month = month + 1
    return Date(year, month, k + 1)

def __dt_date_at(n: int) -> Date:
    """The date of an ordinal in Python's range, or a panic.

    n: the ordinal.
    returns: the date.
    """
    if n < 1 or n > 3652059:
        panic("OverflowError: date value out of range")
    return __dt_ord2date(n)

def __dt_td_repr(days: int, seconds: int, us: int) -> str:
    """A normalized duration as Python's repr writes it.

    days, seconds, us: its fields.
    returns: `datetime.timedelta(days=1, seconds=5)`, `datetime.timedelta(0)`.
    """
    var parts: list[str] = []
    if days != 0:
        parts.append(f"days={days}")
    if seconds != 0:
        parts.append(f"seconds={seconds}")
    if us != 0:
        parts.append(f"microseconds={us}")
    if len(parts) == 0:
        return "datetime.timedelta(0)"
    return "datetime.timedelta(" + ", ".join(parts) + ")"

def __dt_check_offset(offset: Option[int]) throws ValueError:
    """Check a UTC offset's range.

    offset: the offset in seconds, or None.
    throws ValueError: an offset of a day or more either way.
    """
    match offset:
        case Some(o):
            if o <= -86400 or o >= 86400:
                var t = __dt_td(0, o, 0)
                raise ValueError(
                    "offset must be a timedelta strictly between -timedelta(hours=24) and timedelta(hours=24), not " + __dt_td_repr(t.days, t.seconds, t.microseconds),
                )
        case None:
            pass

def __dt_check_date(year: int, month: int, day: int) throws ValueError:
    """Check a date's fields (Python's messages).

    year, month, day: the fields.
    throws ValueError: one out of its range.
    """
    if year < 1 or year > 9999:
        raise ValueError(f"year must be in 1..9999, not {year}")
    if month < 1 or month > 12:
        raise ValueError(f"month must be in 1..12, not {month}")
    var dim = __dt_days_in_month(year, month)
    if day < 1 or day > dim:
        raise ValueError(f"day {day} must be in range 1..{dim} for month {month} in year {year}")

def __dt_check_time(hour: int, minute: int, second: int, microsecond: int) throws ValueError:
    """Check a time's fields (Python's messages).

    hour, minute, second, microsecond: the fields.
    throws ValueError: one out of its range.
    """
    if hour < 0 or hour > 23:
        raise ValueError(f"hour must be in 0..23, not {hour}")
    if minute < 0 or minute > 59:
        raise ValueError(f"minute must be in 0..59, not {minute}")
    if second < 0 or second > 59:
        raise ValueError(f"second must be in 0..59, not {second}")
    if microsecond < 0 or microsecond > 999999:
        raise ValueError(f"microsecond must be in 0..999999, not {microsecond}")

def __dt_format_time(hour: int, minute: int, second: int, microsecond: int, timespec: str) -> str:
    """A time of day as Python's isoformat writes it, without an offset.

    hour, minute, second, microsecond: the fields.
    timespec: "auto" (microseconds when not zero), "hours", "minutes",
        "seconds", "milliseconds" or "microseconds"; another panics
        (Python's ValueError).
    returns: `HH:MM:SS`, `HH:MM:SS.ffffff`, ...
    """
    var spec = timespec
    if spec == "auto":
        if microsecond != 0:
            spec = "microseconds"
        else:
            spec = "seconds"
    var hh = __dt_pad(hour, 2)
    var hm = hh + ":" + __dt_pad(minute, 2)
    var hms = hm + ":" + __dt_pad(second, 2)
    match spec:
        case "hours":
            return hh
        case "minutes":
            return hm
        case "seconds":
            return hms
        case "milliseconds":
            return hms + "." + __dt_pad(microsecond / 1000, 3)
        case "microseconds":
            return hms + "." + __dt_pad(microsecond, 6)
        case _:
            pass
    panic("ValueError: Unknown timespec value")
    return ""

def __dt_format_offset(offset: Option[int]) -> str:
    """A UTC offset as Python writes it: `+01:00`, `-05:30`, `+00:00:30`.

    offset: the offset in seconds, or None.
    returns: the text, empty for None.
    """
    match offset:
        case Some(o):
            var sign = "+"
            var a = o
            if o < 0:
                sign = "-"
                a = -o
            var s = sign + __dt_pad(a / 3600, 2) + ":" + __dt_pad(a / 60 % 60, 2)
            if a % 60 != 0:
                s = s + ":" + __dt_pad(a % 60, 2)
            return s
        case None:
            return ""

def __dt_cmp(a: int, b: int) -> int:
    """Three-way comparison of integers.

    a, b: the integers.
    returns: -1, 0 or 1.
    """
    if a < b:
        return -1
    if a > b:
        return 1
    return 0

# ---------------------------------------------------------------- TimeDelta

def __dt_td(days: int, seconds: int, microseconds: int) -> TimeDelta:
    """A duration, normalized as Python's: 0 <= seconds < 86400, 0 <=
    microseconds < 1000000, the sign on the days.

    days, seconds, microseconds: the parts, any sign.
    returns: the duration; beyond 999999999 days panics (Python's
        OverflowError).
    """
    var s = seconds + __dt_fdiv(microseconds, 1000000)
    var us = __dt_fmod(microseconds, 1000000)
    var d = days + __dt_fdiv(s, 86400)
    s = __dt_fmod(s, 86400)
    if d > 999999999 or d < -999999999:
        panic(f"OverflowError: days={d}; must have magnitude <= 999999999")
    return TimeDelta(d, s, us)

@copy
class TimeDelta:
    """A duration (Python's timedelta), to the microsecond. Normalized as
    Python's: the sign is on the days, `-1 day, 23:59:59` is minus one
    second.

    days: whole days, -999999999 to 999999999.
    seconds: seconds beyond the days, 0 to 86399.
    microseconds: microseconds beyond the seconds, 0 to 999999.
    """
    days: int = 0
    seconds: int = 0
    microseconds: int = 0

    def normalized(self) -> TimeDelta:
        """The duration with its fields in their ranges (the constructor
        stores fields as given: `TimeDelta(seconds = 90000)` is one day and
        3600 seconds).

        returns: the normalized duration.
        """
        return __dt_td(self.days, self.seconds, self.microseconds)

    def total_seconds(self) -> float:
        """The duration in seconds (Python's total_seconds).

        returns: the seconds, with the microseconds as a fraction.
        """
        var t = self.normalized()
        if t.days < 100000000 and t.days > -100000000:
            return float((t.days * 86400 + t.seconds) * 1000000 + t.microseconds) / 1000000.0
        return float(t.days * 86400 + t.seconds) + float(t.microseconds) / 1000000.0

    def total_microseconds(self) -> int:
        """The duration in microseconds.

        returns: the microseconds; beyond about 290000 years overflows (a
            panic).
        """
        return (self.days * 86400 + self.seconds) * 1000000 + self.microseconds

    def abs(self) -> TimeDelta:
        """The duration without its sign (Python's abs).

        returns: the duration, or its negation when negative.
        """
        var t = self.normalized()
        if t.days < 0:
            return -t
        return t

    def is_zero(self) -> bool:
        """Is the duration zero (Python's `bool(td)` is false)?

        returns: whether every field is zero.
        """
        var t = self.normalized()
        return t.days == 0 and t.seconds == 0 and t.microseconds == 0

    def __cmp(self, other: TimeDelta) -> int:
        """Three-way comparison.

        other: the duration to compare with.
        returns: -1, 0 or 1 as self is shorter, equal or longer.
        """
        var a = self.normalized()
        var b = other.normalized()
        if a.days != b.days:
            return __dt_cmp(a.days, b.days)
        if a.seconds != b.seconds:
            return __dt_cmp(a.seconds, b.seconds)
        return __dt_cmp(a.microseconds, b.microseconds)

    @trait(Display)
    def fmt(self) -> str:
        """The duration as Python's str: `1 day, 2:03:04.000005`,
        `-1 day, 23:59:59`, `0:00:00`.

        returns: the text.
        """
        var t = self.normalized()
        var mm = t.seconds / 60
        var ss = t.seconds % 60
        var hh = mm / 60
        mm = mm % 60
        var s = f"{hh}:" + __dt_pad(mm, 2) + ":" + __dt_pad(ss, 2)
        if t.days != 0:
            var plural = "s"
            if t.days == 1 or t.days == -1:
                plural = ""
            s = f"{t.days} day{plural}, " + s
        if t.microseconds != 0:
            s = s + "." + __dt_pad(t.microseconds, 6)
        return s

    def repr(self) -> str:
        """The duration as Python's repr: `datetime.timedelta(days=-1,
        seconds=86399)`.

        returns: the text.
        """
        var t = self.normalized()
        return __dt_td_repr(t.days, t.seconds, t.microseconds)

    @trait(Add)
    operator +(self: TimeDelta, other: TimeDelta) -> TimeDelta:
        """The sum of two durations.

        other: the duration to add.
        returns: the sum.
        """
        return __dt_td(
            self.days + other.days,
            self.seconds + other.seconds,
            self.microseconds + other.microseconds,
        )

    @trait(Sub)
    operator -(self: TimeDelta, other: TimeDelta) -> TimeDelta:
        """The difference of two durations.

        other: the duration to subtract.
        returns: the difference.
        """
        return __dt_td(
            self.days - other.days,
            self.seconds - other.seconds,
            self.microseconds - other.microseconds,
        )

    @trait(Neg)
    operator -(self) -> TimeDelta:
        """The negated duration.

        returns: minus the duration.
        """
        return __dt_td(-self.days, -self.seconds, -self.microseconds)

    @trait(Mul[int])
    operator *(self: TimeDelta, k: int) -> TimeDelta:
        """The duration times an integer.

        k: the factor.
        returns: the product.
        """
        return __dt_td(self.days * k, self.seconds * k, self.microseconds * k)

    @trait(Eq)
    operator ==(self: TimeDelta, other: TimeDelta) -> bool:
        """Are two durations equal?

        other: the duration to compare with.
        returns: whether they are the same length.
        """
        return self.__cmp(other) == 0

    @trait(Ord)
    operator <(self: TimeDelta, other: TimeDelta) -> bool:
        """Is the duration shorter?

        other: the duration to compare with.
        returns: whether self is shorter (negative durations are shorter
            than zero).
        """
        return self.__cmp(other) < 0

    @trait(Ord)
    operator >(self: TimeDelta, other: TimeDelta) -> bool:
        """Is the duration longer?

        other: the duration to compare with.
        returns: whether self is longer.
        """
        return self.__cmp(other) > 0

    @trait(Ord)
    operator <=(self: TimeDelta, other: TimeDelta) -> bool:
        """Is the duration shorter or equal?

        other: the duration to compare with.
        returns: whether self is not longer.
        """
        return self.__cmp(other) <= 0

    @trait(Ord)
    operator >=(self: TimeDelta, other: TimeDelta) -> bool:
        """Is the duration longer or equal?

        other: the duration to compare with.
        returns: whether self is not shorter.
        """
        return self.__cmp(other) >= 0

def make_timedelta(
    days: int = 0,
    seconds: int = 0,
    microseconds: int = 0,
    milliseconds: int = 0,
    minutes: int = 0,
    hours: int = 0,
    weeks: int = 0,
) -> TimeDelta:
    """A duration from its parts, normalized (Python's timedelta(...), in
    its argument order, integer parts).

    days: days.
    seconds: seconds.
    microseconds: microseconds.
    milliseconds: milliseconds.
    minutes: minutes.
    hours: hours.
    weeks: weeks.
    returns: their sum; beyond 999999999 days panics (Python's
        OverflowError).
    """
    return __dt_td(
        days + weeks * 7,
        seconds + minutes * 60 + hours * 3600,
        microseconds + milliseconds * 1000,
    )

def timedelta_from_seconds(seconds: float) -> TimeDelta:
    """A duration from a number of seconds (Python's
    timedelta(seconds=x)), rounded to the microsecond, a tie to even.

    seconds: the seconds, finite.
    returns: the duration.
    """
    var whole = trunc(seconds)
    var us = round((seconds - whole) * 1000000.0)
    return __dt_td(0, int(whole), us)

# ---------------------------------------------------------------- Date

@copy
class Date:
    """A date of the proleptic Gregorian calendar (Python's date).

    year: 1 to 9999.
    month: 1 to 12.
    day: 1 to the month's last day.
    """
    year: int
    month: int
    day: int

    def toordinal(self) -> int:
        """The date's ordinal, January 1st of year 1 being 1.

        returns: the ordinal.
        """
        return __dt_ymd2ord(self.year, self.month, self.day)

    def weekday(self) -> int:
        """The day of the week, Monday 0 to Sunday 6.

        returns: the day.
        """
        return (self.toordinal() + 6) % 7

    def isoweekday(self) -> int:
        """The day of the week, Monday 1 to Sunday 7.

        returns: the day.
        """
        return self.weekday() + 1

    def isocalendar(self) -> (int, int, int):
        """The ISO year, week number and weekday (Python's isocalendar).

        returns: (ISO year, week 1 to 53, weekday 1 to 7).
        """
        var year = self.year
        var today = self.toordinal()
        var monday = __dt_iso_week1_monday(year)
        var week = __dt_fdiv(today - monday, 7)
        var day = __dt_fmod(today - monday, 7)
        if week < 0:
            year = year - 1
            monday = __dt_iso_week1_monday(year)
            week = __dt_fdiv(today - monday, 7)
            day = __dt_fmod(today - monday, 7)
        elif week >= 52:
            if today >= __dt_iso_week1_monday(year + 1):
                year = year + 1
                week = 0
        return (year, week + 1, day + 1)

    def isoformat(self) -> str:
        """The date as ISO 8601: `YYYY-MM-DD`.

        returns: the text.
        """
        return __dt_pad(self.year, 4) + "-" + __dt_pad(self.month, 2) + "-" + __dt_pad(self.day, 2)

    def replace(self, year: int = -1, month: int = -1, day: int = -1) -> Date throws ValueError:
        """The date with some fields replaced (Python's replace).

        year: the new year, or -1 to keep it.
        month: the new month, or -1 to keep it.
        day: the new day, or -1 to keep it.
        returns: the new date.
        throws ValueError: a field out of its range.
        """
        var y = self.year
        var m = self.month
        var d = self.day
        if year != -1:
            y = year
        if month != -1:
            m = month
        if day != -1:
            d = day
        return make_date(y, m, d)

    def minus(self, delta: TimeDelta) -> Date:
        """The date a duration earlier (Python's `date - timedelta`): its
        whole days.

        delta: the duration.
        returns: the date.
        """
        return self + (-delta)

    @trait(Display)
    def fmt(self) -> str:
        """The date as Python's str, its isoformat.

        returns: the text.
        """
        return self.isoformat()

    @trait(Add[TimeDelta])
    operator +(self: Date, delta: TimeDelta) -> Date:
        """The date a duration later (Python's `date + timedelta`): its
        whole days, the seconds dropped.

        delta: the duration.
        returns: the date; beyond years 1..9999 panics (Python's
            OverflowError).
        """
        return __dt_date_at(self.toordinal() + delta.normalized().days)

    @trait(Sub)
    operator -(self: Date, other: Date) -> TimeDelta:
        """The days between two dates.

        other: the earlier date.
        returns: the duration, whole days.
        """
        return __dt_td(self.toordinal() - other.toordinal(), 0, 0)

    @trait(Eq)
    operator ==(self: Date, other: Date) -> bool:
        """Are two dates the same day?

        other: the date to compare with.
        returns: whether they are.
        """
        return self.year == other.year and self.month == other.month and self.day == other.day

    @trait(Ord)
    operator <(self: Date, other: Date) -> bool:
        """Is the date earlier?

        other: the date to compare with.
        returns: whether self comes first.
        """
        return self.toordinal() < other.toordinal()

    @trait(Ord)
    operator >(self: Date, other: Date) -> bool:
        """Is the date later?

        other: the date to compare with.
        returns: whether self comes after.
        """
        return self.toordinal() > other.toordinal()

    @trait(Ord)
    operator <=(self: Date, other: Date) -> bool:
        """Is the date earlier or the same?

        other: the date to compare with.
        returns: whether self does not come after.
        """
        return self.toordinal() <= other.toordinal()

    @trait(Ord)
    operator >=(self: Date, other: Date) -> bool:
        """Is the date later or the same?

        other: the date to compare with.
        returns: whether self does not come first.
        """
        return self.toordinal() >= other.toordinal()

def __dt_iso_week1_monday(year: int) -> int:
    """The ordinal of the Monday of a year's ISO week 1.

    year: the year.
    returns: the ordinal.
    """
    var first = __dt_ymd2ord(year, 1, 1)
    var wd = (first + 6) % 7
    var monday = first - wd
    if wd > 3:
        monday = monday + 7
    return monday

def make_date(year: int, month: int, day: int) -> Date throws ValueError:
    """A date, checked (Python's date(year, month, day)).

    year: 1 to 9999.
    month: 1 to 12.
    day: 1 to the month's last day.
    returns: the date.
    throws ValueError: a field out of its range (Python's message).
    """
    __dt_check_date(year, month, day)
    return Date(year, month, day)

def date_fromordinal(n: int) -> Date throws ValueError:
    """The date of an ordinal (Python's date.fromordinal).

    n: the ordinal, January 1st of year 1 being 1, up to 3652059.
    returns: the date.
    throws ValueError: an ordinal out of that range (Python's message).
    """
    if n < 1:
        raise ValueError("ordinal must be >= 1")
    var d = __dt_ord2date(n)
    __dt_check_date(d.year, d.month, d.day)
    return d

def date_fromisocalendar(year: int, week: int, day: int) -> Date throws ValueError:
    """The date of an ISO year, week and weekday (Python's
    date.fromisocalendar).

    year: the ISO year, 1 to 9999.
    week: the week, 1 to 52 (53 in a year that has one).
    day: the weekday, Monday 1 to Sunday 7.
    returns: the date.
    throws ValueError: a field out of its range (Python's message).
    """
    if year < 1 or year > 9999:
        raise ValueError(f"year must be in 1..9999, not {year}")
    if week < 1 or week > 52:
        var ok = false
        if week == 53:
            var first = __dt_ymd2ord(year, 1, 1) % 7
            ok = first == 4 or (first == 3 and __dt_is_leap(year))
        if not ok:
            raise ValueError(f"Invalid week: {week}")
    if day < 1 or day > 7:
        raise ValueError(f"Invalid weekday: {day} (range is [1, 7])")
    var n = __dt_iso_week1_monday(year) + (week - 1) * 7 + (day - 1)
    if n < 1 or n > 3652059:
        raise ValueError(f"Invalid week: {week}")
    return __dt_ord2date(n)

def date_today() -> Date:
    """The local date (Python's date.today()).

    returns: today's date in the local time zone.
    """
    return datetime_now().date()

# ---------------------------------------------------------------- Time

@copy
class Time:
    """A time of day (Python's time), naive or at a fixed UTC offset.

    hour: 0 to 23.
    minute: 0 to 59.
    second: 0 to 59.
    microsecond: 0 to 999999.
    offset: the UTC offset in seconds (strictly between -86400 and
        86400), or None for a naive time.
    """
    hour: int = 0
    minute: int = 0
    second: int = 0
    microsecond: int = 0
    offset: Option[int] = None

    def utcoffset(self) -> Option[TimeDelta]:
        """The UTC offset as a duration (Python's utcoffset).

        returns: the offset, None for a naive time.
        """
        match self.offset:
            case Some(o):
                return Some(__dt_td(0, o, 0))
            case None:
                return None

    def is_aware(self) -> bool:
        """Does the time carry a UTC offset?

        returns: whether it does.
        """
        match self.offset:
            case Some(o):
                return true
            case None:
                return false

    def isoformat(self, timespec: str = "auto") -> str:
        """The time as ISO 8601, as Python's isoformat: `15:30:00`,
        `15:30:00.000250`, `15:30:00+01:00`.

        timespec: "auto" (microseconds when not zero), "hours",
            "minutes", "seconds", "milliseconds" or "microseconds";
            another panics (Python's ValueError).
        returns: the text.
        """
        return (
            __dt_format_time(self.hour, self.minute, self.second, self.microsecond, timespec)
            + __dt_format_offset(self.offset)
        )

    def replace(
        self,
        hour: int = -1,
        minute: int = -1,
        second: int = -1,
        microsecond: int = -1,
    ) -> Time throws ValueError:
        """The time with some fields replaced (Python's replace), its
        offset kept.

        hour: the new hour, or -1 to keep it.
        minute: the new minute, or -1 to keep it.
        second: the new second, or -1 to keep it.
        microsecond: the new microsecond, or -1 to keep it.
        returns: the new time.
        throws ValueError: a field out of its range.
        """
        var t = self
        if hour != -1:
            t.hour = hour
        if minute != -1:
            t.minute = minute
        if second != -1:
            t.second = second
        if microsecond != -1:
            t.microsecond = microsecond
        __dt_check_time(t.hour, t.minute, t.second, t.microsecond)
        return t

    def with_offset(self, offset: Option[int]) -> Time throws ValueError:
        """The same wall time at another offset, or naive (Python's
        replace(tzinfo=...)).

        offset: the UTC offset in seconds, or None.
        returns: the new time.
        throws ValueError: an offset of a day or more either way.
        """
        __dt_check_offset(offset)
        var t = self
        t.offset = offset
        return t

    @trait(Display)
    def fmt(self) -> str:
        """The time as Python's str, its isoformat.

        returns: the text.
        """
        return self.isoformat()

    def __key(self) -> int:
        """The time in microseconds since midnight, minus its offset's
        whole minutes (Python's comparison of aware times).

        returns: the key.
        """
        var m = self.hour * 60 + self.minute
        match self.offset:
            case Some(o):
                m = m - __dt_fdiv(o, 60)
            case None:
                pass
        return (m * 60 + self.second) * 1000000 + self.microsecond

    def __cmp(self, other: Time) -> int:
        """Three-way comparison, aware times in UTC.

        other: the time to compare with.
        returns: -1, 0 or 1; a naive and an aware time panic (Python's
            TypeError).
        """
        if self.is_aware() != other.is_aware():
            panic("TypeError: can't compare offset-naive and offset-aware times")
        return __dt_cmp(self.__key(), other.__key())

    @trait(Eq)
    operator ==(self: Time, other: Time) -> bool:
        """Are two times equal (aware ones in UTC; a naive and an aware
        one never are)?

        other: the time to compare with.
        returns: whether they are.
        """
        if self.is_aware() != other.is_aware():
            return false
        return self.__key() == other.__key()

    @trait(Ord)
    operator <(self: Time, other: Time) -> bool:
        """Is the time earlier?

        other: the time to compare with.
        returns: whether self comes first.
        """
        return self.__cmp(other) < 0

    @trait(Ord)
    operator >(self: Time, other: Time) -> bool:
        """Is the time later?

        other: the time to compare with.
        returns: whether self comes after.
        """
        return self.__cmp(other) > 0

    @trait(Ord)
    operator <=(self: Time, other: Time) -> bool:
        """Is the time earlier or equal?

        other: the time to compare with.
        returns: whether self does not come after.
        """
        return self.__cmp(other) <= 0

    @trait(Ord)
    operator >=(self: Time, other: Time) -> bool:
        """Is the time later or equal?

        other: the time to compare with.
        returns: whether self does not come first.
        """
        return self.__cmp(other) >= 0

def make_time(
    hour: int = 0,
    minute: int = 0,
    second: int = 0,
    microsecond: int = 0,
    offset: Option[int] = None,
) -> Time throws ValueError:
    """A time of day, checked (Python's time(...)).

    hour: 0 to 23.
    minute: 0 to 59.
    second: 0 to 59.
    microsecond: 0 to 999999.
    offset: the UTC offset in seconds, or None for a naive time.
    returns: the time.
    throws ValueError: a field out of its range (Python's message).
    """
    __dt_check_time(hour, minute, second, microsecond)
    __dt_check_offset(offset)
    return Time(hour, minute, second, microsecond, offset)

# ---------------------------------------------------------------- DateTime

@copy
class DateTime:
    """A date and a time of day (Python's datetime), naive or at a fixed
    UTC offset.

    year: 1 to 9999.
    month: 1 to 12.
    day: 1 to the month's last day.
    hour: 0 to 23.
    minute: 0 to 59.
    second: 0 to 59.
    microsecond: 0 to 999999.
    offset: the UTC offset in seconds (strictly between -86400 and
        86400), or None for a naive datetime.
    """
    year: int
    month: int
    day: int
    hour: int = 0
    minute: int = 0
    second: int = 0
    microsecond: int = 0
    offset: Option[int] = None

    def date(self) -> Date:
        """The date part.

        returns: the date.
        """
        return Date(self.year, self.month, self.day)

    def time(self) -> Time:
        """The time part, naive (Python's time()).

        returns: the time without the offset.
        """
        return Time(self.hour, self.minute, self.second, self.microsecond)

    def timetz(self) -> Time:
        """The time part with the offset (Python's timetz()).

        returns: the time.
        """
        return Time(self.hour, self.minute, self.second, self.microsecond, self.offset)

    def utcoffset(self) -> Option[TimeDelta]:
        """The UTC offset as a duration (Python's utcoffset).

        returns: the offset, None for a naive datetime.
        """
        match self.offset:
            case Some(o):
                return Some(__dt_td(0, o, 0))
            case None:
                return None

    def is_aware(self) -> bool:
        """Does the datetime carry a UTC offset?

        returns: whether it does.
        """
        match self.offset:
            case Some(o):
                return true
            case None:
                return false

    def toordinal(self) -> int:
        """The date's ordinal, January 1st of year 1 being 1.

        returns: the ordinal.
        """
        return __dt_ymd2ord(self.year, self.month, self.day)

    def weekday(self) -> int:
        """The day of the week, Monday 0 to Sunday 6.

        returns: the day.
        """
        return (self.toordinal() + 6) % 7

    def isoweekday(self) -> int:
        """The day of the week, Monday 1 to Sunday 7.

        returns: the day.
        """
        return self.weekday() + 1

    def isoformat(self, sep: str = "T", timespec: str = "auto") -> str:
        """The datetime as ISO 8601, as Python's isoformat:
        `2018-12-22T14:00:00+00:00`, `2018-12-22T14:00:00.000250`.

        sep: the text between the date and the time.
        timespec: "auto" (microseconds when not zero), "hours",
            "minutes", "seconds", "milliseconds" or "microseconds";
            another panics (Python's ValueError).
        returns: the text.
        """
        return (
            self.date().isoformat()
            + sep
            + __dt_format_time(self.hour, self.minute, self.second, self.microsecond, timespec)
            + __dt_format_offset(self.offset)
        )

    @trait(Display)
    def fmt(self) -> str:
        """The datetime as Python's str: its isoformat with a space
        between the date and the time.

        returns: the text.
        """
        return self.isoformat(" ")

    def __local(self) -> TimeDelta:
        """The wall time since 0001-01-01T00:00 as a duration (offset not
        applied).

        returns: the duration.
        """
        return __dt_td(
            self.toordinal() - 1,
            self.hour * 3600 + self.minute * 60 + self.second,
            self.microsecond,
        )

    def __utc(self) -> TimeDelta:
        """The time since 0001-01-01T00:00 UTC (a naive datetime's wall
        time).

        returns: the duration.
        """
        match self.offset:
            case Some(o):
                return __dt_td(
                    self.toordinal() - 1,
                    self.hour * 3600 + self.minute * 60 + self.second - o,
                    self.microsecond,
                )
            case None:
                return self.__local()

    def timestamp(self) -> float:
        """The POSIX timestamp (Python's timestamp()): seconds since
        1970-01-01T00:00 UTC; a naive datetime is local time.

        returns: the seconds.
        """
        if self.is_aware():
            return (self.__utc() - __dt_td(719162, 0, 0)).total_seconds()
        var wall = (self.__local() - __dt_td(719162, 0, 0)).normalized()
        var s = wall.days * 86400 + wall.seconds
        var t = s - local_utc_offset(s)
        t = s - local_utc_offset(t)
        return float(t) + float(self.microsecond) / 1000000.0

    def astimezone(self, offset: int) -> DateTime throws ValueError:
        """The same instant at another UTC offset (Python's
        astimezone(timezone(...))); a naive datetime is local time.

        offset: the target offset in seconds.
        returns: the datetime at that offset.
        throws ValueError: an offset of a day or more either way.
        """
        __dt_check_offset(Some(offset))
        var utc = self.__utc()
        if not self.is_aware():
            var wall = (self.__local() - __dt_td(719162, 0, 0)).normalized()
            var s = wall.days * 86400 + wall.seconds
            var t = s - local_utc_offset(s)
            t = s - local_utc_offset(t)
            utc = __dt_td(719162, t, self.microsecond)
        return __dt_from_since(utc + __dt_td(0, offset, 0), Some(offset))

    def replace(
        self,
        year: int = -1,
        month: int = -1,
        day: int = -1,
        hour: int = -1,
        minute: int = -1,
        second: int = -1,
        microsecond: int = -1,
    ) -> DateTime throws ValueError:
        """The datetime with some fields replaced (Python's replace), its
        offset kept (with_offset changes that).

        year: the new year, or -1 to keep it.
        month: the new month, or -1 to keep it.
        day: the new day, or -1 to keep it.
        hour: the new hour, or -1 to keep it.
        minute: the new minute, or -1 to keep it.
        second: the new second, or -1 to keep it.
        microsecond: the new microsecond, or -1 to keep it.
        returns: the new datetime.
        throws ValueError: a field out of its range.
        """
        var t = self
        if year != -1:
            t.year = year
        if month != -1:
            t.month = month
        if day != -1:
            t.day = day
        if hour != -1:
            t.hour = hour
        if minute != -1:
            t.minute = minute
        if second != -1:
            t.second = second
        if microsecond != -1:
            t.microsecond = microsecond
        __dt_check_date(t.year, t.month, t.day)
        __dt_check_time(t.hour, t.minute, t.second, t.microsecond)
        return t

    def with_offset(self, offset: Option[int]) -> DateTime throws ValueError:
        """The same wall time at another offset, or naive (Python's
        replace(tzinfo=...)).

        offset: the UTC offset in seconds, or None.
        returns: the new datetime.
        throws ValueError: an offset of a day or more either way.
        """
        __dt_check_offset(offset)
        var t = self
        t.offset = offset
        return t

    def minus(self, delta: TimeDelta) -> DateTime:
        """The datetime a duration earlier (Python's `datetime -
        timedelta`).

        delta: the duration.
        returns: the datetime, at the same offset.
        """
        return self + (-delta)

    def __cmp(self, other: DateTime) -> int:
        """Three-way comparison, aware datetimes in UTC.

        other: the datetime to compare with.
        returns: -1, 0 or 1; a naive and an aware datetime panic
            (Python's TypeError).
        """
        if self.is_aware() != other.is_aware():
            panic("TypeError: can't compare offset-naive and offset-aware datetimes")
        var a = self.__utc()
        var b = other.__utc()
        return a.__cmp(b)

    @trait(Add[TimeDelta])
    operator +(self: DateTime, delta: TimeDelta) -> DateTime:
        """The datetime a duration later.

        delta: the duration.
        returns: the datetime, at the same offset; beyond years 1..9999
            panics (Python's OverflowError).
        """
        return __dt_from_since(self.__local() + delta, self.offset)

    @trait(Sub)
    operator -(self: DateTime, other: DateTime) -> TimeDelta:
        """The duration between two datetimes; two aware ones are
        subtracted in UTC, a naive and an aware one panic (Python's
        TypeError).

        other: the earlier datetime.
        returns: the duration.
        """
        if self.is_aware() != other.is_aware():
            panic("TypeError: can't subtract offset-naive and offset-aware datetimes")
        return self.__utc() - other.__utc()

    @trait(Eq)
    operator ==(self: DateTime, other: DateTime) -> bool:
        """Are two datetimes the same instant (aware ones in UTC; a naive
        and an aware one never are)?

        other: the datetime to compare with.
        returns: whether they are.
        """
        if self.is_aware() != other.is_aware():
            return false
        return self.__cmp(other) == 0

    @trait(Ord)
    operator <(self: DateTime, other: DateTime) -> bool:
        """Is the datetime earlier?

        other: the datetime to compare with.
        returns: whether self comes first.
        """
        return self.__cmp(other) < 0

    @trait(Ord)
    operator >(self: DateTime, other: DateTime) -> bool:
        """Is the datetime later?

        other: the datetime to compare with.
        returns: whether self comes after.
        """
        return self.__cmp(other) > 0

    @trait(Ord)
    operator <=(self: DateTime, other: DateTime) -> bool:
        """Is the datetime earlier or equal?

        other: the datetime to compare with.
        returns: whether self does not come after.
        """
        return self.__cmp(other) <= 0

    @trait(Ord)
    operator >=(self: DateTime, other: DateTime) -> bool:
        """Is the datetime later or equal?

        other: the datetime to compare with.
        returns: whether self does not come first.
        """
        return self.__cmp(other) >= 0

def __dt_from_since(t: TimeDelta, offset: Option[int]) -> DateTime:
    """The datetime a wall-time duration after 0001-01-01T00:00.

    t: the duration.
    offset: the offset the result carries.
    returns: the datetime; beyond years 1..9999 panics (Python's
        OverflowError).
    """
    var n = t.normalized()
    var d = __dt_date_at(n.days + 1)
    return DateTime(
        d.year,
        d.month,
        d.day,
        n.seconds / 3600,
        n.seconds / 60 % 60,
        n.seconds % 60,
        n.microseconds,
        offset,
    )

def make_datetime(
    year: int,
    month: int,
    day: int,
    hour: int = 0,
    minute: int = 0,
    second: int = 0,
    microsecond: int = 0,
    offset: Option[int] = None,
) -> DateTime throws ValueError:
    """A datetime, checked (Python's datetime(...)).

    year: 1 to 9999.
    month: 1 to 12.
    day: 1 to the month's last day.
    hour: 0 to 23.
    minute: 0 to 59.
    second: 0 to 59.
    microsecond: 0 to 999999.
    offset: the UTC offset in seconds, or None for a naive datetime.
    returns: the datetime.
    throws ValueError: a field out of its range (Python's message).
    """
    __dt_check_date(year, month, day)
    __dt_check_time(hour, minute, second, microsecond)
    __dt_check_offset(offset)
    return DateTime(year, month, day, hour, minute, second, microsecond, offset)

def datetime_combine(d: Date, t: Time) -> DateTime:
    """A datetime from a date and a time (Python's datetime.combine).

    d: the date.
    t: the time, its offset kept.
    returns: the datetime.
    """
    return DateTime(d.year, d.month, d.day, t.hour, t.minute, t.second, t.microsecond, t.offset)

def datetime_fromtimestamp(ts: float, offset: Option[int] = None) -> DateTime:
    """The datetime of a POSIX timestamp (Python's
    datetime.fromtimestamp(ts, tz)), rounded to the microsecond, a tie to
    even.

    ts: seconds since 1970-01-01T00:00 UTC.
    offset: the UTC offset of the result in seconds; None gives the local
        time, naive (as Python without tz).
    returns: the datetime.
    """
    var whole = trunc(ts)
    var s = int(whole)
    var us = round((ts - whole) * 1000000.0)
    if us >= 1000000:
        s = s + 1
        us = us - 1000000
    elif us < 0:
        s = s - 1
        us = us + 1000000
    match offset:
        case Some(o):
            return __dt_from_since(__dt_td(719162, s + o, us), offset)
        case None:
            return __dt_from_since(__dt_td(719162, s + local_utc_offset(s), us), None)

def datetime_now(offset: Option[int] = None) -> DateTime:
    """The current datetime (Python's datetime.now(tz)).

    offset: the UTC offset of the result in seconds; None gives the local
        time, naive.
    returns: the datetime, to the microsecond (rounded down).
    """
    var ns = time_ns()
    var s = __dt_fdiv(ns, 1000000000)
    var us = __dt_fmod(ns, 1000000000) / 1000
    match offset:
        case Some(o):
            return __dt_from_since(__dt_td(719162, s + o, us), offset)
        case None:
            return __dt_from_since(__dt_td(719162, s + local_utc_offset(s), us), None)

# ---------------------------------------------------------------- ISO 8601

def __dt_is_digit(c: char) -> bool:
    """Is a character an ASCII digit?

    c: the character.
    returns: whether it is one of 0-9.
    """
    return c >= '0' and c <= '9'

def __dt_is_ascii(s: str) -> bool:
    """Is a string ASCII?

    s: the string.
    returns: whether every character is below 128.
    """
    for c in s:
        if int(c) > 127:
            return false
    return true

def __dt_digits(s: str, at: int, n: int) -> int throws ValueError:
    """A fixed-width decimal field.

    s: the text.
    at: where the field starts.
    n: its width.
    returns: its value.
    throws ValueError: the text is too short or holds a non-digit there.
    """
    if at + n > len(s):
        raise ValueError("Invalid isoformat string")
    var v = 0
    for i in range(at, at + n):
        var c = s[i]
        if not __dt_is_digit(c):
            raise ValueError("Invalid isoformat string")
        v = v * 10 + (int(c) - 48)
    return v

def __dt_char_at(s: str, i: int) -> str:
    """The character at an index as a string, empty past the end
    (Python's `s[i:i+1]`).

    s: the text.
    i: the index.
    returns: the character, or "".
    """
    if i < len(s):
        return str(s[i])
    return ""

def __dt_date_separator(s: str) -> int throws ValueError:
    """Where the date part of an ISO datetime ends (Python's
    `_find_isoformat_datetime_separator`).

    s: the text, 7 characters or more.
    returns: the index of the separator (the date's length).
    throws ValueError: a week date cut short.
    """
    var n = len(s)
    if n == 7:
        return 7
    if s[4] == '-':
        if s[5] == 'W':
            if n < 8:
                raise ValueError("Invalid ISO string")
            if n > 8 and s[8] == '-':
                if n == 9:
                    raise ValueError("Invalid ISO string")
                if n > 10 and __dt_is_digit(s[10]):
                    return 8
                return 10
            return 8
        return 10
    if s[4] == 'W':
        var idx = 7
        while idx < n:
            if not __dt_is_digit(s[idx]):
                break
            idx = idx + 1
        if idx < 9:
            return idx
        if idx % 2 == 0:
            return 7
        return 8
    return 8

def __dt_parse_date(s: str) -> (int, int, int) throws ValueError:
    """The fields of an ISO date: `YYYY-MM-DD`, `YYYYMMDD`, `YYYY-Www`,
    `YYYY-Www-D`, `YYYYWww`, `YYYYWwwD` (Python's
    `_parse_isoformat_date`).

    s: the text.
    returns: (year, month, day), unchecked.
    throws ValueError: not one of those forms.
    """
    var n = len(s)
    if n != 7 and n != 8 and n != 10:
        raise ValueError("Invalid isoformat string")
    var year = __dt_digits(s, 0, 4)
    var sep = 0
    if s[4] == '-':
        sep = 1
    var pos = 4 + sep
    if __dt_char_at(s, pos) == "W":
        pos = pos + 1
        var week = __dt_digits(s, pos, 2)
        pos = pos + 2
        var day = 1
        if n > pos:
            if (__dt_char_at(s, pos) == "-") != (sep == 1):
                raise ValueError("Inconsistent use of dash separator")
            pos = pos + sep
            day = __dt_digits(s, pos, 1)
            if pos + 1 != n:
                raise ValueError("Invalid isoformat string")
        var d = date_fromisocalendar(year, week, day)
        return (d.year, d.month, d.day)
    var month = __dt_digits(s, pos, 2)
    pos = pos + 2
    if (__dt_char_at(s, pos) == "-") != (sep == 1):
        raise ValueError("Inconsistent use of dash separator")
    pos = pos + sep
    var day = __dt_digits(s, pos, 2)
    if pos + 2 != n:
        raise ValueError("Invalid isoformat string")
    return (year, month, day)

def __dt_parse_hms(s: str) -> (int, int, int, int) throws ValueError:
    """The fields of `HH[:MM[:SS[{.,}f...]]]` or `HH[MM[SS[{.,}f...]]]`
    (Python's `_parse_hh_mm_ss_ff`): the fraction's first six digits.

    s: the text.
    returns: (hour, minute, second, microsecond), unchecked.
    throws ValueError: not that form.
    """
    var comps = [0, 0, 0]
    var pos = 0
    var sep = false
    for comp in range(3):
        comps[comp] = __dt_digits(s, pos, 2)
        pos = pos + 2
        var next = __dt_char_at(s, pos)
        if comp == 0:
            sep = next == ":"
        if next == "" or comp >= 2:
            break
        if sep and next != ":":
            raise ValueError("Invalid time separator: " + next)
        if sep:
            pos = pos + 1
    var us = 0
    if pos < len(s):
        if s[pos] != '.' and s[pos] != ',':
            raise ValueError("Invalid microsecond separator")
        pos = pos + 1
        if pos >= len(s):
            raise ValueError("Non-digit values in fraction")
        for i in range(pos, len(s)):
            if not __dt_is_digit(s[i]):
                raise ValueError("Non-digit values in fraction")
        var k = 0
        for i in range(pos, len(s)):
            if k < 6:
                us = us * 10 + (int(s[i]) - 48)
                k = k + 1
        while k < 6:
            us = us * 10
            k = k + 1
    return (comps[0], comps[1], comps[2], us)

class __DtTimeParse:
    """A parsed ISO time (Python's `_parse_isoformat_time`'s results).

    hour, minute, second, microsecond: the fields (hour 24 made 0).
    offset: the UTC offset in seconds, or None.
    next_day: the text said 24:00, the next day's midnight.
    """
    hour: int
    minute: int
    second: int
    microsecond: int
    offset: Option[int]
    next_day: bool

def __dt_parse_time(s: str) -> __DtTimeParse throws ValueError:
    """The fields of an ISO time with an optional offset:
    `HH[:MM[:SS[.f...]]][Z|±HH[:MM[:SS[.f...]]]]` (Python's
    `_parse_isoformat_time`, then its checks).

    s: the text.
    returns: the parsed time, checked.
    throws ValueError: not that form ("Invalid isoformat string" to be
        replaced by the caller's message), or a field or the offset out
        of range (Python's message, kept).
    """
    var n = len(s)
    if n < 2 or not __dt_is_ascii(s):
        raise ValueError("Invalid isoformat string")
    var tz = s.find("-") + 1
    if tz == 0:
        tz = s.find("+") + 1
    if tz == 0:
        tz = s.find("Z") + 1
    var body = s
    if tz > 0:
        body = s.slice(0, tz - 1)
    var c = __dt_parse_hms(body)
    var hour = c[0]
    var next_day = false
    var bad_24 = false
    if hour == 24:
        if c[1] == 0 and c[2] == 0 and c[3] == 0:
            hour = 0
            next_day = true
        else:
            bad_24 = true
    var offset: Option[int] = None
    if tz == n and s[n - 1] == 'Z':
        offset = Some(0)
    elif tz > 0:
        var tzs = s.slice(tz, n)
        var tn = len(tzs)
        if tn == 0 or tn == 1 or tn == 3 or s[tz - 1] == 'Z':
            raise ValueError("Invalid isoformat string")
        var o = __dt_parse_hms(tzs)
        if o[0] != 0 or o[1] != 0 or o[2] != 0 or o[3] != 0:
            __dt_check_time(o[0], o[1], o[2], o[3])
            if o[3] != 0:
                raise ValueError(
                    "std.datetime: a UTC offset with a fraction of a second is not supported",
                )
            var secs = o[0] * 3600 + o[1] * 60 + o[2]
            if s[tz - 1] == '-':
                secs = -secs
            offset = Some(secs)
        else:
            offset = Some(0)
    if bad_24:
        raise ValueError("minute, second, and microsecond must be 0 when hour is 24")
    __dt_check_time(hour, c[1], c[2], c[3])
    return __DtTimeParse(hour, c[1], c[2], c[3], offset, next_day)

def __dt_invalid(s: str) -> str:
    """Python's message for a text fromisoformat does not read.

    s: the text.
    returns: `Invalid isoformat string: '...'`.
    """
    return "Invalid isoformat string: " + __dt_quote(s)

def date_fromisoformat(s: str) -> Date throws ValueError:
    """The date an ISO 8601 text spells (Python 3.11+'s
    date.fromisoformat): `2019-12-04`, `20191204`, `2021-W01-1`.

    s: the text.
    returns: the date.
    throws ValueError: another form (`Invalid isoformat string: '...'`)
        or a field out of its range (Python's message).
    """
    if not __dt_is_ascii(s):
        raise ValueError("Argument must be an ASCII str")
    var n = len(s)
    if n != 7 and n != 8 and n != 10:
        raise ValueError(__dt_invalid(s))
    var f = try __dt_parse_date(s) except (-1, 0, 0)
    if f[0] < 0:
        raise ValueError(__dt_invalid(s))
    return make_date(f[0], f[1], f[2])

def time_fromisoformat(s: str) -> Time throws ValueError:
    """The time an ISO 8601 text spells (Python 3.11+'s
    time.fromisoformat): `04:23:01`, `T042301`, `04:23:01.000384`,
    `04:23:01+04:00`, `04:23:01Z`; `24:00` is midnight.

    s: the text.
    returns: the time.
    throws ValueError: another form (`Invalid isoformat string: '...'`)
        or a field out of its range (Python's message).
    """
    var t = s
    if len(t) > 0 and t[0] == 'T':
        t = t.slice(1, len(t))
    var p = __dt_parse_time_or(t, s)
    return Time(p.hour, p.minute, p.second, p.microsecond, p.offset)

def __dt_parse_time_or(t: str, whole: str) -> __DtTimeParse throws ValueError:
    """Parse an ISO time, a malformed text reported with Python's message
    for the whole input.

    t: the time's text.
    whole: the text the caller was given.
    returns: the parsed time.
    throws ValueError: as `__dt_parse_time`, a malformed text as
        `Invalid isoformat string: '<whole>'`.
    """
    try:
        return __dt_parse_time(t)
    except ValueError as e:
        var m = e.message()
        if m.starts_with("Invalid") or m.starts_with("Non-digit") or m.starts_with("Inconsistent"):
            raise ValueError(__dt_invalid(whole))
        raise ValueError(m)

def datetime_fromisoformat(s: str) -> DateTime throws ValueError:
    """The datetime an ISO 8601 text spells (Python 3.11+'s
    datetime.fromisoformat): a date form of date_fromisoformat, then
    optionally any one character and a time form of time_fromisoformat
    (`2011-11-04T00:05:23Z`, `2011-11-04 00:05:23.283+00:00`,
    `20111104T000523`, `2011-W01-2T00:05:23.283`); `T24:00` is the next
    day's midnight.

    s: the text.
    returns: the datetime.
    throws ValueError: another form (`Invalid isoformat string: '...'`)
        or a field out of its range (Python's message).
    """
    if len(s) < 7 or not __dt_is_ascii(s):
        raise ValueError(__dt_invalid(s))
    var at = try __dt_date_separator(s) except -1
    if at < 0:
        raise ValueError(__dt_invalid(s))
    var f = try __dt_parse_date(s.slice(0, at)) except (-1, 0, 0)
    if f[0] < 0:
        raise ValueError(__dt_invalid(s))
    var year = f[0]
    var month = f[1]
    var day = f[2]
    var ts = ""
    if at + 1 <= len(s):
        ts = s.slice(at + 1, len(s))
    if at < len(s) and ts == "":
        raise ValueError(__dt_invalid(s))
    var p = __DtTimeParse(0, 0, 0, 0, None, false)
    if ts != "":
        p = __dt_parse_time_or(ts, s)
    if (
        p.next_day
        and month >= 1
        and month <= 12
        and day >= 1
        and day <= __dt_days_in_month(year, month)
    ):
        day = day + 1
        if day > __dt_days_in_month(year, month):
            day = 1
            month = month + 1
            if month > 12:
                month = 1
                year = year + 1
    return make_datetime(year, month, day, p.hour, p.minute, p.second, p.microsecond, p.offset)
