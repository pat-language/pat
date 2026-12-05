"""Every float type into every integer type at its range edges: with no
argument the conversions that fit, with an argument k the k-th that
overflows (a panic)."""

from std.args import argv

def same(x: float) -> float:
    """Return x, a value the compiler does not know.

    x: the value.
    returns: x.
    """
    return x

def main():
    """Print the fitting conversions, or make the k-th overflowing one."""
    var a = argv()
    if len(a) == 0:
        print("float int", int(float(same(9.223372036854774e+18))))
        print("float int", int(float(same(-9.223372036854776e+18))))
        print("float int8", int8(float(same(127.99999999999997))))
        print("float int8", int8(float(same(-128.99999999999997))))
        print("float int16", int16(float(same(32767.999999999993))))
        print("float int16", int16(float(same(-32768.99999999999))))
        print("float int32", int32(float(same(2147483647.9999995))))
        print("float int32", int32(float(same(-2147483648.9999995))))
        print("float uint8", uint8(float(same(255.99999999999994))))
        print("float uint8", uint8(float(same(-0.9999999999999998))))
        print("float uint16", uint16(float(same(65535.999999999985))))
        print("float uint16", uint16(float(same(-0.9999999999999998))))
        print("float uint32", uint32(float(same(4294967295.999999))))
        print("float uint32", uint32(float(same(-0.9999999999999998))))
        print("float uint64", uint64(float(same(1.8446744073709548e+19))))
        print("float uint64", uint64(float(same(-0.9999999999999998))))
        print("float32 int", int(float32(same(9.223370937343148e+18))))
        print("float32 int", int(float32(same(-9.223372036854776e+18))))
        print("float32 int8", int8(float32(same(127.99998474121094))))
        print("float32 int8", int8(float32(same(-128.99998474121094))))
        print("float32 int16", int16(float32(same(32767.99609375))))
        print("float32 int16", int16(float32(same(-32768.99609375))))
        print("float32 int32", int32(float32(same(2147483392.0))))
        print("float32 int32", int32(float32(same(-2147483648.0))))
        print("float32 uint8", uint8(float32(same(255.99996948242188))))
        print("float32 uint8", uint8(float32(same(-0.9999998807907104))))
        print("float32 uint16", uint16(float32(same(65535.9921875))))
        print("float32 uint16", uint16(float32(same(-0.9999998807907104))))
        print("float32 uint32", uint32(float32(same(4294966784.0))))
        print("float32 uint32", uint32(float32(same(-0.9999998807907104))))
        print("float32 uint64", uint64(float32(same(1.8446741874686296e+19))))
        print("float32 uint64", uint64(float32(same(-0.9999998807907104))))
        print("float16 int", int(float16(same(65504.0))))
        print("float16 int", int(float16(same(-65504.0))))
        print("float16 int8", int8(float16(same(127.875))))
        print("float16 int8", int8(float16(same(-128.875))))
        print("float16 int16", int16(float16(same(32736.0))))
        print("float16 int16", int16(float16(same(-32768.0))))
        print("float16 int32", int32(float16(same(65504.0))))
        print("float16 int32", int32(float16(same(-65504.0))))
        print("float16 uint8", uint8(float16(same(255.75))))
        print("float16 uint8", uint8(float16(same(-0.9990234375))))
        print("float16 uint16", uint16(float16(same(65472.0))))
        print("float16 uint16", uint16(float16(same(-0.9990234375))))
        print("float16 uint32", uint32(float16(same(65504.0))))
        print("float16 uint32", uint32(float16(same(-0.9990234375))))
        print("float16 uint64", uint64(float16(same(65504.0))))
        print("float16 uint64", uint64(float16(same(-0.9990234375))))
        print("bfloat16 int", int(bfloat16(same(9.151314442816848e+18))))
        print("bfloat16 int", int(bfloat16(same(-9.223372036854776e+18))))
        print("bfloat16 int8", int8(bfloat16(same(127.0))))
        print("bfloat16 int8", int8(bfloat16(same(-128.0))))
        print("bfloat16 int16", int16(bfloat16(same(32512.0))))
        print("bfloat16 int16", int16(bfloat16(same(-32768.0))))
        print("bfloat16 int32", int32(bfloat16(same(2130706432.0))))
        print("bfloat16 int32", int32(bfloat16(same(-2147483648.0))))
        print("bfloat16 uint8", uint8(bfloat16(same(254.0))))
        print("bfloat16 uint8", uint8(bfloat16(same(-0.9921875))))
        print("bfloat16 uint16", uint16(bfloat16(same(65024.0))))
        print("bfloat16 uint16", uint16(bfloat16(same(-0.9921875))))
        print("bfloat16 uint32", uint32(bfloat16(same(4261412864.0))))
        print("bfloat16 uint32", uint32(bfloat16(same(-0.9921875))))
        print("bfloat16 uint64", uint64(bfloat16(same(1.8302628885633696e+19))))
        print("bfloat16 uint64", uint64(bfloat16(same(-0.9921875))))
        return
    var k = int(a[0])
    if k == 0:
        print(int(float(same(9.223372036854776e+18))))
    elif k == 1:
        print(int(float(same(-9.223372036854778e+18))))
    elif k == 2:
        print(int(float(same(float("nan")))))
    elif k == 3:
        print(int8(float(same(128.0))))
    elif k == 4:
        print(int8(float(same(-129.0))))
    elif k == 5:
        print(int8(float(same(float("nan")))))
    elif k == 6:
        print(int16(float(same(32768.0))))
    elif k == 7:
        print(int16(float(same(-32769.0))))
    elif k == 8:
        print(int16(float(same(float("nan")))))
    elif k == 9:
        print(int32(float(same(2147483648.0))))
    elif k == 10:
        print(int32(float(same(-2147483649.0))))
    elif k == 11:
        print(int32(float(same(float("nan")))))
    elif k == 12:
        print(uint8(float(same(256.0))))
    elif k == 13:
        print(uint8(float(same(-1.0))))
    elif k == 14:
        print(uint8(float(same(float("nan")))))
    elif k == 15:
        print(uint16(float(same(65536.0))))
    elif k == 16:
        print(uint16(float(same(-1.0))))
    elif k == 17:
        print(uint16(float(same(float("nan")))))
    elif k == 18:
        print(uint32(float(same(4294967296.0))))
    elif k == 19:
        print(uint32(float(same(-1.0))))
    elif k == 20:
        print(uint32(float(same(float("nan")))))
    elif k == 21:
        print(uint64(float(same(1.8446744073709552e+19))))
    elif k == 22:
        print(uint64(float(same(-1.0))))
    elif k == 23:
        print(uint64(float(same(float("nan")))))
    elif k == 24:
        print(int(float32(same(9.223372036854776e+18))))
    elif k == 25:
        print(int(float32(same(-9.223373136366404e+18))))
    elif k == 26:
        print(int(float32(same(float("nan")))))
    elif k == 27:
        print(int8(float32(same(128.0))))
    elif k == 28:
        print(int8(float32(same(-129.0))))
    elif k == 29:
        print(int8(float32(same(float("nan")))))
    elif k == 30:
        print(int16(float32(same(32768.0))))
    elif k == 31:
        print(int16(float32(same(-32769.0))))
    elif k == 32:
        print(int16(float32(same(float("nan")))))
    elif k == 33:
        print(int32(float32(same(2147483648.0))))
    elif k == 34:
        print(int32(float32(same(-2147483904.0))))
    elif k == 35:
        print(int32(float32(same(float("nan")))))
    elif k == 36:
        print(uint8(float32(same(256.0))))
    elif k == 37:
        print(uint8(float32(same(-1.0))))
    elif k == 38:
        print(uint8(float32(same(float("nan")))))
    elif k == 39:
        print(uint16(float32(same(65536.0))))
    elif k == 40:
        print(uint16(float32(same(-1.0))))
    elif k == 41:
        print(uint16(float32(same(float("nan")))))
    elif k == 42:
        print(uint32(float32(same(4294967296.0))))
    elif k == 43:
        print(uint32(float32(same(-1.0))))
    elif k == 44:
        print(uint32(float32(same(float("nan")))))
    elif k == 45:
        print(uint64(float32(same(1.8446744073709552e+19))))
    elif k == 46:
        print(uint64(float32(same(-1.0))))
    elif k == 47:
        print(uint64(float32(same(float("nan")))))
    elif k == 48:
        print(int(float16(same(float("inf")))))
    elif k == 49:
        print(int(float16(same(float("-inf")))))
    elif k == 50:
        print(int(float16(same(float("nan")))))
    elif k == 51:
        print(int8(float16(same(128.0))))
    elif k == 52:
        print(int8(float16(same(-129.0))))
    elif k == 53:
        print(int8(float16(same(float("nan")))))
    elif k == 54:
        print(int16(float16(same(32768.0))))
    elif k == 55:
        print(int16(float16(same(-32800.0))))
    elif k == 56:
        print(int16(float16(same(float("nan")))))
    elif k == 57:
        print(int32(float16(same(float("inf")))))
    elif k == 58:
        print(int32(float16(same(float("-inf")))))
    elif k == 59:
        print(int32(float16(same(float("nan")))))
    elif k == 60:
        print(uint8(float16(same(256.0))))
    elif k == 61:
        print(uint8(float16(same(-1.0))))
    elif k == 62:
        print(uint8(float16(same(float("nan")))))
    elif k == 63:
        print(uint16(float16(same(float("inf")))))
    elif k == 64:
        print(uint16(float16(same(-1.0))))
    elif k == 65:
        print(uint16(float16(same(float("nan")))))
    elif k == 66:
        print(uint32(float16(same(float("inf")))))
    elif k == 67:
        print(uint32(float16(same(-1.0))))
    elif k == 68:
        print(uint32(float16(same(float("nan")))))
    elif k == 69:
        print(uint64(float16(same(float("inf")))))
    elif k == 70:
        print(uint64(float16(same(-1.0))))
    elif k == 71:
        print(uint64(float16(same(float("nan")))))
    elif k == 72:
        print(int(bfloat16(same(9.223372036854776e+18))))
    elif k == 73:
        print(int(bfloat16(same(-9.295429630892704e+18))))
    elif k == 74:
        print(int(bfloat16(same(float("nan")))))
    elif k == 75:
        print(int8(bfloat16(same(128.0))))
    elif k == 76:
        print(int8(bfloat16(same(-129.0))))
    elif k == 77:
        print(int8(bfloat16(same(float("nan")))))
    elif k == 78:
        print(int16(bfloat16(same(32768.0))))
    elif k == 79:
        print(int16(bfloat16(same(-33024.0))))
    elif k == 80:
        print(int16(bfloat16(same(float("nan")))))
    elif k == 81:
        print(int32(bfloat16(same(2147483648.0))))
    elif k == 82:
        print(int32(bfloat16(same(-2164260864.0))))
    elif k == 83:
        print(int32(bfloat16(same(float("nan")))))
    elif k == 84:
        print(uint8(bfloat16(same(256.0))))
    elif k == 85:
        print(uint8(bfloat16(same(-1.0))))
    elif k == 86:
        print(uint8(bfloat16(same(float("nan")))))
    elif k == 87:
        print(uint16(bfloat16(same(65536.0))))
    elif k == 88:
        print(uint16(bfloat16(same(-1.0))))
    elif k == 89:
        print(uint16(bfloat16(same(float("nan")))))
    elif k == 90:
        print(uint32(bfloat16(same(4294967296.0))))
    elif k == 91:
        print(uint32(bfloat16(same(-1.0))))
    elif k == 92:
        print(uint32(bfloat16(same(float("nan")))))
    elif k == 93:
        print(uint64(bfloat16(same(1.8446744073709552e+19))))
    elif k == 94:
        print(uint64(bfloat16(same(-1.0))))
    elif k == 95:
        print(uint64(bfloat16(same(float("nan")))))
