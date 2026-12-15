"""std.crypto: the reference cases.

Each line is `label value`; tools/crypto_refs.py computes the same cases
with Python (hashlib, hmac, base64, binascii, argon2-cffi, cryptography's
Ed25519 and ECDSA) into
tests/crypto_expected.txt, and the crypto test compares the two. The
Argon2 cases use small memory: the interpreter runs them too.
"""

from std.crypto import (
    sha256,
    sha256_hex,
    sha512,
    sha512_hex,
    hmac_sha256,
    blake2b,
    argon2,
    argon2id_hash,
    argon2_verify,
    b64encode,
    b64decode,
    urlsafe_b64encode,
    urlsafe_b64decode,
    b64encode_nopad,
    b64decode_nopad,
    urlsafe_b64encode_nopad,
    urlsafe_b64decode_nopad,
    hexlify,
    unhexlify,
    random_bytes,
    compare_digest,
    encode_utf8,
    decode_utf8,
    ed25519_public_key,
    ed25519_keypair,
    ed25519_keypair_from_seed,
    ed25519_sign,
    ed25519_verify,
    p256_public_key_from_xy,
    p256_verify,
    p256_verify_der,
)

def pattern(n: int, a: int, b: int) -> list[uint8]:
    """Bytes `(a i + b) mod 256`, 0x00 and bytes that are not UTF-8
    among them.

    n: the count.
    a: the step.
    b: the start.
    returns: the bytes.
    """
    var out: list[uint8] = []
    for i in range(n):
        out.append(uint8((a * i + b) % 256))
    return out

def filled(n: int, x: uint8) -> list[uint8]:
    """`n` copies of a byte.

    n: the count.
    x: the byte.
    returns: the bytes.
    """
    var out: list[uint8] = []
    for i in range(n):
        out.append(x)
    return out

def show_decode(label: str, s: str, how: str):
    """Print a decoding's bytes in hexadecimal, or its error.

    label: the line's label.
    s: the text.
    how: "std", "url", "std_nopad" or "url_nopad".
    """
    try:
        var b: list[uint8] = []
        if how == "std":
            b = b64decode(s)
        elif how == "url":
            b = urlsafe_b64decode(s)
        elif how == "std_nopad":
            b = b64decode_nopad(s)
        else:
            b = urlsafe_b64decode_nopad(s)
        print(label + " " + hexlify(b))
    except ValueError as e:
        print(label + " error: " + e.message())

