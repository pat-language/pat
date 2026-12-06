# Shows: ownership in practice: move into containers, .clone(), a `var` parameter, mutating through dict[k], `for x in move xs`.
"""Accept room bookings `ROOM START END WHO` (minutes) in order; reject overlaps; print each room's schedule."""

@clone
class Booking:
    """One reservation.

    who: the person.
    start: the first minute.
    end: the minute after the last.
    """
    who: str
    start: int
    end: int

    def overlaps(self, other: Booking) -> bool:
        """Whether two bookings share a minute.

        other: the other booking.
        returns: true when they intersect.
        """
        return self.start < other.end and other.start < self.end

def try_book(rooms: var dict[str, list[Booking]], room: str, b: own Booking) -> Option[Booking]:
    """Add a booking to its room unless it overlaps one already there.

    rooms: the schedule, changed in place.
    room: the room's name.
    b: the booking, taken over.
    returns: None when accepted, Some(the booking) when rejected.
    """
    if room not in rooms:
        rooms.set(room, [])
    for other in rooms[room]:
        if other.overlaps(b):
            return Some(move b)
    rooms[room].append(move b)
    return None

def hhmm(minute: int) -> str:
    """A minute of the day as `HH:MM`.

    minute: minutes since midnight.
    returns: the clock time.
    """
    return f"{minute // 60:02d}:{minute % 60:02d}"

def main() throws IoError:
    """Read the requests, book them, print the schedules and the rejections.

    throws IoError: stdin cannot be read.
    """
    var rooms: dict[str, list[Booking]] = {}
    var rejected: list[Booking] = []
    for line in open("/dev/stdin", "r")?.lines()?:
        f = line.split(" ")
        if len(f) != 4:
            continue
        b = Booking(f[3], f[1].parse_int().unwrap_or(0), f[2].parse_int().unwrap_or(0))
        match try_book(rooms, f[0], move b):
            case Some(r):
                rejected.append(r)
            case None:
                pass
    for room in sorted(rooms.keys()):
        print(f"{room}:")
        for b in sorted(rooms[room], key = lambda b: b.start):
            print(f"  {hhmm(b.start)}-{hhmm(b.end)} {b.who}")
    var log: list[str] = []
    for b in move rejected:
        log.append(f"{b.who} ({hhmm(b.start)})")
    print(f"rejected: {len(log)}")
    if len(log) > 0:
        print("  " + ", ".join(log))
