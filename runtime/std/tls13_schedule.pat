# names: __SCHED_HASH_BYTES __SchedKeys __sched_derive __sched_handshake_secret __sched_master_secret __sched_keys_of __sched_next_keys __sched_nonce_of __sched_finished
# calls: crypto
"""The keys of a TLS 1.3 connection (RFC 8446, section 7), all with SHA-256.

One secret leads to the next, and each to the keys of one direction in one part of the
connection. Nothing here depends on what a secret holds.

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

__SCHED_HASH_BYTES = 32
__SCHED_NONCE_BYTES = 12
# the longest output that HKDF gives with SHA-256, more than TLS asks for
__SCHED_MOST_BLOCKS = 255

class __SchedKeys:
    """The keys of one direction.

    secret: what they come from, and what the next ones will come from.
    key: the cipher's key.
    nonce: what each record's number is mixed with.
    count: how many records they have sealed or opened.
    """
    secret: list[uint8]
    key: list[uint8]
    nonce: list[uint8]
    count: int

def __sched_extract(salt: list[uint8], secret: list[uint8]) -> list[uint8]:
    """HKDF's first half (RFC 5869).

    salt: the salt.
    secret: what goes in.
    returns: 32 bytes.
    """
    return hmac_sha256(salt, secret)

def __sched_expand(secret: list[uint8], info: list[uint8], n: int) -> list[uint8]:
    """HKDF's second half (RFC 5869).

    secret: 32 bytes of `__sched_extract`, or more.
    info: what the output is for.
    n: how many bytes are wanted.
    returns: the bytes.
    """
    assert n >= 0 and n <= __SCHED_MOST_BLOCKS * __SCHED_HASH_BYTES, "expand: too many bytes"
    var out: list[uint8] = []
    var last: list[uint8] = []
    var block = 1
    while len(out) < n:
        last.extend(info.clone())
        last.append(uint8(block))
        last = hmac_sha256(secret, last)
        out.extend(last.clone())
        block += 1
    return out[:n]

def __sched_expand_label(
    secret: list[uint8],
    label: str,
    context: list[uint8],
    n: int,
) -> list[uint8]:
    """TLS's use of `__sched_expand`.

    secret: the secret.
    label: what the output is for, without "tls13 ".
    context: a hash, or nothing.
    n: how many bytes are wanted.
    returns: the bytes.
    """
    name = encode_utf8("tls13 " + label)
    var info = [uint8(n >> 8), uint8(n & 255), uint8(len(name))]
    info.extend(name)
    info.append(uint8(len(context)))
    info.extend(context.clone())
    return __sched_expand(secret, info, n)

def __sched_derive(secret: list[uint8], label: str, messages: list[uint8]) -> list[uint8]:
    """A secret from another, tied to what was said.

    secret: the other.
    label: what the new one is for.
    messages: the handshake's messages so far.
    returns: 32 bytes.
    """
    return __sched_expand_label(secret, label, sha256(messages), __SCHED_HASH_BYTES)

def __sched_handshake_secret(shared: list[uint8]) -> list[uint8]:
    """The secret of the handshake, without a key agreed on before.

    shared: what X25519 gave.
    returns: 32 bytes.
    """
    nothing = [uint8(0)] * __SCHED_HASH_BYTES
    early = __sched_extract(nothing, nothing)
    return __sched_extract(__sched_derive(early, "derived", []), shared)

def __sched_master_secret(handshake: list[uint8]) -> list[uint8]:
    """The secret of what comes after the handshake.

    handshake: the handshake's.
    returns: 32 bytes.
    """
    return __sched_extract(
        __sched_derive(handshake, "derived", []),
        [uint8(0)] * __SCHED_HASH_BYTES,
    )

def __sched_keys_of(secret: own list[uint8], key_bytes: int) -> __SchedKeys:
    """The keys of one direction.

    secret: its secret.
    key_bytes: the size of the cipher's key.
    returns: the keys, which have sealed nothing.
    """
    key = __sched_expand_label(secret, "key", [], key_bytes)
    nonce = __sched_expand_label(secret, "iv", [], __SCHED_NONCE_BYTES)
    return __SchedKeys(move secret, key, nonce, 0)

def __sched_next_keys(keys: __SchedKeys) -> __SchedKeys:
    """The keys that follow, after a KeyUpdate.

    keys: the present ones.
    returns: the new ones.
    """
    return __sched_keys_of(
        __sched_expand_label(keys.secret, "traffic upd", [], __SCHED_HASH_BYTES),
        len(keys.key),
    )

def __sched_nonce_of(keys: __SchedKeys) -> list[uint8]:
    """The nonce of the next record.

    keys: the direction's keys.
    returns: 12 bytes.
    """
    var nonce = keys.nonce.clone()
    for i in range(8):
        at = __SCHED_NONCE_BYTES - 1 - i
        nonce[at] = nonce[at] ^ uint8(keys.count >> 8 * i & 255)
    return nonce

def __sched_finished(secret: list[uint8], messages: list[uint8]) -> list[uint8]:
    """What a Finished message holds.

    secret: the secret of the side that sends it, in the handshake.
    messages: the messages before it.
    returns: 32 bytes.
    """
    return hmac_sha256(
        __sched_expand_label(secret, "finished", [], __SCHED_HASH_BYTES),
        sha256(messages),
    )
