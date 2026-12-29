"""Standard input that cannot be read, each way a program reads it."""

def main():
    """Read it as the argument says."""
    way = argv()[0]
    if way == "read_line":
        print(read_line())
        print(read_line())
    elif way == "file":
        print(stdin().read_line())
        print(stdin().lines())
        print(stdin().read())
    elif way == "loop":
        for line in stdin():
            print(line)
        print("the end")
    else:
        print([line for line in stdin()])
