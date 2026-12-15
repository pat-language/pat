#!/usr/bin/env python3
"""std.crypto's reference cases: the lines examples/crypto.pat prints,
computed with Python's hashlib, hmac, base64, binascii, argon2-cffi and
cryptography (Ed25519, ECDSA over P-256).

    python3 tools/crypto_refs.py > tests/crypto_expected.txt

(`pip install argon2-cffi cryptography`.) The lines that depend on
randomness (`random`, `phc.fresh`) are printed as their deterministic
outcome. RFC 9106's Argon2 cases with a secret and associated data are
the RFC's published tags (section 5).
"""

import base64
import binascii
import hashlib
import hmac

from argon2.low_level import Type, hash_secret_raw
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature


def pattern(n, a, b):
    return bytes((a * i + b) % 256 for i in range(n))


def show_decode(label, s, how):
    try:
        if how == "std":
            b = base64.b64decode(s)
        elif how == "url":
            b = base64.urlsafe_b64decode(s)
        else:
            # PyJWT's base64url_decode: the padding completed first
            t = s
            if len(t) % 4:
                t += "=" * (4 - len(t) % 4)
            b = base64.b64decode(t) if how == "std_nopad" else base64.urlsafe_b64decode(t)
        print(label + " " + b.hex())
    except ValueError as e:
        print(label + " error: " + str(e))


def nopad(s):
    return s.rstrip(b"=").decode()


