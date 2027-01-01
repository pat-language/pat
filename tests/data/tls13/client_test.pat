"""The client, on the host and without a network: `pat test client_test.pat`, here.

Sessions recorded with OpenSSL and mbedTLS are played again, whole, in
pieces and damaged. Then the test is the server itself, and says what no good server would.
"""

from signatures_test import cases, key_of
from std.crypto import (
    decode_utf8,
    ed25519_keypair_from_seed,
    ed25519_sign,
    encode_utf8,
    sha256,
    unhexlify,
)
from std.random import chacha8

KINDS = [
    "openssl_rsa",
    "openssl_p256",
    "openssl_p384",
    "openssl_ed25519",
    "openssl_aes",
    "openssl_asks",
    "mbedtls",
]
HEAD = 5
ASK = "GET /hello.txt HTTP/1.0\r\n\r\n"

def parts_of(file: str) -> dict[str, str]:
    """A file of names and values.

    file: its name in testdata.
    returns: the values.
    """
    var out: dict[str, str] = {}
    for line in read_file("testdata/" + file).unwrap().split("\n"):
        at = line.split(": ")
        if len(at) == 2 and not line.starts_with("#"):
            out[at[0]] = at[1]
    return out

def bytes_of(digits: str) -> list[uint8]:
    """Bytes from their digits.

    digits: the digits.
    returns: the bytes.
    """
    try:
        return unhexlify(digits)
    except ValueError as e:
        panic(e.message())

class Session:
    """A recorded session.

    now: its date.
    authorities: whom it believed.
    sent: what the client sent.
    received: what it received.
    text: what the server wrote.
    """
    now: int
    authorities: list[__CertAuthority]
    sent: list[uint8]
    received: list[uint8]
    text: list[uint8]

def session(kind: str) -> Session:
    """Read a recorded session.

    kind: its name.
    returns: the session.
    """
    parts = parts_of(f"session_{kind}.txt")
    return Session(
        parts["now"].parse_int().unwrap(),
        __cert_read_authorities(bytes_of(parts["authority"])),
        bytes_of(parts["sent"]),
        bytes_of(parts["received"]),
        bytes_of(parts["text"]),
    )

def known_chance() -> list[uint8]:
    """The random bytes of every session here.

    returns: 0, 1, 2...
    """
    return [uint8(i) for i in range(__TLS13_CHANCE_BYTES)]

def replay(
    s: Session,
    pieces: list[list[uint8]],
    name: str = "good.test",
    now: int = 0,
) -> (__Tls13Client, str):
    """Play a session again.

    s: the session.
    pieces: the server's bytes, as they come.
    name: the name wanted.
    now: the date, or 0 for the session's.
    returns: the connection, and why it failed, or nothing.
    """
    date = s.now if now == 0 else now
    var c = __tls13_new_client(name, date, known_chance())
    if name != "good.test":
        # the keys come from what was sent: that stays, with the name of the record in it
        first = __tls13_new_client("good.test", date, known_chance()).out[HEAD:]
        c = __tls13_client_after(name, date, first, known_chance()[32:64], known_chance()[64:])
    var asked = false
    var why = ""
    for piece in pieces:
        try:
            __tls13_take(c, piece, s.authorities)
            if c.state == __TLS13_IS_OPEN and not asked:
                asked = true
                __tls13_write(c, encode_utf8(ASK))
        except __Tls13Error as e:
            why = e.message()
            break
    return (move c, why)

def test_sessions():
    """What a real server said gives the same again, whatever the pieces."""
    var r = chacha8(uint64(5))
    for kind in KINDS:
        s = session(kind)
        for turn in range(4):
            var pieces: list[list[uint8]] = []
            var at = 0
            while at < len(s.received):
                n = [len(s.received), 1, r.randrange(1, 40), r.randrange(1, 3000)][turn]
                pieces.append(s.received[at:at + n])
                at += n
            c, why = replay(s, pieces)
            assert why == "", f"{kind}, turn {turn}: {why}"
            assert (
                c.state == __TLS13_HAS_ENDED
                and c.text == s.text
            ), f"{kind}, turn {turn}: the text"
            # with everything at once the request comes after the end: nobody would read it
            if turn == 1:
                assert c.out == s.sent, f"{kind}: what is sent"
        assert decode_utf8_or(s.text).ends_with("hello from the other end\n")

def decode_utf8_or(bytes: list[uint8]) -> str:
    """Bytes as text.

    bytes: the bytes.
    returns: the text, or nothing when it is none.
    """
    try:
        return decode_utf8(bytes)
    except ValueError:
        return ""

