"""Pystone, a port of Python's pystone.py (Dhrystone 1.1) to pat.

A runtime-overhead microbenchmark: integer arithmetic, small calls,
record fields, module globals, 1-D and 2-D list indexing, char and
string comparisons. Not a measure of real-world speed.

Differences from pystone.py, each forced by ownership:
- Python aliases records freely (PtrGlb.PtrComp and NextRecord are the
same object; Proc1 receives PtrGlb and also reads the global). Here
NextRecord is an owned local, moved into PtrGlb.PtrComp at the end
of Proc1. The pointer stores that Python makes and then discards
(NextRecord.PtrComp = ..., cleared to None before returning) are
dropped, and Proc1/Proc3 work on the global directly. The final
state is identical: checked against pystone.py with a Python mirror
of this structure.
- Record.copy() leaves PtrComp empty: the only caller overwrites it
before reading it.

Timing follows pystone.py: perf_counter() around the benchmark loop,
minus an empty loop of the same length. The first two output lines are
the score; the others are the final state, a correctness check.

Expected state with LOOPS = 50_000 (from pystone.py; Array2Glob[8][7]
is LOOPS + 10):
locals (7, 39, 9, 2)
IntGlob 5 BoolGlob true Char1Glob A Char2Glob B
Array1Glob[8] 7 Array2Glob[8][7] 50010
PtrGlb 1 3 17 DHRYSTONE PROGRAM, SOME STRING
PtrGlb.PtrComp 1 2 18 DHRYSTONE PROGRAM, SOME STRING
"""

from std.time import perf_counter

LOOPS = 50_000

Ident1 = 1
Ident2 = 2
Ident3 = 3
Ident4 = 4
Ident5 = 5

class Record:
    """A Dhrystone record.

    PtrComp: the next record, if any.
    Discr: the discriminant, an Ident value.
    EnumComp: an Ident value.
    IntComp: an integer component.
    StringComp: a string component.
    """
    PtrComp: Option[Record]
    Discr: int
    EnumComp: int
    IntComp: int
    StringComp: str

    def copy(self) -> Record:
        """A copy of this record without its link.

        string components, and no PtrComp.

        returns: a new record with the same discriminant, enum, integer and
        """
        return Record(None, self.Discr, self.EnumComp, self.IntComp, self.StringComp.clone())

var IntGlob = 0
var BoolGlob = false
var Char1Glob = ' '
var Char2Glob = ' '
var Array1Glob: list[int] = [0 for i in range(51)]
var Array2Glob: list[list[int]] = [[0 for j in range(51)] for i in range(51)]
var PtrGlb = Record(None, 0, 0, 0, "")

def Proc0(loops: int) -> tuple[float, int, int, int, int]:
    """The benchmark's main loop.

    then the final IntLoc1, IntLoc2, IntLoc3 and EnumLoc, for checking.

    loops: the number of passes.
    returns: the benchmark time in seconds (empty-loop time subtracted),
    """
    var starttime = perf_counter()
    for i in range(loops):
        pass
    nulltime = perf_counter() - starttime

    PtrGlb.PtrComp = Some(Record(None, 0, 0, 0, ""))
    PtrGlb.Discr = Ident1
    PtrGlb.EnumComp = Ident3
    PtrGlb.IntComp = 40
    PtrGlb.StringComp = "DHRYSTONE PROGRAM, SOME STRING"
    String1Loc = "DHRYSTONE PROGRAM, 1'ST STRING"
    Array2Glob[8][7] = 10

    var IntLoc1 = 0
    var IntLoc2 = 0
    var IntLoc3 = 0
    var EnumLoc = 0
    starttime = perf_counter()
    for i in range(loops):
        Proc5()
        Proc4()
        IntLoc1 = 2
        IntLoc2 = 3
        String2Loc = "DHRYSTONE PROGRAM, 2'ND STRING"
        EnumLoc = Ident2
        BoolGlob = not Func2(String1Loc, String2Loc)
        while IntLoc1 < IntLoc2:
            IntLoc3 = 5 * IntLoc1 - IntLoc2
            IntLoc3 = Proc7(IntLoc1, IntLoc2)
            IntLoc1 = IntLoc1 + 1
        Proc8(Array1Glob, Array2Glob, IntLoc1, IntLoc3)
        Proc1()
        var CharIndex = 'A'
        while CharIndex <= Char2Glob:
            if EnumLoc == Func1(CharIndex, 'C'):
                EnumLoc = Proc6(Ident1)
            CharIndex = char(int(CharIndex) + 1)
        IntLoc3 = IntLoc2 * IntLoc1
        IntLoc2 = IntLoc3 / IntLoc1
        IntLoc2 = 7 * (IntLoc3 - IntLoc2) - IntLoc1
        IntLoc1 = Proc2(IntLoc1)
    benchtime = perf_counter() - starttime - nulltime
    return (benchtime, IntLoc1, IntLoc2, IntLoc3, EnumLoc)

def Proc1():
    """Copy the global record into a new one, update both, and link them."""
    var NextRecord = PtrGlb.copy()
    PtrGlb.IntComp = 5
    NextRecord.IntComp = PtrGlb.IntComp
    Proc3()
    if NextRecord.Discr == Ident1:
        NextRecord.IntComp = 6
        NextRecord.EnumComp = Proc6(PtrGlb.EnumComp)
        NextRecord.IntComp = Proc7(NextRecord.IntComp, 10)
    else:
        PtrGlb = NextRecord.copy()
    PtrGlb.PtrComp = Some(move NextRecord)

