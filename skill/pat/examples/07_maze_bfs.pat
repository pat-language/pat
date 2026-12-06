# Shows: a 2D grid as list[list[char]], BFS with a list as a queue, cells as int ids, joining chars into a row.
"""Find a shortest path from S to E in a maze on stdin (`#` walls); draw it with `*` and print its length."""

def main() throws IoError:
    """Read the maze, search it breadth-first, print the result.

    throws IoError: stdin cannot be read.
    """
    var grid: list[list[char]] = []
    for line in open("/dev/stdin", "r")?.lines()?:
        if line != "":
            grid.append(list(line))
    rows = len(grid)
    cols = len(grid[0])
    var start = -1
    var goal = -1
    for r in range(rows):
        for c in range(cols):
            if grid[r][c] == 'S':
                start = r * cols + c
            elif grid[r][c] == 'E':
                goal = r * cols + c
    # prev[id]: the cell the search came from, -1 while unreached (id = row * cols + col).
    var prev = [-1] * (rows * cols)
    prev[start] = start
    var queue = [start]
    var head = 0
    dr = [-1, 1, 0, 0]
    dc = [0, 0, -1, 1]
    while head < len(queue):
        cell = queue[head]
        head += 1
        if cell == goal:
            break
        for k in range(4):
            r = cell // cols + dr[k]
            c = cell % cols + dc[k]
            if r < 0 or r >= rows or c < 0 or c >= cols:
                continue
            next = r * cols + c
            if grid[r][c] == '#' or prev[next] != -1:
                continue
            prev[next] = cell
            queue.append(next)
    if prev[goal] == -1:
        print("no path")
        exit(1)
    var steps = 1
    var at = prev[goal]
    while at != start:
        grid[at // cols][at % cols] = '*'
        at = prev[at]
        steps += 1
    for row in grid:
        print("".join([str(ch) for ch in row]))
    print(f"length {steps}")