def test_who():
    """Another name, other dates, nobody to believe: each has its reason."""
    s = session("openssl_p256")
    all = [s.received.clone()]
    year = 365 * 86400
    wrong = [
        ("other.test", s.now, "name"),
        ("good.test", s.now - 2 * year, "date"),
        ("good.test", s.now + 101 * year, "date"),
    ]
    for name, now, word in wrong:
        c, why = replay(s, all, name, now)
        assert why.starts_with("certificate refused") and word in why, f"{name}, {now}: {why}"
        assert len(c.text) == 0 and c.state == __TLS13_HAS_FAILED
    nobody = Session(s.now, [], [], [], [])
    c, why = replay(nobody, all)
    assert why.starts_with("certificate refused") and "unknown" in why, why

def test_cuts():
    """A session cut anywhere before its end is never taken for a whole one."""
    s = session("openssl_p256")
    for n in range(len(s.received)):
        var c, why = replay(s, [s.received[:n]])
        assert why == "" and c.state != __TLS13_HAS_ENDED, f"cut at {n}: {why}"
        try:
            __tls13_cut(c)
            assert false, f"cut at {n}: taken for the end"
        except __Tls13Error as e:
            assert e.message() == "the connection was cut"

def records_of(bytes: list[uint8]) -> list[int]:
    """Where each record begins.

    bytes: the records.
    returns: the places.
    """
    var out: list[int] = []
    var at = 0
    while at < len(bytes):
        out.append(at)
        at += HEAD + (int(bytes[at + 3]) << 8 | int(bytes[at + 4]))
    return out

def test_damage():
    """Any byte changed on the way is noticed, and no text comes that the server did not write (AES: one in five)."""
    for kind, step in [("openssl_p256", 1), ("openssl_aes", 5)]:
        s = session(kind)
        begins = records_of(s.received)
        for at in range(0, len(s.received), step):
            var bytes = s.received.clone()
            bytes[at] = bytes[at] ^ uint8(1 << at % 8)
            var c, why = replay(s, [bytes])
            # a record can become longer than what there is
            if why == "" and c.state != __TLS13_HAS_ENDED:
                try:
                    __tls13_cut(c)
                except __Tls13Error as e:
                    why = e.message()
            # the last byte of the version is not read where there is no seal
            bare = at - 2 in begins and s.received[at - 2] != uint8(__TLS13_TEXT)
            assert bare or why != "", f"{kind}: byte {at} changed, and nothing said"
            assert s.text[:len(c.text)] == c.text, f"{kind}: byte {at} changed the text"

def test_records():
    """A record left out, doubled or moved is noticed."""
    s = session("openssl_p256")
    begins = records_of(s.received)
    var records: list[list[uint8]] = []
    for i in range(len(begins)):
        records.append(
            s.received[begins[i]:begins[i + 1] if i + 1 < len(begins) else len(s.received)],
        )
    for i in range(len(records)):
        # the word of older versions says nothing: it may miss, or come twice
        if records[i][0] == uint8(__TLS13_CHANGE):
            continue
        var without = records.clone()
        without.pop(i)
        var double = records.clone()
        double.insert(i, records[i].clone())
        var moved = records.clone()
        if i + 1 < len(records):
            moved[i] = records[i + 1].clone()
            moved[i + 1] = records[i].clone()
        for change, pieces in [("left out", without), ("doubled", double), ("moved", moved)]:
            if (
                change == "moved"
                and (i + 1 == len(records) or records[i + 1][0] == uint8(__TLS13_CHANGE))
            ):
                continue
            c, why = replay(s, pieces)
            last = i == len(records) - 1
            # without its last word a session is cut; after it nothing is read
            assert (
                why != ""
                or last and (change == "doubled" or c.state != __TLS13_HAS_ENDED)
            ), f"{i} {change}"

class Server:
    """The test as a server.

    parts: what testdata has for it.
    cipher: the one it takes.
    said: the handshake's messages.
    secret: the handshake's secret.
    receiving: the secret of the client's Finished.
    sending: that of its own.
    writing: the keys that seal, none at first.
    """
    parts: dict[str, str]
    cipher: int
    said: list[uint8]
    secret: list[uint8]
    receiving: list[uint8]
    sending: list[uint8]
    writing: list[__SchedKeys]

SERVER_SECRET = 77

