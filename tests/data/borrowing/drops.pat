"""A store into a place whose holder goes during the store: the old
value's drop empties the list or the dict that holds the receiver. The
receiver and the new value are held for the statement, as the compiled
modes hold them: the receiver goes after the store, then the new value,
each dropped once. The places: a field of a list's element
(`pool[0].tag = ...`), of a dict's, of a field's
(`holders[0].node.tag = ...`), an element of a list in a list
(`rows[0][0] = ...`), a dict's value, a call's result."""

class Node:
    """An element of the pool.

    tag: its label.
    n: a count.
    """
    tag: Tag
    n: int

class Holder:
    """A holder of a node.

    node: the node.
    """
    node: Node

var pool: list[Node] = []
var reg: dict[int, Node] = {}
var holders: list[Holder] = []
var rows: list[list[Tag]] = []
var table: dict[int, Tag] = {}

class Tag:
    """A label that says when it goes; "a" empties what its trigger names.

    name: the label.
    """
    name: str

    def drop(own self):
        """Say it goes."""
        print(f"drop {self.name}")
        if self.name == "a":
            pool.clear()
            print(f"cleared pool {len(pool)}")
        if self.name == "ra":
            reg.clear()
            print(f"cleared reg {len(reg)}")
        if self.name == "ha":
            holders.clear()
            print(f"cleared holders {len(holders)}")
        if self.name == "la":
            rows.clear()
            print(f"cleared rows {len(rows)}")
        if self.name == "da":
            table.clear()
            print(f"cleared table {len(table)}")

def make(name: str) -> Node:
    """A fresh node.

    name: its tag's name.
    returns: the node.
    """
    return Node(Tag(name), 1)

def main():
    """Store into a place whose holder goes during the store."""
    pool.append(Node(Tag("a"), 1))
    pool[0].tag = Tag("b")
    print(len(pool))
    reg[1] = Node(Tag("ra"), 1)
    reg[1].tag = Tag("rb")
    print(len(reg))
    holders.append(Holder(Node(Tag("ha"), 1)))
    holders[0].node.tag = Tag("hb")
    print(len(holders))
    rows.append([Tag("la"), Tag("lx")])
    rows[0][0] = Tag("lb")
    print(len(rows))
    table[1] = Tag("da")
    table[1] = Tag("db")
    print(len(table))
    make("t").tag = Tag("t2")
    print("end")