def main():
    msgs = [b"", b"abc", b"The quick brown fox jumps over the lazy dog", pattern(55, 1, 0), pattern(56, 3, 1), pattern(64, 5, 2), pattern(1000, 7, 3)]
    for i, m in enumerate(msgs):
        print(f"sha256.{i} " + hashlib.sha256(m).hexdigest())
        print(f"sha512.{i} " + hashlib.sha512(m).hexdigest())
        print(f"sha512raw.{i} " + base64.b64encode(hashlib.sha512(m).digest()).decode())
        print(f"blake2b.{i} " + hashlib.blake2b(m).hexdigest())
        print(f"blake2b32.{i} " + hashlib.blake2b(m, digest_size=32).hexdigest())
        print(f"blake2b_keyed.{i} " + hashlib.blake2b(m, key=pattern(64, 1, 0)).hexdigest())
        print(f"blake2b_key5.{i} " + hashlib.blake2b(m, digest_size=20, key=b"hello").hexdigest())
        print(f"hmac.{i} " + hmac.new(b"key", m, "sha256").hexdigest())
        print(f"hmac_long.{i} " + hmac.new(pattern(100, 11, 5), m, "sha256").hexdigest())
        print(f"hmac_empty.{i} " + hmac.new(b"", m, "sha256").hexdigest())
        print(f"b64.{i} " + base64.b64encode(m).decode())
        print(f"b64url.{i} " + base64.urlsafe_b64encode(m).decode())
        print(f"b64nopad.{i} " + nopad(base64.b64encode(m)))
        print(f"b64urlnopad.{i} " + nopad(base64.urlsafe_b64encode(m)))
        print(f"sha256raw.{i} " + base64.b64encode(hashlib.sha256(m).digest()).decode())
    for n in range(7):
        m = pattern(n, 61, 250)
        print(f"b64small.{n} " + base64.b64encode(m).decode() + " " + nopad(base64.urlsafe_b64encode(m)))
    texts = ["", "YQ==", "YQ", "YQ=", "YWI=", "YWJj", "Y W\nJj", "YQ===", "YQ==YWJj", "Y", "YWJjZ", "-_-_", "+/+/", "_w==", "/w==", "YW=Jj", "YWJ=j"]
    for i, t in enumerate(texts):
        show_decode(f"dec.{i}", t, "std")
        show_decode(f"decurl.{i}", t, "url")
        show_decode(f"decnopad.{i}", t, "std_nopad")
        show_decode(f"decurlnopad.{i}", t, "url_nopad")
    show_decode("dec.nonascii", "YWJjé", "std")
    print("hex " + binascii.hexlify(pattern(20, 13, 7)).decode())
    print("unhex " + binascii.unhexlify("00ff7Fa0").hex())
    try:
        binascii.unhexlify("abc")
    except binascii.Error as e:
        print("unhex_odd error: " + str(e))
    try:
        binascii.unhexlify("zz")
    except binascii.Error as e:
        print("unhex_bad error: " + str(e))
    print("utf8 " + "héllo ☃".encode().hex())
    print("utf8_back " + "héllo ☃".encode().decode())
    try:
        pattern(4, 1, 254).decode()
    except UnicodeDecodeError:
        print("utf8_bad error")
    for bad in [[0xC0, 0x80], [0xED, 0xA0, 0x80], [0xF4, 0x90, 0x80, 0x80], [0xE2, 0x82], [0x80]]:
        b = bytes(bad)
        try:
            b.decode()
            ok = "decoded"
        except UnicodeDecodeError:
            ok = "error"
        print(f"utf8_invalid.{b.hex()} {ok}")
    print("compare.same " + str(hmac.compare_digest(pattern(32, 3, 1), pattern(32, 3, 1))).lower())
    print("compare.diff " + str(hmac.compare_digest(pattern(32, 3, 1), pattern(32, 3, 2))).lower())
    print("compare.len " + str(hmac.compare_digest(pattern(32, 3, 1), pattern(31, 3, 1))).lower())
    for i in range(3):
        key = Ed25519PrivateKey.from_private_bytes(pattern(32, 7 + 2 * i, 3 * i))
        public = key.public_key().public_bytes_raw()
        print(f"ed25519.public.{i} " + public.hex())
        print(f"ed25519.sig.{i} " + key.sign(msgs[2 * i]).hex())
        print(f"ed25519.verify.{i} true")
        print(f"ed25519.other.{i} false")
    key = Ed25519PrivateKey.from_private_bytes(pattern(32, 7, 0))
    print("ed25519.keypair " + (pattern(32, 7, 0) + key.public_key().public_bytes_raw()).hex() + " true")
    print("ed25519.fresh 64 32 true")
    print("ed25519.s_too_big false")
    print("ed25519.short false")
    print("ed25519 error: ed25519_sign: the secret key's public half is not its own")
    print("ed25519 error: ed25519: the secret key has 31 bytes, not 32 or 64")
    print("ed25519 error: ed25519_keypair_from_seed: the seed has 33 bytes, not 32")
    # ECDSA P-256 with SHA-256, a deterministic signature (RFC 6979)
    key = ec.derive_private_key(int.from_bytes(pattern(32, 9, 4), "big"), ec.SECP256R1())
    public = key.public_key()
    numbers = public.public_numbers()
    der = key.sign(msgs[2], ec.ECDSA(hashes.SHA256(), deterministic_signing=True))
    r, s = decode_dss_signature(der)
    print("p256.public " + public.public_bytes(serialization.Encoding.X962, serialization.PublicFormat.UncompressedPoint).hex())

    def verifies(pub, msg, sig):
        try:
            pub.verify(sig, msg, ec.ECDSA(hashes.SHA256()))
            return "true"
        except InvalidSignature:
            return "false"

    print("p256.verify_der " + verifies(public, msgs[2], der))
    print("p256.verify " + verifies(public, msgs[2], der))
    compressed = public.public_bytes(serialization.Encoding.X962, serialization.PublicFormat.CompressedPoint)
    from_compressed = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), compressed)
    print("p256.compressed " + compressed.hex() + " " + verifies(from_compressed, msgs[2], der))
    print("p256.other " + verifies(public, msgs[1], der))
    try:
        ec.EllipticCurvePublicNumbers(numbers.x, numbers.x, ec.SECP256R1()).public_key()
        print("p256.x_as_y on the curve")
    except ValueError:
        print("p256 error: p256_public_key_from_xy: the point is not on P-256")
    # the constants examples/crypto.pat holds
    assert numbers.x.to_bytes(32, "big").hex() == "73df5d2ba6275194a568cc8b0cfcd48059407cda1d6459b884b6d5f1bab8703f"
    assert numbers.y.to_bytes(32, "big").hex() == "8eed3ece071a239aa60839301b6bcb187daaf74eab027d3cce7b7b448bab50cb"
    assert der.hex() == "3045022077707227b1d3151e417c12ec3281fcb3d3b30b804502276fffb12ce919e0c9e80221009d71a88bd58dfa6f082e2351ae687a784e22b983c19473b3c72a961f9caaa5c2"
    assert (r.to_bytes(32, "big") + s.to_bytes(32, "big")).hex() == "77707227b1d3151e417c12ec3281fcb3d3b30b804502276fffb12ce919e0c9e89d71a88bd58dfa6f082e2351ae687a784e22b983c19473b3c72a961f9caaa5c2"
    print("random 300 false")
    # RFC 9106, section 5 (version 0x13, a secret and associated data)
    print("rfc9106.id 0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659")
    print("rfc9106.i c814d9d1dc7f37aa13f0d77f2494bda1c8de6b016dd388d29952a4c4672b6ce8")
    print("rfc9106.d 512b391b6f1162975371d30919734294f868e3be3984f3c1a13a4db9fabe4acb")
    salt = pattern(16, 17, 9)
    types = {"argon2id": Type.ID, "argon2i": Type.I, "argon2d": Type.D}
    for kind in ["argon2id", "argon2i", "argon2d"]:
        ty = types[kind]
        print(f"argon2.{kind}.a " + hash_secret_raw(b"password", salt, 2, 16, 1, 32, ty).hex())
        print(f"argon2.{kind}.b " + hash_secret_raw(b"secret", salt, 1, 32, 2, 16, ty).hex())
        print(f"argon2.{kind}.c " + hash_secret_raw("päss".encode(), pattern(8, 3, 0), 2, 24, 3, 80, ty).hex())
    tag = hash_secret_raw(b"secret", salt, 1, 16, 2, 32, Type.ID)
    print("phc $argon2id$v=19$m=16,t=1,p=2$" + nopad(base64.b64encode(salt)) + "$" + nopad(base64.b64encode(tag)))
    print("phc.verify true")
    print("phc.wrong false")
    print("phc.garbage false")
    print("phc.v16 false")
    print("phc.fresh 6 true")
    print("argon2 error: Argon2: the salt has fewer than 8 bytes")


main()