def record_of(s: var Server, kind: int, bytes: list[uint8], zeros: int = 0) -> list[uint8]:
    """A record, sealed once there are keys.

    s: the server.
    kind: what it holds.
    bytes: the bytes.
    zeros: how many follow the type.
    returns: the record.
    """
    var out: list[uint8] = []
    if len(s.writing) == 0:
        __tls13_put(out, kind, 1)
        __tls13_put(out, 0x0303, 2)
        __tls13_put_vector(out, bytes, 2)
        return out
    var inside = bytes.clone()
    __tls13_put(inside, kind, 1)
    inside.extend([uint8(0)] * zeros)
    __tls13_put(out, __TLS13_TEXT, 1)
    __tls13_put(out, 0x0303, 2)
    __tls13_put(out, len(inside) + 16, 2)
    nonce = __sched_nonce_of(s.writing[0])
    key = s.writing[0].key.clone()
    sealed = __chacha_seal(key, nonce, out, inside) if s.cipher == __TLS13_CHACHA else __aes_gcm_seal(key, nonce, out, inside)
    s.writing[0].count += 1
    out.extend(sealed)
    return out

def hello_body(
    cipher: int,
    random: list[uint8],
    public: list[uint8],
    version: int = 0x0304,
    group: int = 29,
    first: int = 32,
    more: int = -1,
    compression: int = 0,
) -> list[uint8]:
    """A ServerHello.

    cipher: the cipher.
    random: 32 bytes.
    public: the key.
    version: the version, or 0 to leave it out.
    group: the key exchange, or 0 to leave it out.
    first: the first of the 32 bytes that go back.
    more: an extension to add, or -1.
    compression: the compression.
    returns: what the message holds.
    """
    var extensions: list[uint8] = []
    if version != 0:
        __tls13_put_extension(extensions, 43, [uint8(version >> 8), uint8(version & 255)])
    if group != 0:
        var share: list[uint8] = []
        __tls13_put(share, group, 2)
        __tls13_put_vector(share, public, 2)
        __tls13_put_extension(extensions, 51, share)
    if more >= 0:
        __tls13_put_extension(extensions, more, [])
    var out: list[uint8] = []
    __tls13_put(out, 0x0303, 2)
    out.extend(random.clone())
    __tls13_put_vector(out, [uint8(first + i) for i in range(32)], 1)
    __tls13_put(out, cipher, 2)
    __tls13_put(out, compression, 1)
    __tls13_put_vector(out, extensions, 2)
    return out