def Proc2(IntParIO: int) -> int:
    """Dhrystone Proc2.

    IntParIO: the input value.
    returns: the updated value.
    """
    var IntLoc = IntParIO + 10
    var Result = IntParIO
    var EnumLoc = 0
    while true:
        if Char1Glob == 'A':
            IntLoc = IntLoc - 1
            Result = IntLoc - IntGlob
            EnumLoc = Ident1
        if EnumLoc == Ident1:
            break
    return Result

def Proc3():
    """Update the global record's integer component."""
    PtrGlb.IntComp = Proc7(10, IntGlob)

def Proc4():
    """Dhrystone Proc4: a boolean computation, then set Char2Glob."""
    var BoolLoc = Char1Glob == 'A'
    BoolLoc = BoolLoc or BoolGlob
    Char2Glob = 'B'

def Proc5():
    """Dhrystone Proc5: reset Char1Glob and BoolGlob."""
    Char1Glob = 'A'
    BoolGlob = false

def Proc6(EnumParIn: int) -> int:
    """Dhrystone Proc6.

    EnumParIn: an Ident value.
    returns: the Ident value it maps to.
    """
    var EnumParOut = EnumParIn
    if not Func3(EnumParIn):
        EnumParOut = Ident4
    if EnumParIn == Ident1:
        EnumParOut = Ident1
    elif EnumParIn == Ident2:
        if IntGlob > 100:
            EnumParOut = Ident1
        else:
            EnumParOut = Ident4
    elif EnumParIn == Ident3:
        EnumParOut = Ident2
    elif EnumParIn == Ident4:
        pass
    elif EnumParIn == Ident5:
        EnumParOut = Ident3
    return EnumParOut

def Proc7(IntParI1: int, IntParI2: int) -> int:
    """Dhrystone Proc7.

    IntParI1: the first operand.
    IntParI2: the second operand.
    returns: IntParI2 + IntParI1 + 2.
    """
    IntLoc = IntParI1 + 2
    return IntParI2 + IntLoc

def Proc8(Array1Par: var list[int], Array2Par: var list[list[int]], IntParI1: int, IntParI2: int):
    """Dhrystone Proc8: index and update the two arrays.

    Array1Par: the 1-D array, updated.
    Array2Par: the 2-D array, updated.
    IntParI1: the base index (minus 5).
    IntParI2: the value stored at the base index.
    """
    IntLoc = IntParI1 + 5
    Array1Par[IntLoc] = IntParI2
    Array1Par[IntLoc + 1] = Array1Par[IntLoc]
    Array1Par[IntLoc + 30] = IntLoc
    for IntIndex in range(IntLoc, IntLoc + 2):
        Array2Par[IntLoc][IntIndex] = IntLoc
    Array2Par[IntLoc][IntLoc - 1] = Array2Par[IntLoc][IntLoc - 1] + 1
    Array2Par[IntLoc + 20][IntLoc] = Array1Par[IntLoc]
    IntGlob = 5

def Func1(CharPar1: char, CharPar2: char) -> int:
    """Dhrystone Func1.

    CharPar1: the first char.
    CharPar2: the second char.
    returns: Ident1 if they differ, else Ident2.
    """
    CharLoc1 = CharPar1
    CharLoc2 = CharLoc1
    if CharLoc2 != CharPar2:
        return Ident1
    else:
        return Ident2

def Func2(StrParI1: str, StrParI2: str) -> bool:
    """Dhrystone Func2.

    StrParI1: the first string.
    StrParI2: the second string.
    returns: whether StrParI1 sorts after StrParI2 (the 'X' case never occurs).
    """
    var IntLoc = 1
    var CharLoc = ' '
    while IntLoc <= 1:
        if Func1(StrParI1[IntLoc], StrParI2[IntLoc + 1]) == Ident1:
            CharLoc = 'A'
            IntLoc = IntLoc + 1
    if CharLoc >= 'W' and CharLoc <= 'Z':
        IntLoc = 7
    if CharLoc == 'X':
        return true
    else:
        if StrParI1 > StrParI2:
            IntLoc = IntLoc + 7
            return true
        else:
            return false

def Func3(EnumParIn: int) -> bool:
    """Dhrystone Func3.

    EnumParIn: an Ident value.
    returns: whether it is Ident3.
    """
    EnumLoc = EnumParIn
    if EnumLoc == Ident3:
        return true
    return false

def main():
    """Run the benchmark, print the score, then the final state for checking."""
    match Proc0(LOOPS):
        case (benchtime, IntLoc1, IntLoc2, IntLoc3, EnumLoc):
            var stones = 0.0
            if benchtime != 0.0:
                stones = float(LOOPS) / benchtime
            print(f"Pystone(1.2) time for {LOOPS} passes = {benchtime}")
            print(f"This machine benchmarks at {stones} pystones/second")
            print("locals", (IntLoc1, IntLoc2, IntLoc3, EnumLoc))
    print("IntGlob", IntGlob, "BoolGlob", BoolGlob, "Char1Glob", Char1Glob, "Char2Glob", Char2Glob)
    print("Array1Glob[8]", Array1Glob[8], "Array2Glob[8][7]", Array2Glob[8][7])
    print("PtrGlb", PtrGlb.Discr, PtrGlb.EnumComp, PtrGlb.IntComp, PtrGlb.StringComp)
    match PtrGlb.PtrComp:
        case Some(n):
            print("PtrGlb.PtrComp", n.Discr, n.EnumComp, n.IntComp, n.StringComp)
        case None:
            print("PtrGlb.PtrComp none")