def main():
    """Print every case."""
    var msgs: list[list[uint8]] = [
        [],
        encode_utf8("abc"),
        encode_utf8("The quick brown fox jumps over the lazy dog"),
        pattern(55, 1, 0),
        pattern(56, 3, 1),
        pattern(64, 5, 2),
        pattern(1000, 7, 3),
    ]
    for i in range(len(msgs)):
        var m = msgs[i]
        print("sha256." + str(i) + " " + sha256_hex(m))
        print("sha512." + str(i) + " " + sha512_hex(m))
        print("sha512raw." + str(i) + " " + b64encode(sha512(m)))
        print("blake2b." + str(i) + " " + hexlify(blake2b(m)))
        print("blake2b32." + str(i) + " " + hexlify(blake2b(m, 32)))
        print("blake2b_keyed." + str(i) + " " + hexlify(blake2b(m, 64, pattern(64, 1, 0))))
        print("blake2b_key5." + str(i) + " " + hexlify(blake2b(m, 20, encode_utf8("hello"))))
        print("hmac." + str(i) + " " + hexlify(hmac_sha256(encode_utf8("key"), m)))
        print("hmac_long." + str(i) + " " + hexlify(hmac_sha256(pattern(100, 11, 5), m)))
        print("hmac_empty." + str(i) + " " + hexlify(hmac_sha256([], m)))
        print("b64." + str(i) + " " + b64encode(m))
        print("b64url." + str(i) + " " + urlsafe_b64encode(m))
        print("b64nopad." + str(i) + " " + b64encode_nopad(m))
        print("b64urlnopad." + str(i) + " " + urlsafe_b64encode_nopad(m))
        print("sha256raw." + str(i) + " " + b64encode(sha256(m)))
    for n in range(7):
        var m = pattern(n, 61, 250)
        print("b64small." + str(n) + " " + b64encode(m) + " " + urlsafe_b64encode_nopad(m))
    var texts = [
        "",
        "YQ==",
        "YQ",
        "YQ=",
        "YWI=",
        "YWJj",
        "Y W\nJj",
        "YQ===",
        "YQ==YWJj",
        "Y",
        "YWJjZ",
        "-_-_",
        "+/+/",
        "_w==",
        "/w==",
        "YW=Jj",
        "YWJ=j",
    ]
    for i in range(len(texts)):
        show_decode("dec." + str(i), texts[i], "std")
        show_decode("decurl." + str(i), texts[i], "url")
        show_decode("decnopad." + str(i), texts[i], "std_nopad")
        show_decode("decurlnopad." + str(i), texts[i], "url_nopad")
    show_decode("dec.nonascii", "YWJjé", "std")
    print("hex " + hexlify(pattern(20, 13, 7)))
    try:
        print("unhex " + hexlify(unhexlify("00ff7Fa0")))
        print("unhex_odd " + hexlify(unhexlify("abc")))
    except ValueError as e:
        print("unhex_odd error: " + e.message())
    try:
        print("unhex_bad " + hexlify(unhexlify("zz")))
    except ValueError as e:
        print("unhex_bad error: " + e.message())
    print("utf8 " + hexlify(encode_utf8("héllo ☃")))
    try:
        print("utf8_back " + decode_utf8(encode_utf8("héllo ☃")))
        print("utf8_bad " + decode_utf8(pattern(4, 1, 254)))
    except ValueError as e:
        print("utf8_bad error")
    for bad in [[0xC0, 0x80], [0xED, 0xA0, 0x80], [0xF4, 0x90, 0x80, 0x80], [0xE2, 0x82], [0x80]]:
        var b: list[uint8] = []
        for x in bad:
            b.append(uint8(x))
        var ok = "decoded"
        try:
            var _s = decode_utf8(b)
        except ValueError:
            ok = "error"
        print("utf8_invalid." + hexlify(b) + " " + ok)
    print("compare.same " + str(compare_digest(pattern(32, 3, 1), pattern(32, 3, 1))))
    print("compare.diff " + str(compare_digest(pattern(32, 3, 1), pattern(32, 3, 2))))
    print("compare.len " + str(compare_digest(pattern(32, 3, 1), pattern(31, 3, 1))))
    for i in range(3):
        try:
            var seed = pattern(32, 7 + 2 * i, 3 * i)
            var m = msgs[2 * i]
            var public = ed25519_public_key(seed)
            var sig = ed25519_sign(seed, m)
            print("ed25519.public." + str(i) + " " + hexlify(public))
            print("ed25519.sig." + str(i) + " " + hexlify(sig))
            print("ed25519.verify." + str(i) + " " + str(ed25519_verify(public, m, sig)))
            print(
                "ed25519.other." + str(i) + " " + str(ed25519_verify(public, msgs[2 * i + 1], sig)),
            )
        except ValueError as e:
            print("ed25519 error: " + e.message())
    try:
        var secret, public = ed25519_keypair_from_seed(pattern(32, 7, 0))
        var sig = ed25519_sign(secret, msgs[0])
        print(
            "ed25519.keypair " + hexlify(secret) + " " + str(sig == ed25519_sign(pattern(32, 7, 0), msgs[0])),
        )
        var fresh_secret, fresh_public = ed25519_keypair()
        print(
            "ed25519.fresh " + str(len(fresh_secret)) + " " + str(len(fresh_public)) + " " + str(ed25519_verify(fresh_public, msgs[1], ed25519_sign(fresh_secret, msgs[1]))),
        )
        var high = sig.clone()
        high[63] = high[63] | 0x10
        print("ed25519.s_too_big " + str(ed25519_verify(public, msgs[0], high)))
        print("ed25519.short " + str(ed25519_verify(public, msgs[0], pattern(63, 1, 0))))
        var wrong = secret.clone()
        wrong[40] = wrong[40] ^ 1
        print("ed25519.wrong_half " + hexlify(ed25519_sign(wrong, msgs[0])))
    except ValueError as e:
        print("ed25519 error: " + e.message())
    try:
        print("ed25519.seed31 " + hexlify(ed25519_public_key(pattern(31, 1, 0))))
    except ValueError as e:
        print("ed25519 error: " + e.message())
    try:
        var s33, p33 = ed25519_keypair_from_seed(pattern(33, 1, 0))
        print("ed25519.keypair33 " + hexlify(p33))
    except ValueError as e:
        print("ed25519 error: " + e.message())
    # ECDSA P-256: tools/crypto_refs.py signs msgs[2] with the key
    # pattern(32, 9, 4), RFC 6979's deterministic nonce
    try:
        var x = unhexlify("73df5d2ba6275194a568cc8b0cfcd48059407cda1d6459b884b6d5f1bab8703f")
        var y = unhexlify("8eed3ece071a239aa60839301b6bcb187daaf74eab027d3cce7b7b448bab50cb")
        var der = unhexlify(
            "3045022077707227b1d3151e417c12ec3281fcb3d3b30b804502276fffb12ce919e0c9e80221009d71a88bd58dfa6f082e2351ae687a784e22b983c19473b3c72a961f9caaa5c2",
        )
        var rs = unhexlify(
            "77707227b1d3151e417c12ec3281fcb3d3b30b804502276fffb12ce919e0c9e89d71a88bd58dfa6f082e2351ae687a784e22b983c19473b3c72a961f9caaa5c2",
        )
        var public = p256_public_key_from_xy(x, y)
        print("p256.public " + hexlify(public))
        print("p256.verify_der " + str(p256_verify_der(public, msgs[2], der)))
        print("p256.verify " + str(p256_verify(public, msgs[2], rs)))
        var compressed: list[uint8] = [uint8(2) + (y[31] & 1)]
        for b in x:
            compressed.append(b)
        print(
            "p256.compressed " + hexlify(compressed) + " " + str(p256_verify(compressed, msgs[2], rs)),
        )
        print("p256.other " + str(p256_verify_der(public, msgs[1], der)))
        print("p256.x_as_y " + hexlify(p256_public_key_from_xy(x, x)))
    except ValueError as e:
        print("p256 error: " + e.message())
    var r1 = random_bytes(300)
    var r2 = random_bytes(300)
    print("random " + str(len(r1)) + " " + str(compare_digest(r1, r2)))
    try:
        # RFC 9106, 5.3: Argon2id with a secret and associated data
        print(
            "rfc9106.id " + hexlify(argon2("argon2id", filled(32, 1), filled(16, 2), 3, 32, 4, 32, filled(8, 3), filled(12, 4))),
        )
        print(
            "rfc9106.i " + hexlify(argon2("argon2i", filled(32, 1), filled(16, 2), 3, 32, 4, 32, filled(8, 3), filled(12, 4))),
        )
        print(
            "rfc9106.d " + hexlify(argon2("argon2d", filled(32, 1), filled(16, 2), 3, 32, 4, 32, filled(8, 3), filled(12, 4))),
        )
        var salt = pattern(16, 17, 9)
        for kind in ["argon2id", "argon2i", "argon2d"]:
            print(
                "argon2." + kind + ".a " + hexlify(argon2(kind, encode_utf8("password"), salt, 2, 16, 1, 32)),
            )
            print(
                "argon2." + kind + ".b " + hexlify(argon2(kind, encode_utf8("secret"), salt, 1, 32, 2, 16)),
            )
            print(
                "argon2." + kind + ".c " + hexlify(argon2(kind, encode_utf8("päss"), pattern(8, 3, 0), 2, 24, 3, 80)),
            )
        var h = argon2id_hash("secret", salt, 1, 16, 2, 32)
        print("phc " + h)
        print("phc.verify " + str(argon2_verify("secret", h)))
        print("phc.wrong " + str(argon2_verify("Secret", h)))
        print("phc.garbage " + str(argon2_verify("secret", "$argon2id$v=19$m=16,t=1,p=2$!!$??")))
        print("phc.v16 " + str(argon2_verify("secret", h.replace("v=19", "v=16"))))
        var fresh = argon2id_hash("pw", [], 1, 8, 1, 16)
        print("phc.fresh " + str(len(fresh.split("$"))) + " " + str(argon2_verify("pw", fresh)))
        print(
            "argon2.short_salt " + hexlify(argon2("argon2id", encode_utf8("x"), filled(7, 1), 1, 32, 1, 32)),
        )
    except ValueError as e:
        print("argon2 error: " + e.message())