def step(s: var Server, what: str) -> list[uint8]:
    """What the server sends for a step of a plan.

    s: the server.
    what: the step.
    returns: its records.
    """
    random = [uint8(9)] * 32
    secret = [uint8(SERVER_SECRET)] * 32
    public = __x25519_public(secret)
    if what.starts_with("hello"):
        again = sha256(encode_utf8("HelloRetryRequest"))
        var body = hello_body(s.cipher, random, public)
        if what == "hello 1.2":
            body = hello_body(0xc02f, random, public, version = 0, group = 0, more = 23)
        elif what == "hello bare":
            body = body[:2 + 32 + 33 + 3]
        elif what == "hello again":
            body = hello_body(s.cipher, again, public)
        elif what == "hello cipher":
            body = hello_body(0x1302, random, public)
        elif what == "hello version":
            body = hello_body(s.cipher, random, public, version = 0x0305)
        elif what == "hello group":
            body = hello_body(s.cipher, random, public, group = 23)
        elif what == "hello no key":
            body = hello_body(s.cipher, random, public, group = 0)
        elif what == "hello zero key":
            body = hello_body(s.cipher, random, [uint8(0)] * 32)
        elif what == "hello short key":
            body = hello_body(s.cipher, random, public[:31])
        elif what == "hello session":
            body = hello_body(s.cipher, random, public, first = 33)
        elif what == "hello compressed":
            body = hello_body(s.cipher, random, public, compression = 1)
        elif what == "hello more":
            body = hello_body(s.cipher, random, public, more = 16)
        elif what == "hello twice":
            body = hello_body(s.cipher, random, public, more = 43)
        elif what == "hello long":
            body.append(uint8(0))
        message = __tls13_message_of(__TLS13_SERVER_HELLO, body)
        var records = message.clone()
        if what == "hello and more":
            records.extend(__tls13_message_of(__TLS13_EXTENSIONS, [uint8(0), uint8(0)]))
        out = record_of(s, __TLS13_HANDSHAKE, records)
        s.said.extend(message)
        s.secret = __sched_handshake_secret(
            __x25519(secret, __x25519_public(known_chance()[64:])).unwrap(),
        )
        s.receiving = __sched_derive(s.secret, "c hs traffic", s.said)
        s.sending = __sched_derive(s.secret, "s hs traffic", s.said)
        s.writing = [__sched_keys_of(s.sending.clone(), 32 if s.cipher == __TLS13_CHACHA else 16)]
        return out
    if what == "change":
        return [uint8(20), uint8(3), uint8(3), uint8(0), uint8(1), uint8(1)]
    if what == "change 2":
        return [uint8(20), uint8(3), uint8(3), uint8(0), uint8(1), uint8(2)]
    if what == "bare":
        return [
            uint8(22),
            uint8(3),
            uint8(3),
            uint8(0),
            uint8(4),
            uint8(8),
            uint8(0),
            uint8(0),
            uint8(0),
        ]
    if what == "http":
        return encode_utf8("HTTP/1.0 400 Bad Request\r\n\r\n")
    if what == "text":
        return record_of(s, __TLS13_TEXT, encode_utf8("hello"))
    if what == "padded":
        return record_of(s, __TLS13_TEXT, encode_utf8("hello"), 1000)
    if what == "longest":
        return record_of(s, __TLS13_TEXT, [uint8(1)] * 16384)
    if what == "too long":
        return record_of(s, __TLS13_TEXT, [uint8(1)] * 16385)
    if what == "too long sealed":
        return record_of(s, __TLS13_TEXT, [uint8(1)] * 100, 16300)
    if what == "nothing":
        return record_of(s, __TLS13_TEXT, [])
    if what == "only zeros":
        return record_of(s, 0, [], 20)
    if what == "no message":
        return record_of(s, __TLS13_HANDSHAKE, [])
    if what == "close":
        return record_of(s, __TLS13_ALERT, [uint8(1), uint8(0)])
    if what == "refuse":
        return record_of(s, __TLS13_ALERT, [uint8(2), uint8(40)])
    if what == "half alert":
        return record_of(s, __TLS13_ALERT, [uint8(2)])
    if what == "sealed change":
        return record_of(s, __TLS13_CHANGE, [uint8(1)])
    if what == "ticket":
        var ticket: list[uint8] = [uint8(0)] * 8
        __tls13_put_vector(ticket, [uint8(1)], 1)
        __tls13_put_vector(ticket, [uint8(5)] * 40, 2)
        __tls13_put(ticket, 0, 2)
        return record_of(s, __TLS13_HANDSHAKE, __tls13_message_of(__TLS13_TICKET, ticket))
    if what == "ticket cut":
        return record_of(
            s,
            __TLS13_HANDSHAKE,
            __tls13_message_of(__TLS13_TICKET, [uint8(0)] * 60)[:20],
        )
    if what.starts_with("update"):
        asked = 1 if what == "update asked" else 2 if what == "update 2" else 0
        var message = __tls13_message_of(__TLS13_KEY_UPDATE, [uint8(asked)])
        if what == "update and more":
            message.extend(__tls13_message_of(__TLS13_KEY_UPDATE, [uint8(0)]))
        out = record_of(s, __TLS13_HANDSHAKE, message)
        s.writing[0] = __sched_next_keys(s.writing[0])
        return out
    # the messages of the handshake, sealed
    message = message_for(s, what)
    if what == "certificate in pieces" or what == "certificate huge":
        piece = 100 if what == "certificate in pieces" else 16384
        var out: list[uint8] = []
        for at in range(0, len(message), piece):
            out.extend(record_of(s, __TLS13_HANDSHAKE, message[at:at + piece]))
        s.said.extend(message)
        return out
    if what == "certificate cut":
        var out = record_of(s, __TLS13_HANDSHAKE, message[:50])
        out.extend(record_of(s, __TLS13_TEXT, encode_utf8("hello")))
        return out
    var inside = message.clone()
    if what == "finished and more":
        inside.extend(__tls13_message_of(__TLS13_EXTENSIONS, [uint8(0), uint8(0)]))
    if what == "finished and update":
        # one that would be good in a record of its own, under the next keys
        inside.extend(__tls13_message_of(__TLS13_KEY_UPDATE, [uint8(0)]))
    out = record_of(s, __TLS13_HANDSHAKE, inside)
    s.said.extend(message)
    if what.starts_with("finished"):
        master = __sched_master_secret(s.secret)
        s.writing = [
            __sched_keys_of(
                __sched_derive(master, "s ap traffic", s.said),
                32 if s.cipher == __TLS13_CHACHA else 16,
            ),
        ]
    return out

