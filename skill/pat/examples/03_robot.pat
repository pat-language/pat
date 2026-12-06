# Shows: a class with fields and `var self` methods, an enum with payloads, match, Display.
"""Drive a robot on a grid with commands from stdin; print its final state and path length."""

enum Command:
    """One instruction.

    Forward: move this many cells ahead.
    Turn: turn left ('L') or right ('R').
    Report: print the current state.
    """
    Forward(int)
    Turn(char)
    Report

class Robot:
    """A robot on an unbounded grid.

    x: the column.
    y: the row, growing northward.
    heading: 0 north, 1 east, 2 south, 3 west.
    walked: the cells moved so far.
    """
    x: int = 0
    y: int = 0
    heading: int = 0
    walked: int = 0

    def turn(var self, side: char):
        """Turn a quarter left or right.

        side: 'L' or 'R'.
        """
        step = 1 if side == 'R' else 3
        self.heading = (self.heading + step) % 4

    def forward(var self, n: int):
        """Move n cells in the current heading.

        n: the number of cells.
        """
        dx = [0, 1, 0, -1]
        dy = [1, 0, -1, 0]
        self.x += dx[self.heading] * n
        self.y += dy[self.heading] * n
        self.walked += n

    @trait(Display)
    def fmt(self) -> str:
        """The state, as print and f-strings show it.

        returns: `(x, y) facing D`.
        """
        names = "NESW"
        return f"({self.x}, {self.y}) facing {names[self.heading]}"

def parse(word: str) -> Option[Command]:
    """Read one command word: `F3`, `L`, `R` or `?`.

    word: the word.
    returns: the command, None when the word is not one.
    """
    if word == "?":
        return Some(Report)
    if word == "L" or word == "R":
        return Some(Turn(word[0]))
    if len(word) > 1 and word[0] == 'F':
        return word[1:].parse_int().map(lambda n: Forward(n))
    return None

def main() throws IoError:
    """Run every command on stdin.

    throws IoError: stdin cannot be read.
    """
    var robot = Robot()
    for line in open("/dev/stdin", "r")?.lines()?:
        for word in line.split(" "):
            if word == "":
                continue
            match parse(word):
                case Some(Forward(n)):
                    robot.forward(n)
                case Some(Turn(side)):
                    robot.turn(side)
                case Some(Report):
                    print(robot)
                case None:
                    eprint(f"skipping unknown command '{word}'")
    print(f"final {robot}, walked {robot.walked}")
