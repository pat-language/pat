# Shows: f-string format specs (width, alignment, fill, precision, grouping, percent, sign, hex) and format(x, spec).
"""Print an aligned receipt from `item;quantity;unit_price` lines on stdin."""

def rule(width: int) -> str:
    """A horizontal line.

    width: its length.
    returns: `width` dashes.
    """
    return "-" * width

def main() throws IoError:
    """Read the items and print the receipt.

    throws IoError: stdin cannot be read.
    """
    var names: list[str] = []
    var qtys: list[int] = []
    var prices: list[float] = []
    for line in open("/dev/stdin", "r")?.lines()?:
        f = line.split(";")
        if len(f) != 3:
            continue
        names.append(f[0])
        qtys.append(f[1].parse_int().unwrap_or(0))
        prices.append(f[2].parse_float().unwrap_or(0.0))
    width = 44
    print(format("RECEIPT", "^44"))
    print(rule(width))
    print(
        format("item", "<20") + format("qty", ">6") + format("price", ">9") + format("total", ">9"),
    )
    var subtotal = 0.0
    for i in range(len(names)):
        line_total = qtys[i] * prices[i]
        subtotal += line_total
        print(f"{names[i]:<20}{qtys[i]:>6}{prices[i]:>9.2f}{line_total:>9.2f}")
    print(rule(width))
    tax_rate = 0.085
    tax = subtotal * tax_rate
    label = "tax " + format(tax_rate, ".1%")
    total_label = "TOTAL"
    print(format("subtotal", "<35") + f"{subtotal:>9,.2f}")
    print(f"{label:<35}{tax:>9,.2f}")
    print(f"{total_label:*<35}{subtotal + tax:>9,.2f}")
    count = sum(qtys)
    print(f"items: {count:03d}  change: {-3.5:+.2f}  ref: {count * 4099:#x}  {1234567.891:,.1f}")