def message_for(s: Server, what: str) -> list[uint8]:
    """A message of the handshake.

    s: the server.
    what: the step.
    returns: the message.
    """
    var body: list[uint8] = []
    if what.starts_with("extensions"):
        var inside: list[uint8] = []
        if what == "extensions all":
            __tls13_put_extension(inside, 0, [])
            __tls13_put_extension(inside, 10, [uint8(0), uint8(2), uint8(0), uint8(29)])
        if what == "extensions other":
            __tls13_put_extension(inside, 16, [])
        if what == "extensions twice":
            __tls13_put_extension(inside, 0, [])
            __tls13_put_extension(inside, 0, [])
        __tls13_put_vector(body, inside, 2)
        return __tls13_message_of(__TLS13_EXTENSIONS, body)
    if what == "request":
        __tls13_put(body, 0, 1)
        var inside: list[uint8] = []
        __tls13_put_extension(inside, 13, [uint8(0), uint8(2), uint8(8), uint8(7)])
        __tls13_put_vector(body, inside, 2)
        return __tls13_message_of(__TLS13_REQUEST, body)
    if what.starts_with("certificate"):
        var list_: list[uint8] = []
        if what != "certificate none":
            __tls13_put_vector(list_, bytes_of(s.parts["certificate"]), 3)
            var extensions: list[uint8] = []
            if what == "certificate extension":
                __tls13_put_extension(extensions, 5, [])
            __tls13_put_vector(list_, extensions, 2)
        __tls13_put(body, 0, 1)
        __tls13_put_vector(body, list_, 3)
        if what == "certificate huge":
            body.extend([uint8(0)] * 140000)
        return __tls13_message_of(__TLS13_CERTIFICATE, body)
    if what.starts_with("proof"):
        var signed = [uint8(0x20)] * 64
        side = "client" if what == "proof of a client" else "server"
        signed.extend(encode_utf8(f"TLS 1.3, {side} CertificateVerify"))
        signed.append(uint8(0))
        said = s.said[:len(s.said) - 1] if what == "proof of less" else s.said
        signed.extend(sha256(said))
        scheme = 0x0804 if what == "proof scheme" else 0x0401 if what == "proof pkcs1" else 0x0807
        __tls13_put(body, scheme, 2)
        __tls13_put_vector(body, sign(signed), 2)
        return __tls13_message_of(__TLS13_PROOF, body)
    assert what.starts_with("finished"), what
    var proof = __sched_finished(s.sending, s.said)
    if what == "finished wrong":
        proof[31] = proof[31] ^ uint8(1)
    if what == "finished short":
        proof.pop()
    return __tls13_message_of(__TLS13_FINISHED, proof)

def sign(bytes: list[uint8]) -> list[uint8]:
    """Sign with the known key.

    bytes: the bytes.
    returns: the signature.
    """
    try:
        secret, _ = ed25519_keypair_from_seed([uint8(0x42)] * 32)
        return ed25519_sign(secret, bytes)
    except ValueError as e:
        panic(e.message())

def play(plan: list[str], cipher: int = __TLS13_CHACHA) -> (__Tls13Client, str):
    """Be the server of a plan.

    plan: its steps.
    cipher: the cipher it takes.
    returns: the connection, and why it failed, or nothing.
    """
    parts = parts_of("known_server.txt")
    authorities = __cert_read_authorities(bytes_of(parts["authority"]))
    var c = __tls13_new_client("good.test", parts["now"].parse_int().unwrap(), known_chance())
    var s = Server(parts, cipher, c.out[HEAD:], [], [], [], [])
    var why = ""
    for what in plan:
        try:
            __tls13_take(c, step(s, what), authorities)
        except __Tls13Error as e:
            assert c.state == __TLS13_HAS_FAILED
            why = e.message()
            break
    return (move c, why)

GOOD = ["hello", "extensions", "certificate", "proof", "finished"]

def then(more: list[str], first: list[str] = []) -> list[str]:
    """A plan that goes on.

    more: its last steps.
    first: its first ones, or none for a good handshake.
    returns: all of them.
    """
    var out = GOOD.clone() if len(first) == 0 else first.clone()
    out.extend(more.clone())
    return out

