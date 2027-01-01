"""The keys, against published ones: `pat test schedule_test.pat`, here."""

from std.crypto import hexlify, unhexlify

RECORD_HEAD = 5

def published() -> dict[str, list[uint8]]:
    """RFC 8448's handshake.

    returns: its parts by name.
    """
    var out: dict[str, list[uint8]] = {}
    text = read_file("testdata/rfc8448.txt").unwrap()
    for line in text.split("\n"):
        if line.starts_with("#") or ": " not in line:
            continue
        parts = line.split(": ")
        try:
            out[parts[0]] = unhexlify(parts[1])
        except ValueError as e:
            panic(f"{parts[0]}: {e.message()}")
    return out

def hex_of(bytes: list[uint8]) -> str:
    """Bytes to compare.

    bytes: the bytes.
    returns: their digits.
    """
    return hexlify(bytes)

def test_hkdf() throws ValueError:
    """RFC 5869, appendix A, the three cases with SHA-256.

    throws ValueError: never.
    """
    key = [uint8(0x0b)] * 22
    salt = [uint8(i) for i in range(13)]
    info = [uint8(0xf0 + i) for i in range(10)]
    first = __sched_extract(salt, key)
    assert hex_of(first) == "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5"
    assert (
        hex_of(__sched_expand(first, info, 42))
        == ("3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf" + "34007208d5b887185865")
    )
    long = __sched_expand(
        __sched_extract([uint8(0x60 + i) for i in range(80)], [uint8(i) for i in range(80)]),
        [uint8(0xb0 + i) for i in range(80)],
        82,
    )
    assert (
        hex_of(long)
        == ("b11e398dc80327a1c8e7f78c596a49344f012eda2d4efad8a050cc4c19afa97c" + "59045a99cac7827271cb41c65e590e09da3275600c2f09b8367793a9aca3db71" + "cc30c58179ec3e87c14c01d5c1f3434f1d87")
    )
    assert (
        hex_of(__sched_expand(__sched_extract([], key), [], 42))
        == ("8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d" + "9d201395faa4b61a96c8")
    )

def test_handshake():
    """RFC 8448's secrets and keys, in their order."""
    all = published()
    var said = all["client hello"][RECORD_HEAD:]
    said.extend(all["server hello"][RECORD_HEAD:])
    secret = __sched_handshake_secret(all["shared"])
    assert secret == all["handshake"]
    client = __sched_derive(secret, "c hs traffic", said)
    server = __sched_derive(secret, "s hs traffic", said)
    assert client == all["client handshake"] and server == all["server handshake"]
    keys = __sched_keys_of(server.clone(), 16)
    assert keys.key == all["server handshake key"] and keys.nonce == all["server handshake iv"]
    # the flight ends with the server's Finished, of 36 bytes
    flight = all["flight"].clone()
    var before = said.clone()
    before.extend(flight[:len(flight) - 36])
    assert __sched_finished(server, before) == all["server finished"]
    said.extend(flight.clone())
    assert __sched_finished(client, said) == all["client finished"]
    master = __sched_master_secret(secret)
    assert master == all["master"]
    assert __sched_derive(master, "c ap traffic", said) == all["client application"]
    assert __sched_derive(master, "s ap traffic", said) == all["server application"]

def test_nonces():
    """Each record's number is mixed with the last eight bytes."""
    var keys = __sched_keys_of([uint8(1)] * 32, 16)
    first = keys.nonce.clone()
    assert __sched_nonce_of(keys) == first
    keys.count = 0x0102030405060708
    nonce = __sched_nonce_of(keys)
    assert nonce[:4] == first[:4]
    for i in range(8):
        assert nonce[4 + i] ^ first[4 + i] == uint8(i + 1)
    after = __sched_next_keys(keys)
    assert after.count == 0 and len(after.key) == 16
    assert after.key != keys.key and after.nonce != keys.nonce and after.secret != keys.secret
