"""Loops over lists and dicts: elements of every kind, tuples unpacked,

a dict's pairs, keys and values read in place, `len`, `swap` and `sort` (counted
loops over the runtime library's reads in the compiled modes).
"""

def main():
    """Loop over every kind of collection."""
    var nums = [3, 1, 4, 1, 5]
    var total = 0
    for n in nums:
        total += n
    var words = ["pear", "fig", "apple"]
    var joined = ""
    for w in words:
        joined = joined + w[0:1]
    var grid = [[1, 2], [3], []]
    var cells = 0
    for row in grid:
        cells += len(row)
    var pairs = [(1, "one"), (2, "two"), (3, "three")]
    var names = ""
    for k, name in pairs:
        names = names + str(k) + name
    var points = [(1.5, 2.5), (0.5, -1.0)]
    var sum_x = 0.0
    for p in points:
        sum_x += p[0]
    print(total, joined, cells, names, sum_x, len(nums), nums.len(), len(words), len("héllo"))
    var ages = {"ann": 31, "bob": 27, "cy": 45}
    var oldest = ""
    var best = 0
    for kv in ages.items():
        if kv[1] > best:
            best = kv[1]
            oldest = kv[0]
    var who = ""
    for name, age in ages.items():
        who = who + name + str(age)
    var keys = ""
    for k in ages.keys():
        keys = keys + k
    var sum_ages = 0
    for a in ages.values():
        sum_ages += a
    var count = 0
    for k in ages:
        count += len(k)
    print(oldest, best, who, keys, sum_ages, count, len(ages))
    var tags = {"x", "y"}
    print(len(tags))
    var order = [5, 3, 9]
    order.swap(0, 2)
    order.swap(-1, 1)
    var labels = ["a", "b", "c"]
    labels.swap(0, 2)
    print(order, labels)
    var heights = [1.75, 1.6, 1.82, 1.6]
    heights.sort()
    labels.sort()
    var codes: list[uint8] = [uint8(200), uint8(7), uint8(42)]
    codes.sort()
    print(heights, labels, codes)
    var lists = {"n": [1, 2], "m": [3]}
    for key, value in lists.items():
        print(key, value, len(value))