def test_good_plans():
    """What a good server may do."""
    for cipher in [__TLS13_CHACHA, __TLS13_AES]:
        for plan in [
            GOOD.clone(),
            ["hello", "change", "extensions all", "certificate in pieces", "proof", "finished"],
            ["hello", "extensions", "request", "certificate", "proof", "finished"],
        ]:
            var full = plan.clone()
            full.extend(
                [
                    "text",
                    "ticket",
                    "ticket",
                    "padded",
                    "update",
                    "text",
                    "nothing",
                    "update asked",
                    "text",
                ],
            )
            c, why = play(full, cipher)
            assert why == "" and c.state == __TLS13_IS_OPEN, why
            assert c.text == encode_utf8("hello" * 4), "the text"
            full.append("close")
            full.append("text")
            ended, after = play(full, cipher)
            # what comes after the end is not read
            assert (
                after == ""
                and ended.state == __TLS13_HAS_ENDED
                and ended.text == encode_utf8("hello" * 4)
            )
    c, why = play(then(["longest"]))
    assert why == "" and len(c.text) == 16384

def test_bad_plans():
    """What no good server says, and the reason that each gets."""
    plans: list[(list[str], str)] = [
        (["http"], "does not speak TLS"),
        (["refuse"], "no common settings"),
        (["half alert"], "malformed"),
        (["text"], "unexpected"),
        (["extensions"], "unexpected"),
        (["certificate"], "unexpected"),
        (["hello 1.2"], "no TLS 1.3"),
        (["hello bare"], "no TLS 1.3"),
        (["hello version"], "no TLS 1.3"),
        (["hello again"], "no X25519"),
        (["hello cipher"], "cipher"),
        (["hello group"], "another key exchange"),
        (["hello no key"], "no key"),
        (["hello zero key"], "not sound"),
        (["hello short key"], "another key exchange"),
        (["hello session"], "something else"),
        (["hello compressed"], "something else"),
        (["hello more"], "not asked for"),
        (["hello twice"], "twice"),
        (["hello long"], "malformed"),
        (["hello and more"], "unexpected"),
        (["change 2"], "unexpected"),
        (["hello", "change 2"], "unexpected"),
        (["hello", "bare"], "without a seal"),
        (["hello", "hello"], "unexpected"),
        (["hello", "certificate"], "unexpected"),
        (["hello", "finished"], "unexpected"),
        (["hello", "text"], "unexpected"),
        (["hello", "close"], "closed"),
        (["hello", "only zeros"], "without a type"),
        (["hello", "no message"], "unexpected"),
        (["hello", "sealed change"], "unexpected"),
        (["hello", "extensions other"], "not asked for"),
        (["hello", "extensions twice"], "twice"),
        (["hello", "extensions", "extensions"], "unexpected"),
        (["hello", "extensions", "proof"], "unexpected"),
        # without these two anybody could be the server
        (["hello", "extensions", "finished"], "unexpected"),
        (["hello", "extensions", "certificate", "finished"], "unexpected"),
        (["hello", "extensions", "request", "request"], "unexpected"),
        (["hello", "request"], "unexpected"),
        (["hello", "extensions", "certificate none"], "no certificate"),
        (["hello", "extensions", "certificate extension"], "not asked for"),
        (["hello", "extensions", "certificate huge"], "too long"),
        (["hello", "extensions", "certificate cut"], "unexpected"),
        (["hello", "extensions", "certificate", "certificate"], "unexpected"),
        (["hello", "extensions", "certificate", "request"], "unexpected"),
        (["hello", "extensions", "certificate", "proof of a client"], "certificate's key"),
        (["hello", "extensions", "certificate", "proof of less"], "certificate's key"),
        (["hello", "extensions", "certificate", "proof scheme"], "certificate's key"),
        (["hello", "extensions", "certificate", "proof pkcs1"], "certificate's key"),
        (["hello", "extensions", "certificate", "proof", "proof"], "unexpected"),
        (["hello", "extensions", "certificate", "proof", "text"], "unexpected"),
        (["hello", "extensions", "certificate", "proof", "finished wrong"], "changed on the way"),
        (["hello", "extensions", "certificate", "proof", "finished short"], "changed on the way"),
        (["hello", "extensions", "certificate", "proof", "finished and more"], "unexpected"),
        (["hello", "extensions", "certificate", "proof", "finished and update"], "unexpected"),
        (then(["ticket cut", "text"]), "unexpected"),
        (then(["ticket cut", "close"]), "closed"),
        (then(["change"]), "unexpected"),
        (then(["finished"]), "unexpected"),
        (then(["request"]), "unexpected"),
        (then(["update 2"]), "malformed"),
        (then(["update and more"]), "unexpected"),
        (then(["too long"]), "too long"),
        (then(["too long sealed"]), "too long"),
        (then(["bare"]), "without a seal"),
        (then(["nothing"] * 33), "says nothing"),
        (then(["ticket"] * 33), "says nothing"),
        (then(["change"] * 33, ["hello"]), "says nothing"),
        (then(["refuse"]), "no common settings"),
    ]
    var wrong: list[str] = []
    for plan, word in plans:
        c, why = play(plan)
        if word not in why or len(c.text) != 0:
            wrong.append(f"{plan}: '{why}', not '{word}', and {len(c.text)} bytes of text")
    assert len(wrong) == 0, "\n".join(wrong)

