"""Match arms that end in a return or a raise move nothing after the match."""

class Opts:
    """Options.

    n: a number.
    """
    n: int

class Bad:
    """An error.

    why: the reason.
    """
    why: str

    @trait(Error)
    def message(self) -> str:
        """The reason.

        returns: why.
        """
        return self.why

def take(o: own Opts) -> int:
    """Take the options.

    o: the options.
    returns: their number.
    """
    return o.n

def returns(x: Option[int], o: own Opts) -> int:
    """An arm that returns.

    x: maybe a number.
    o: the options.
    returns: a number.
    """
    match x:
        case Some(v):
            return take(o) + v
        case None:
            pass
    return take(o)

def raises(x: Option[int], o: own Opts) -> int throws Bad:
    """An arm that raises.

    x: maybe a number.
    o: the options.
    returns: a number.
    throws Bad: when x is None.
    """
    match x:
        case None:
            var n = take(o)
            raise Bad(f"none {n}")
        case Some(v):
            pass
    return take(o)

def nested(x: Option[int], y: Option[int], o: own Opts) -> int:
    """A match inside an arm, each of its arms returning.

    x: maybe a number.
    y: maybe another.
    o: the options.
    returns: a number.
    """
    match x:
        case Some(v):
            match y:
                case Some(w):
                    return take(o) + v + w
                case None:
                    return take(o) + v
        case None:
            pass
    return take(o)

def guarded(x: Option[int], o: own Opts) -> int:
    """An arm with a guard.

    x: maybe a number.
    o: the options.
    returns: a number.
    """
    match x:
        case Some(v) if v > 10:
            return take(o) * 100
        case Some(v):
            pass
        case None:
            return 0
    return take(o)

def wildcard(x: int, o: own Opts) -> int throws Bad:
    """`case _` going on, the other arms returning.

    x: a number.
    o: the options.
    returns: a number.
    throws Bad: when x is 1.
    """
    match x:
        case 0:
            return take(o)
        case 1:
            raise Bad("one")
        case _:
            pass
    return take(o) + x

def looped(o: own Opts) -> int:
    """A move before a `break` in an arm.

    o: the options.
    returns: a number.
    """
    var t = 0
    for i in range(5):
        match i:
            case 3:
                t += take(o)
                break
            case _:
                t += i
    return t

def main():
    """Run each."""
    print(returns(Some(1), Opts(2)), returns(None, Opts(3)))
    try:
        print(raises(Some(1), Opts(4)))
        print(raises(None, Opts(5)))
    except Bad as e:
        print(e.message())
    print(
        nested(Some(1), Some(2), Opts(6)),
        nested(Some(1), None, Opts(7)),
        nested(None, None, Opts(8)),
    )
    print(guarded(Some(11), Opts(9)), guarded(Some(1), Opts(10)), guarded(None, Opts(11)))
    try:
        print(wildcard(0, Opts(12)), wildcard(7, Opts(13)))
        print(wildcard(1, Opts(14)))
    except Bad as e:
        print(e.message())
    print(looped(Opts(15)))
