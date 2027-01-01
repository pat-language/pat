# names: __BIGNUM_MOST_BITS __BIGNUM_ONE __BIGNUM_FIRST __BignumField __bignum_leading_zeros __bignum_bit_length __bignum_new_field
"""Large numbers modulo an odd one, up to 8192 bits: what checking a signature asks for.

Everything here is for public numbers, those of a key and of a signature: the time that a
calculation takes, and the memory that it reads, follow the numbers. A secret has no place
in this module.

A `__BignumField` holds its modulus and some numbers below it, each in a place that has a number, as
registers have. The calculations go from place to place, and the result may take the place
of what it comes from. A product is Montgomery's: `multiply` gives a b / R, R being the
power of two after the highest word. So the numbers to multiply are first multiplied by R
(`enter`): then the products keep the R (`leave` takes it off).

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

# the most bits of a modulus
__BIGNUM_MOST_BITS = 8192

# the places that a field fills itself: the modulus, 1, R (the 1 of Montgomery's products)
# and R^2, each but the first below the modulus
__BIGNUM_MODULUS = 0
__BIGNUM_PLAIN_ONE = 1
__BIGNUM_ONE = 2
__BIGNUM_SQUARE = 3
# the first place that is its user's
__BIGNUM_FIRST = 4

class __BignumField:
    """Numbers below an odd modulus; only `__bignum_new_field` makes one that has places.

    count: the 64-bit words of each of them.
    size: the bytes of the modulus.
    places: how many numbers it holds, its own four included.
    room: the numbers, their lowest word first, then `count` words to calculate in.
    inverse: -1 / modulus modulo 2^64.
    """
    private count: int = 0
    private size: int = 0
    private places: int = 0
    private room: ptr[uint64] = null()
    private inverse: uint64 = 0

    def drop(own self):
        """Give the memory back."""
        unsafe:
            self.room.free()

    def check(self, place: int):
        """Stop a program that uses a place that is not there: a mistake in its source.

        place: the place.
        """
        assert place >= 0 and place < self.places, "no such place in the field"

    def words(self, place: int) -> ptr[uint64]:
        """Where a number is.

        place: its place.
        returns: the address of its lowest word.
        """
        self.check(place)
        unsafe:
            return self.room.offset(place * self.count)

    def clear(var self, place: int):
        """Make a number 0.

        place: its place.
        """
        o = self.words(place)
        unsafe:
            for i in range(self.count):
                o[i] = 0

    def copy(var self, to: int, place: int):
        """Copy a number.

        to: the place of the copy.
        place: the number's.
        """
        o = self.words(to)
        a = self.words(place)
        unsafe:
            for i in range(self.count):
                o[i] = a[i]

    def is_zero(self, place: int) -> bool:
        """Is a number 0?

        place: its place.
        returns: whether it is.
        """
        a = self.words(place)
        unsafe:
            for i in range(self.count):
                if a[i] != 0:
                    return false
        return true

    def compare(self, a: int, b: int) -> int:
        """Compare two numbers.

        a: the place of the first.
        b: the place of the second.
        returns: -1, 0 or 1, as the first is below, equal or above.
        """
        x = self.words(a)
        y = self.words(b)
        unsafe:
            for i in range(self.count - 1, -1, -1):
                if x[i] != y[i]:
                    return -1 if x[i] < y[i] else 1
        return 0

    def take_modulus(var self, place: int) -> uint64:
        """Take the modulus off a number, modulo R.

        place: the number's place.
        returns: 1 when the number was below the modulus, or else 0.
        """
        o = self.words(place)
        m = self.words(__BIGNUM_MODULUS)
        var borrow: uint64 = 0
        unsafe:
            for i in range(self.count):
                x = o[i]
                less = x.wrapping_sub(m[i])
                under = __bignum_below(x, m[i])
                o[i] = less.wrapping_sub(borrow)
                borrow = under | __bignum_below(less, borrow)
        return borrow

    def add(var self, to: int, a: int, b: int):
        """Add two numbers.

        to: the place of the sum.
        a: the place of the first.
        b: the place of the second.
        """
        o = self.words(to)
        x = self.words(a)
        y = self.words(b)
        var carry: uint64 = 0
        unsafe:
            for i in range(self.count):
                w = y[i]
                part = x[i].wrapping_add(w)
                over = __bignum_below(part, w)
                sum = part.wrapping_add(carry)
                carry = over | __bignum_below(sum, carry)
                o[i] = sum
        if carry != 0 or self.compare(to, __BIGNUM_MODULUS) >= 0:
            self.take_modulus(to)

    def subtract(var self, to: int, a: int, b: int):
        """Subtract a number from another.

        to: the place of the difference.
        a: the place of the one that it is taken from.
        b: the place of the one that is taken.
        """
        o = self.words(to)
        x = self.words(a)
        y = self.words(b)
        m = self.words(__BIGNUM_MODULUS)
        var borrow: uint64 = 0
        unsafe:
            for i in range(self.count):
                u = x[i]
                v = y[i]
                less = u.wrapping_sub(v)
                under = __bignum_below(u, v)
                o[i] = less.wrapping_sub(borrow)
                borrow = under | __bignum_below(less, borrow)
            if borrow != 0:
                # below 0: the modulus is added, and its carry goes with the borrow
                var carry: uint64 = 0
                for i in range(self.count):
                    part = o[i].wrapping_add(m[i])
                    over = __bignum_below(part, m[i])
                    sum = part.wrapping_add(carry)
                    carry = over | __bignum_below(sum, carry)
                    o[i] = sum

    def multiply(var self, to: int, a: int, b: int):
        """Montgomery's product: a b / R.

        to: the place of the product.
        a: the place of the first number.
        b: the place of the second.
        """
        o = self.words(to)
        x = self.words(a)
        y = self.words(b)
        m = self.words(__BIGNUM_MODULUS)
        var high: uint64 = 0
        unsafe:
            t = self.room.offset(self.places * self.count)
            high = __bignum_product(t, x, y, m, self.inverse, self.count)
            for i in range(self.count):
                o[i] = t[i]
        # the product is below twice the modulus
        if high != 0 or self.compare(to, __BIGNUM_MODULUS) >= 0:
            self.take_modulus(to)

    def enter(var self, place: int):
        """Multiply a number by R, for the products to come.

        place: its place.
        """
        self.multiply(place, place, __BIGNUM_SQUARE)

    def leave(var self, place: int):
        """Divide a number by R, after the products.

        place: its place.
        """
        self.multiply(place, place, __BIGNUM_PLAIN_ONE)

    def power(var self, to: int, base: int, exponent: list[uint8]):
        """A power of a number, both with their R.

        to: the place of the power, another than the base's.
        base: the base's place.
        exponent: the exponent, its highest byte first. The time follows its length.
        """
        assert to != base, "a power needs a place of its own"
        self.copy(to, __BIGNUM_ONE)
        var started = false
        for byte in exponent:
            for shift in range(7, -1, -1):
                if started:
                    self.multiply(to, to, to)
                if (byte >> uint8(shift)) & 1 != 0:
                    self.multiply(to, to, base)
                    started = true

    def load(var self, place: int, bytes: list[uint8]) -> bool:
        """Read a number.

        place: where to put it.
        bytes: its bytes, the highest first; there may be zeros ahead.
        returns: false when it is not below the modulus; the place then holds 0.
        """
        if not self.read(place, bytes):
            return false
        if self.compare(place, __BIGNUM_MODULUS) >= 0:
            self.clear(place)
            return false
        return true

    def load_near(var self, place: int, bytes: list[uint8]) -> bool:
        """Read a number that may be the modulus or a little more, and reduce it.

        place: where to put it.
        bytes: its bytes, the highest first.
        returns: false when it is twice the modulus or more; the place then holds 0.
        """
        if not self.read(place, bytes):
            return false
        if self.compare(place, __BIGNUM_MODULUS) >= 0:
            self.take_modulus(place)
        if self.compare(place, __BIGNUM_MODULUS) >= 0:
            self.clear(place)
            return false
        return true

    def read(var self, place: int, bytes: list[uint8]) -> bool:
        """Read a number of any value below R.

        place: where to put it.
        bytes: its bytes, the highest first.
        returns: false when it is longer than the field's numbers; the place then holds 0.
        """
        self.clear(place)
        first = __bignum_leading_zeros(bytes)
        length = len(bytes) - first
        if length > 8 * self.count:
            return false
        o = self.words(place)
        unsafe:
            for i in range(length):
                byte = uint64(bytes[len(bytes) - 1 - i])
                o[i // 8] = o[i // 8] | (byte << uint64(8 * (i % 8)))
        return true

    def store(self, place: int) -> list[uint8]:
        """Write a number.

        place: its place.
        returns: its bytes, the highest first, as many as the modulus has.
        """
        a = self.words(place)
        var bytes: list[uint8] = []
        unsafe:
            for i in range(self.size - 1, -1, -1):
                bytes.append(uint8((a[i // 8] >> uint64(8 * (i % 8))) & 255))
        return bytes

@no_panic
@no_alloc
def __bignum_product(
    t: ptr[uint64],
    x: ptr[uint64],
    y: ptr[uint64],
    m: ptr[uint64],
    inverse: uint64,
    count: int,
) -> uint64:
    """x y / R modulo m, or that plus m: a word of x at a time, and as much of m as makes the
    lowest word 0, which is then left out.

    t: where the product goes, `count` words that none of the others has.
    x: a number below m.
    y: another.
    m: the modulus.
    inverse: -1 / m modulo 2^64.
    count: the words of each, 1 at least.
    returns: the product's word after the highest, 0 or 1.
    """
    var high: uint64 = 0
    unsafe:
        for j in range(count):
            t[j] = 0
        for i in range(count):
            w = x[i]
            var low = w.wrapping_mul(y[0])
            var sum = t[0].wrapping_add(low)
            # what goes to the next word, of the product by x's word and of the one by q
            var c = w.mul_high(y[0]).wrapping_add(__bignum_below(sum, low))
            q = sum.wrapping_mul(inverse)
            low = q.wrapping_mul(m[0])
            sum = sum.wrapping_add(low)
            var d = q.mul_high(m[0]).wrapping_add(__bignum_below(sum, low))
            for j in range(1, count):
                # a product and two words more fit in 128 bits: no carry is lost
                low = w.wrapping_mul(y[j])
                sum = t[j].wrapping_add(low)
                c1 = __bignum_below(sum, low)
                sum = sum.wrapping_add(c)
                c2 = __bignum_below(sum, c)
                c = w.mul_high(y[j]).wrapping_add(c1).wrapping_add(c2)
                low = q.wrapping_mul(m[j])
                sum = sum.wrapping_add(low)
                d1 = __bignum_below(sum, low)
                sum = sum.wrapping_add(d)
                d2 = __bignum_below(sum, d)
                d = q.mul_high(m[j]).wrapping_add(d1).wrapping_add(d2)
                t[j - 1] = sum
            sum = high.wrapping_add(c)
            high = __bignum_below(sum, c)
            sum = sum.wrapping_add(d)
            high = high.wrapping_add(__bignum_below(sum, d))
            t[count - 1] = sum
    return high

@no_panic
@no_alloc
def __bignum_below(a: uint64, b: uint64) -> uint64:
    """Is a word below another? After a sum, that is its carry.

    a: the word, or the sum of two.
    b: the other, or one of the two.
    returns: 1 when it is, or else 0.
    """
    return uint64(1) if a < b else uint64(0)

def __bignum_leading_zeros(bytes: list[uint8]) -> int:
    """How many zeros a number's bytes start with.

    bytes: the bytes, the highest first.
    returns: the count.
    """
    var count = 0
    while count < len(bytes) and bytes[count] == 0:
        count += 1
    return count

def __bignum_bit_length(bytes: list[uint8]) -> int:
    """How many bits a number has.

    bytes: its bytes, the highest first; there may be zeros ahead.
    returns: the count, 0 for 0.
    """
    first = __bignum_leading_zeros(bytes)
    if first == len(bytes):
        return 0
    return 8 * (len(bytes) - first) - bytes[first].leading_zeros()

@constructor(__BignumField)
def __bignum_make_field(count: int, size: int, places: int) -> __BignumField:
    """A field with zeros in all its places.

    count: the words of a number.
    size: the bytes of the modulus.
    places: how many numbers it holds.
    returns: the field.
    """
    var field = __BignumField()
    field.count = count
    field.size = size
    field.places = places
    unsafe:
        field.room = alloc(places * count + count)
    return field

def __bignum_new_field(modulus: list[uint8], places: int) -> Option[__BignumField]:
    """A field for the numbers below a modulus.

    modulus: its bytes, the highest first; there may be zeros ahead.
    places: how many numbers to hold, from the place __BIGNUM_FIRST on.
    returns: the field; None unless the modulus is odd, 3 or more, and of __BIGNUM_MOST_BITS
        bits at most.
    """
    bits = __bignum_bit_length(modulus)
    if bits < 2 or bits > __BIGNUM_MOST_BITS or modulus[-1] & 1 == 0:
        return None
    count = (bits + 63) // 64
    var field = __bignum_make_field(count, (bits + 7) // 8, __BIGNUM_FIRST + places)
    field.read(__BIGNUM_MODULUS, modulus)
    unsafe:
        m = field.words(__BIGNUM_MODULUS)
        # Newton's: each turn doubles the bits that are right, and an odd number is its own
        # inverse for the first three
        var inverse = m[0]
        for _ in range(5):
            inverse = inverse.wrapping_mul(uint64(2).wrapping_sub(m[0].wrapping_mul(inverse)))
        field.inverse = inverse.wrapping_neg()
        one = field.words(__BIGNUM_PLAIN_ONE)
        one[0] = 1
        # R: from the highest power of two below the modulus, doubled
        r = field.words(__BIGNUM_ONE)
        r[(bits - 1) // 64] = uint64(1) << uint64((bits - 1) % 64)
    for _ in range(64 * count - bits + 1):
        field.add(__BIGNUM_ONE, __BIGNUM_ONE, __BIGNUM_ONE)
    # R^2 is 2^(64 count) with its R: a power of 2, whose product by 2 is a sum
    field.copy(__BIGNUM_SQUARE, __BIGNUM_ONE)
    for shift in range(63 - (64 * count).leading_zeros(), -1, -1):
        field.multiply(__BIGNUM_SQUARE, __BIGNUM_SQUARE, __BIGNUM_SQUARE)
        if (64 * count >> shift) & 1 != 0:
            field.add(__BIGNUM_SQUARE, __BIGNUM_SQUARE, __BIGNUM_SQUARE)
    return Some(move field)