def test_told():
    """The server is told why it is refused, and an alert gets no answer."""
    plans = [(["http"], 10), (["hello 1.2"], 70), (["hello cipher"], 47), (["refuse"], -1)]
    for plan, alert in plans:
        c, why = play(plan)
        first = __tls13_new_client("good.test", c.now, known_chance()).out
        told = [uint8(21), uint8(3), uint8(1), uint8(0), uint8(2), uint8(2), uint8(max(alert, 0))]
        assert c.out[:len(first)] == first
        rest = c.out[len(first):]
        assert rest == told if alert >= 0 else len(rest) == 0, f"{plan}: {rest}"

def test_ways():
    """A signature counts only by the number that its key and its hash have in TLS 1.3."""
    ways = [
        (0x0403, __SIG_ECDSA, __SIG_SHA256, __SIG_P256_KEY),
        (0x0503, __SIG_ECDSA, __SIG_SHA384, __SIG_P384_KEY),
        (0x0804, __SIG_PSS, __SIG_SHA256, __SIG_RSA_KEY),
        (0x0805, __SIG_PSS, __SIG_SHA384, __SIG_RSA_KEY),
        (0x0806, __SIG_PSS, __SIG_SHA512, __SIG_RSA_KEY),
        (0x0807, __SIG_ED25519, __SIG_SHA512, __SIG_ED25519_KEY),
        # PKCS #1, an older ECDSA, and P-521: never offered for this use
        (0x0401, __SIG_PKCS1, __SIG_SHA256, -1),
        (0x0203, -1, -1, -1),
        (0x0603, -1, -1, -1),
    ]
    var good = 0
    var crossed = 0
    for file in ["ecdsa", "own", "pss", "ed25519"]:
        for i, c in enumerate(cases(f"signatures_{file}.txt")):
            if c.verdict != "v" or i % 2 != 0 and file != "own":
                continue
            key = key_of(c).unwrap()
            for scheme, way, hash, kind in ways:
                want = (
                    way == c.way
                    and kind == key.kind
                    and (hash == c.hash or way == __SIG_ED25519)
                )
                assert (
                    __tls13_proves(key, scheme, c.message, c.signature)
                    == want
                ), f"{c.name}: {scheme:#x}"
                good += int(want)
            crossed += int(c.way == __SIG_ECDSA and (c.hash == __SIG_SHA384) != (key.kind == __SIG_P384_KEY))
    assert good > 50 and crossed > 3, f"{good} good, {crossed} on a curve with the other's hash"

def test_out():
    """What the client sends at the end of the handshake, and after."""
    for asks in [false, true]:
        plan = ["hello", "extensions", "request", "certificate", "proof", "finished"] if asks else GOOD
        parts = parts_of("known_server.txt")
        authorities = __cert_read_authorities(bytes_of(parts["authority"]))
        var c = __tls13_new_client("good.test", parts["now"].parse_int().unwrap(), known_chance())
        var s = Server(parts, __TLS13_CHACHA, c.out[HEAD:], [], [], [], [])
        c.out = []
        for what in plan:
            try:
                __tls13_take(c, step(s, what), authorities)
            except __Tls13Error as e:
                panic(e.message())
        # the same bytes, sealed by the test with the client's keys
        var mine = Server(
            {},
            __TLS13_CHACHA,
            [],
            [],
            [],
            [],
            [__sched_keys_of(s.receiving.clone(), 32)],
        )
        var want = [uint8(20), uint8(3), uint8(3), uint8(0), uint8(1), uint8(1)]
        after = __sched_derive(__sched_master_secret(s.secret), "c ap traffic", s.said)
        if asks:
            empty = __tls13_message_of(__TLS13_CERTIFICATE, [uint8(0)] * 4)
            want.extend(record_of(mine, __TLS13_HANDSHAKE, empty))
            s.said.extend(empty)
        want.extend(
            record_of(
                mine,
                __TLS13_HANDSHAKE,
                __tls13_message_of(__TLS13_FINISHED, __sched_finished(s.receiving, s.said)),
            ),
        )
        mine.writing = [__sched_keys_of(after, 32)]
        try:
            long = [uint8(3)] * 20000
            __tls13_write(c, long)
            want.extend(record_of(mine, __TLS13_TEXT, long[:16384]))
            want.extend(record_of(mine, __TLS13_TEXT, long[16384:]))
            __tls13_take(c, step(s, "update asked"), [])
            want.extend(
                record_of(
                    mine,
                    __TLS13_HANDSHAKE,
                    __tls13_message_of(__TLS13_KEY_UPDATE, [uint8(0)]),
                ),
            )
            mine.writing[0] = __sched_next_keys(mine.writing[0])
            __tls13_write(c, [uint8(4)])
            want.extend(record_of(mine, __TLS13_TEXT, [uint8(4)]))
        except __Tls13Error as e:
            panic(e.message())
        __tls13_close(c)
        want.extend(record_of(mine, __TLS13_ALERT, [uint8(1), uint8(0)]))
        assert c.out == want, "what is sent"

