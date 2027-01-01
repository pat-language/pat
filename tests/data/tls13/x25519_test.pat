"""X25519 on the host: `pat test x25519_test.pat`, here."""

from chacha_test import bytes_of, cases, flip, sample
from std.crypto import hexlify

def test_rfc():
    """The examples of RFC 7748, section 5.2."""
    for secret, public, shared in [
        (
            "a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4",
            "e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c",
            "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552",
        ),
        (
            "4b66e9d4d1b4673c5ad22691957d6af5c11b6421e0ea01d42ca4169e7918ba0d",
            "e5210f12786811d3f4b7959d0538ae2c31dbe7106fc03c3efc4cd549c715a493",
            "95cbde9476e8907d7aade45cb4b873f88b595a68799fa152e6f8f7647aac7957",
        ),
    ]:
        assert hexlify(__x25519(bytes_of(secret), bytes_of(public)).unwrap()) == shared

def test_rfc_chain():
    """Each result is the next secret, and the secret the next public key (RFC 7748, section 5.2)."""
    var public: list[uint8] = [0] * 32
    public[0] = 9
    var secret = public.clone()
    for i in range(1000):
        next = __x25519(secret, public).unwrap()
        public = move secret
        secret = move next
        if i == 0:
            assert (
                hexlify(secret)
                == "422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079"
            )
    assert hexlify(secret) == "684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51"

def test_rfc_exchange():
    """Alice and Bob (RFC 7748, section 6.1)."""
    alice = bytes_of("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
    bob = bytes_of("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb")
    from_alice = __x25519_public(alice)
    from_bob = __x25519_public(bob)
    shared = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742"
    assert hexlify(from_alice) == "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"
    assert hexlify(from_bob) == "de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f"
    assert hexlify(__x25519(alice, from_bob).unwrap()) == shared
    assert hexlify(__x25519(bob, from_alice).unwrap()) == shared

def test_wycheproof():
    """A third of Project Wycheproof's.

    Of those that it calls acceptable, for a program may refuse them, the ones on the twist of
    the curve and those written with more than p are computed, as RFC 7748 asks; the ones
    whose shared secret is all zeros are refused, as RFC 8446 asks.
    """
    var refused = 0
    var computed = 0
    for i, case_ in enumerate(cases(embed_str("testdata/x25519_wycheproof.txt")), 1):
        made = __x25519(bytes_of(case_[1]), bytes_of(case_[2]))
        if case_[0] == "zeros":
            refused += 1
            assert made.is_none(), f"case {i}: zeros"
        else:
            computed += 1
            assert hexlify(made.expect(f"case {i}: refused")) == case_[3], f"case {i}"
    assert (computed, refused) == (162, 31), f"{computed} computed, {refused} refused"

def test_ignored_bits():
    """The 3 lowest bits of a secret and its 2 highest are fixed, and a public key's highest is ignored."""
    secret = sample(32, 1)
    public = __x25519_public(sample(32, 2))
    shared = __x25519(secret, public).unwrap()
    for bit in [0, 1, 2, 254, 255]:
        assert __x25519(flip(secret, bit), public).unwrap() == shared, f"secret, bit {bit}"
    assert __x25519(secret, flip(public, 255)).unwrap() == shared
    for bit in range(3, 254):
        assert __x25519(flip(secret, bit), public).unwrap() != shared, f"secret, bit {bit}"
    for bit in range(255):
        assert __x25519(secret, flip(public, bit)).unwrap() != shared, f"public, bit {bit}"

@panics("a secret of X25519 is 32 bytes")
def test_short_secret():
    """A secret of another length is a mistake of the program."""
    print(__x25519_public(sample(31, 1)))

@panics("a secret of X25519 is 32 bytes")
def test_long_secret():
    """So is a longer one."""
    print(__x25519(sample(33, 1), sample(32, 2)))

@panics("a public key of X25519 is 32 bytes")
def test_short_public():
    """And a public key: who reads it from outside looks at its length first."""
    print(__x25519(sample(32, 1), sample(31, 2)))

@panics("a public key of X25519 is 32 bytes")
def test_long_public():
    """And a longer one."""
    print(__x25519(sample(32, 1), sample(33, 2)))