def test_worn_keys():
    """A key seals so many records and no more: this side takes the next one, also once the server
    has said its last word; a server that does not is refused."""
    for ended in [false, true]:
        var c, why = play(then(["close"]) if ended else GOOD)
        assert c.state == (__TLS13_HAS_ENDED if ended else __TLS13_IS_OPEN), why
        before = c.writing[0].key.clone()
        c.writing[0].count = __TLS13_MOST_RECORDS - 2
        c.out = []
        try:
            __tls13_write(c, [uint8(1)])
            assert c.writing[0].key == before and c.writing[0].count == __TLS13_MOST_RECORDS - 1
            __tls13_write(c, [uint8(1)])
        except __Tls13Error as e:
            panic(e.message())
        assert c.writing[0].key != before and c.writing[0].count == 0, f"ended: {ended}"
        # two records of one byte, then the message that says it
        assert len(records_of(c.out)) == 3
    parts = parts_of("known_server.txt")
    var c = __tls13_new_client("good.test", parts["now"].parse_int().unwrap(), known_chance())
    authorities = __cert_read_authorities(bytes_of(parts["authority"]))
    var s = Server(parts, __TLS13_CHACHA, c.out[HEAD:], [], [], [], [])
    try:
        for what in GOOD:
            __tls13_take(c, step(s, what), authorities)
        c.reading[0].count = __TLS13_MOST_RECORDS - 1
        s.writing[0].count = __TLS13_MOST_RECORDS - 1
        __tls13_take(c, step(s, "text"), [])
        assert len(c.text) == 5
        __tls13_take(c, step(s, "text"), [])
        assert false, "a record too many"
    except __Tls13Error as e:
        assert "too many records" in e.message(), e.message()

def test_before():
    """Nothing is written before the handshake has ended, nor after a failure."""
    for plan in [["hello"], ["hello", "extensions", "certificate", "proof"], ["http"]]:
        var c, why = play(plan)
        try:
            __tls13_write(c, [uint8(1)])
            assert false, "written"
        except __Tls13Error as e:
            assert "not open" in e.message()

def test_published():
    """RFC 8448's handshake gives the RFC's keys, and its sealed flight opens. The RFC's client
    offers a limit on records, which this one never does: the server's answer to it is refused."""
    parts = parts_of("rfc8448.txt")
    hello = bytes_of(parts["client hello"])[HEAD:]
    var c = __tls13_client_after(
        "server",
        1_500_000_000,
        hello,
        [],
        bytes_of(parts["client secret"]),
    )
    assert c.out == bytes_of(parts["client hello"])
    try:
        __tls13_take(c, bytes_of(parts["server hello"]), [])
        assert c.receiving == bytes_of(parts["server handshake"])
        assert c.sending == bytes_of(parts["client handshake"])
        __tls13_take(c, bytes_of(parts["sealed flight"]), [])
        assert false, "believed"
    except __Tls13Error as e:
        assert e.message() == "an extension that was not asked for (28)", e.message()

def test_noise():
    """Random bytes, alone and after a good beginning: an error, never a panic."""
    var r = chacha8(uint64(11))
    s = session("openssl_p256")
    begins = records_of(s.received)
    for turn in range(300):
        var bytes = s.received[:begins[r.randrange(0, len(begins))]]
        n = r.randrange(1, 200)
        if turn % 2 == 0:
            bytes.extend([uint8(20 + r.randrange(0, 4)), uint8(3), uint8(3), uint8(0), uint8(n)])
        bytes.extend(r.randbytes(n))
        c, why = replay(s, [bytes])
        assert c.state != __TLS13_HAS_ENDED and (why != "" or len(c.text) <= len(s.text))
