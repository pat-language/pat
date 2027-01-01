# names: __tls13_new_client __tls13_take __tls13_write __tls13_close __tls13_cut __TLS13_IS_OPEN __TLS13_HAS_ENDED __TLS13_HAS_FAILED __TLS13_CHANCE_BYTES
# calls: tls13_aes tls13_certificates tls13_chacha tls13_schedule tls13_signatures crypto tls13_x25519 builtins fmt
"""The client's side of a TLS 1.3 connection (RFC 8446).

It opens no socket and reads no clock: what the server sent goes in by `__tls13_take`, what has to
be sent comes out in `out`, and what the server wrote, in `text`. One key exchange, two
ciphers, no resumption. Any message that is not the one expected ends the connection.

Nothing that came under a seal is looked at before the seal is checked. The type of a record
and its length are public; what decides a branch here is that, or what the server sent.

Experimental, and for `--target aarch64-edios` alone: see runtime/std/tls13.pat.
"""

# what `__tls13_new_client` needs of random bytes: 32 to send, 32 more to send, 32 to keep
__TLS13_CHANCE_BYTES = 96

# where the connection is: what it waits for
__TLS13_WAITS_HELLO = 0
__TLS13_WAITS_EXTENSIONS = 1
__TLS13_WAITS_CERTIFICATE = 2
__TLS13_WAITS_PROOF = 3
__TLS13_WAITS_FINISHED = 4
__TLS13_IS_OPEN = 5
# the server has said that it is done
__TLS13_HAS_ENDED = 6
__TLS13_HAS_FAILED = 7

# the types of records
__TLS13_CHANGE = 20
__TLS13_ALERT = 21
__TLS13_HANDSHAKE = 22
__TLS13_TEXT = 23

# the types of messages
__TLS13_CLIENT_HELLO = 1
__TLS13_SERVER_HELLO = 2
__TLS13_TICKET = 4
__TLS13_EXTENSIONS = 8
__TLS13_CERTIFICATE = 11
__TLS13_REQUEST = 13
__TLS13_PROOF = 15
__TLS13_FINISHED = 20
__TLS13_KEY_UPDATE = 24

# the extensions
__TLS13_SERVER_NAME = 0
__TLS13_GROUPS = 10
__TLS13_SIGNATURES = 13
__TLS13_VERSIONS = 43
__TLS13_KEY_SHARE = 51

__TLS13_CHACHA = 0x1303
__TLS13_AES = 0x1301
__TLS13_X25519 = 29
__TLS13_VERSION = 0x0304
# the version written where older ones had theirs
__TLS13_OLD_VERSION = 0x0303

# the alerts that are sent, by their numbers in the RFC
__TLS13_CLOSE_NOTIFY = 0
__TLS13_UNEXPECTED = 10
__TLS13_BAD_RECORD = 20
__TLS13_TOO_LONG = 22
__TLS13_BAD_CERTIFICATE = 42
__TLS13_ILLEGAL = 47
__TLS13_CANNOT_READ = 50
__TLS13_CANNOT_CHECK = 51
__TLS13_WRONG_VERSION = 70
__TLS13_NOT_ASKED = 110

__TLS13_HEAD_BYTES = 5
__TLS13_TAG_BYTES = 16
__TLS13_MOST_TEXT = 1 << 14
# a sealed record also has its type, zeros and a tag
__TLS13_MOST_SEALED = __TLS13_MOST_TEXT + 256
# a server's certificates are the longest message
__TLS13_MOST_MESSAGE = 1 << 17
# the records that say nothing, and the changes of keys, taken one after the other
__TLS13_MOST_EMPTY = 32
# the records that one key seals: below the limit of AES-GCM (RFC 8446, section 5.5)
__TLS13_MOST_RECORDS = 1 << 23

# the random bytes of a ServerHello that asks for another key exchange: this text's SHA-256
__TLS13_ASKS_AGAIN = "HelloRetryRequest"

class __Tls13Error:
    """Why a connection is refused or broken.

    reason: in words.
    alert: what the server is told, or -1 when there is nobody to tell.
    """
    reason: str
    alert: int

    @trait(Error)
    def message(self) -> str:
        """The reason.

        returns: in words.
        """
        return self.reason

class __Tls13Client:
    """A connection.

    name: the server's, as its certificate must have it.
    now: the date, in seconds since 1970.
    session: bytes that the server sends back.
    secret: the key of the key exchange, empty once it is used.
    state: what it waits for.
    cipher: the one the server chose.
    said: the handshake's messages, until it ends.
    handshake: the handshake's secret, then the one after it.
    sending: the secret of this side's Finished.
    receiving: that of the server's.
    key: the server's, once its certificate is good.
    asked: the server's words when it asked for a certificate.
    incoming: bytes that are no whole record yet.
    messages: bytes that are no whole message yet.
    reading: the keys that open what comes, none at first.
    writing: the keys that seal what goes, none at first.
    empty: the records in a row that said nothing.
    out: what has to be sent.
    text: what the server wrote, for the caller to take.
    """
    name: str
    now: int
    session: list[uint8]
    secret: list[uint8]
    state: int
    cipher: int
    said: list[uint8]
    handshake: list[uint8]
    sending: list[uint8]
    receiving: list[uint8]
    key: Option[__SigPublicKey]
    asked: Option[list[uint8]]
    incoming: list[uint8]
    messages: list[uint8]
    reading: list[__SchedKeys]
    writing: list[__SchedKeys]
    empty: int
    out: list[uint8]
    text: list[uint8]

class __Tls13Reader:
    """Bytes read one after the other.

    bytes: the bytes.
    at: the next one.
    """
    bytes: list[uint8]
    at: int

    def number(var self, n: int) -> int throws __Tls13Error:
        """A number.

        n: its bytes, at most 4.
        returns: the number.
        throws __Tls13Error: there are not that many bytes.
        """
        if self.at + n > len(self.bytes):
            raise __Tls13Error("malformed message", __TLS13_CANNOT_READ)
        var value = 0
        for i in range(n):
            value = value << 8 | int(self.bytes[self.at + i])
        self.at += n
        return value

    def piece(var self, n: int) -> list[uint8] throws __Tls13Error:
        """Some bytes.

        n: how many.
        returns: the bytes.
        throws __Tls13Error: there are not that many.
        """
        if self.at + n > len(self.bytes):
            raise __Tls13Error("malformed message", __TLS13_CANNOT_READ)
        self.at += n
        return self.bytes[self.at - n:self.at]

    def vector(var self, size: int) -> list[uint8] throws __Tls13Error:
        """Bytes after their number.

        size: how many bytes the number has.
        returns: the bytes.
        throws __Tls13Error: they are not all there.
        """
        n = self.number(size)
        return self.piece(n)

    def end(self) throws __Tls13Error:
        """Nothing may be left.

        throws __Tls13Error: something is.
        """
        if self.at != len(self.bytes):
            raise __Tls13Error("malformed message", __TLS13_CANNOT_READ)

def __tls13_put(to: var list[uint8], value: int, n: int):
    """Add a number.

    to: what it is added to.
    value: the number.
    n: its bytes.
    """
    for i in range(n):
        to.append(uint8(value >> 8 * (n - 1 - i) & 255))

def __tls13_put_vector(to: var list[uint8], bytes: list[uint8], size: int):
    """Add bytes after their number.

    to: what they are added to.
    bytes: the bytes.
    size: how many bytes the number has.
    """
    __tls13_put(to, len(bytes), size)
    to.extend(bytes.clone())

def __tls13_message_of(kind: int, body: list[uint8]) -> list[uint8]:
    """A message of the handshake.

    kind: its type.
    body: what it holds.
    returns: its bytes.
    """
    var out: list[uint8] = []
    __tls13_put(out, kind, 1)
    __tls13_put_vector(out, body, 3)
    return out

def __tls13_is_address(name: str) -> bool:
    """Whether a server is called by its address, which is not sent as its name.

    name: the name.
    returns: true when it has only digits and dots, or a colon.
    """
    for c in name:
        if c == ':':
            return true
    for c in name:
        if c != '.' and (c < '0' or c > '9'):
            return false
    return true

def __tls13_put_extension(to: var list[uint8], kind: int, body: list[uint8]):
    """Add an extension.

    to: what it is added to.
    kind: its type.
    body: what it holds.
    """
    __tls13_put(to, kind, 2)
    __tls13_put_vector(to, body, 2)

def __tls13_hello_of(
    name: str,
    random: list[uint8],
    session: list[uint8],
    public: list[uint8],
) -> list[uint8]:
    """The first message.

    name: the server's name.
    random: 32 random bytes.
    session: 32 others, for the machines on the way that expect an older TLS.
    public: this side's public key.
    returns: the message.
    """
    var extensions: list[uint8] = []
    if not __tls13_is_address(name):
        var names: list[uint8] = []
        __tls13_put(names, 0, 1)
        __tls13_put_vector(names, encode_utf8(name), 2)
        var list_: list[uint8] = []
        __tls13_put_vector(list_, names, 2)
        __tls13_put_extension(extensions, __TLS13_SERVER_NAME, list_)
    var groups: list[uint8] = []
    __tls13_put(groups, 2, 2)
    __tls13_put(groups, __TLS13_X25519, 2)
    __tls13_put_extension(extensions, __TLS13_GROUPS, groups)
    # the last three are for certificates alone
    ways = [0x0403, 0x0503, 0x0804, 0x0805, 0x0806, 0x0807, 0x0401, 0x0501, 0x0601]
    var signatures: list[uint8] = []
    __tls13_put(signatures, 2 * len(ways), 2)
    for way in ways:
        __tls13_put(signatures, way, 2)
    __tls13_put_extension(extensions, __TLS13_SIGNATURES, signatures)
    var versions: list[uint8] = []
    __tls13_put(versions, 2, 1)
    __tls13_put(versions, __TLS13_VERSION, 2)
    __tls13_put_extension(extensions, __TLS13_VERSIONS, versions)
    var share: list[uint8] = []
    __tls13_put(share, __TLS13_X25519, 2)
    __tls13_put_vector(share, public, 2)
    var shares: list[uint8] = []
    __tls13_put_vector(shares, share, 2)
    __tls13_put_extension(extensions, __TLS13_KEY_SHARE, shares)

    var body: list[uint8] = []
    __tls13_put(body, __TLS13_OLD_VERSION, 2)
    body.extend(random.clone())
    __tls13_put_vector(body, session, 1)
    __tls13_put(body, 4, 2)
    __tls13_put(body, __TLS13_CHACHA, 2)
    __tls13_put(body, __TLS13_AES, 2)
    # no compression
    __tls13_put(body, 1, 1)
    __tls13_put(body, 0, 1)
    __tls13_put_vector(body, extensions, 2)
    return __tls13_message_of(__TLS13_CLIENT_HELLO, body)

def __tls13_new_client(name: str, now: int, chance: list[uint8]) -> __Tls13Client:
    """Begin a connection: `out` has the first message.

    name: the server's name or address, which its certificate must have.
    now: the date, in seconds since 1970.
    chance: __TLS13_CHANCE_BYTES random bytes, used for nothing else.
    returns: the connection.
    """
    assert len(chance) == __TLS13_CHANCE_BYTES, "new_client: the random bytes"
    session = chance[32:64]
    secret = chance[64:]
    hello = __tls13_hello_of(name, chance[:32], session, __x25519_public(secret))
    return __tls13_client_after(name, now, hello, session, secret)

def __tls13_client_after(
    name: str,
    now: int,
    hello: list[uint8],
    session: list[uint8],
    secret: list[uint8],
) -> __Tls13Client:
    """A connection whose first message is given.

    name: the server's name.
    now: the date.
    hello: the message.
    session: the bytes in it that the server sends back.
    secret: the secret of the public key in it.
    returns: the connection.
    """
    var c = __Tls13Client(
        name,
        now,
        session.clone(),
        secret.clone(),
        __TLS13_WAITS_HELLO,
        0,
        hello.clone(),
        [],
        [],
        [],
        None,
        None,
        [],
        [],
        [],
        [],
        0,
        [],
        [],
    )
    __tls13_send(c, __TLS13_HANDSHAKE, hello)
    return c

def __tls13_seal(
    c: __Tls13Client,
    keys: __SchedKeys,
    extra: list[uint8],
    text: list[uint8],
) -> list[uint8]:
    """Seal a record with the cipher that the server chose.

    c: the connection.
    keys: the keys.
    extra: the record's head.
    text: what it holds.
    returns: the sealed bytes.
    """
    if c.cipher == __TLS13_CHACHA:
        return __chacha_seal(keys.key, __sched_nonce_of(keys), extra, text)
    return __aes_gcm_seal(keys.key, __sched_nonce_of(keys), extra, text)

def __tls13_unseal(
    c: __Tls13Client,
    keys: __SchedKeys,
    extra: list[uint8],
    sealed: list[uint8],
) -> Option[list[uint8]]:
    """Open a record.

    c: the connection.
    keys: the keys.
    extra: the record's head.
    sealed: the sealed bytes.
    returns: what it holds, or None when it is not what was sealed.
    """
    if c.cipher == __TLS13_CHACHA:
        return __chacha_open(keys.key, __sched_nonce_of(keys), extra, sealed)
    return __aes_gcm_open(keys.key, __sched_nonce_of(keys), extra, sealed)

def __tls13_send(c: var __Tls13Client, kind: int, bytes: list[uint8]):
    """Put bytes in `out`, as records.

    c: the connection.
    kind: what they are.
    bytes: the bytes.
    """
    var at = 0
    while at < len(bytes):
        n = min(__TLS13_MOST_TEXT, len(bytes) - at)
        var inside = bytes[at:at + n]
        at += n
        if len(c.writing) == 0:
            __tls13_put(c.out, kind, 1)
            # the first record has an older version still, as the RFC wants it
            __tls13_put(c.out, 0x0301 if c.state == __TLS13_WAITS_HELLO else __TLS13_OLD_VERSION, 2)
            __tls13_put_vector(c.out, inside, 2)
            continue
        __tls13_put(inside, kind, 1)
        var head: list[uint8] = []
        __tls13_put(head, __TLS13_TEXT, 1)
        __tls13_put(head, __TLS13_OLD_VERSION, 2)
        __tls13_put(head, len(inside) + __TLS13_TAG_BYTES, 2)
        sealed = __tls13_seal(c, c.writing[0], head, inside)
        c.writing[0].count += 1
        c.out.extend(head)
        c.out.extend(sealed)
        if kind == __TLS13_TEXT and c.writing[0].count >= __TLS13_MOST_RECORDS:
            __tls13_send_update(c)

def __tls13_send_update(c: var __Tls13Client):
    """Say that this side's keys change, and change them.

    c: the connection.
    """
    __tls13_send(c, __TLS13_HANDSHAKE, __tls13_message_of(__TLS13_KEY_UPDATE, [uint8(0)]))
    c.writing[0] = __sched_next_keys(c.writing[0])

def __tls13_write(c: var __Tls13Client, bytes: list[uint8]) throws __Tls13Error:
    """Send bytes to the server: `out` has them, sealed.

    c: the connection.
    bytes: the bytes.
    throws __Tls13Error: the handshake has not ended, or the connection has failed.
    """
    # a server that has said its last word may still read
    if c.state != __TLS13_IS_OPEN and c.state != __TLS13_HAS_ENDED:
        raise __Tls13Error("the connection is not open", -1)
    __tls13_send(c, __TLS13_TEXT, bytes)

def __tls13_close(c: var __Tls13Client):
    """Say that nothing more will be written.

    c: the connection.
    """
    if c.state != __TLS13_HAS_FAILED:
        __tls13_send(c, __TLS13_ALERT, [uint8(1), uint8(__TLS13_CLOSE_NOTIFY)])

def __tls13_cut(c: var __Tls13Client) throws __Tls13Error:
    """The server's bytes have come to their end.

    c: the connection.
    throws __Tls13Error: it had not said so: bytes may be missing.
    """
    if c.state != __TLS13_HAS_ENDED:
        c.state = __TLS13_HAS_FAILED
        raise __Tls13Error("the connection was cut", -1)

def __tls13_take(
    c: var __Tls13Client,
    bytes: list[uint8],
    authorities: list[__CertAuthority],
) throws __Tls13Error:
    """Take bytes that the server sent, in pieces of any size.

    c: the connection.
    bytes: the bytes.
    authorities: whom to believe.
    throws __Tls13Error: the connection is refused or broken; `out` has what to tell the server.
    """
    if c.state == __TLS13_HAS_FAILED:
        raise __Tls13Error("the connection has failed", -1)
    c.incoming.extend(bytes.clone())
    var at = 0
    try:
        while c.state != __TLS13_HAS_ENDED and len(c.incoming) - at >= __TLS13_HEAD_BYTES:
            kind = int(c.incoming[at])
            n = int(c.incoming[at + 3]) << 8 | int(c.incoming[at + 4])
            __tls13_check_head(c, kind, int(c.incoming[at + 1]), n)
            if len(c.incoming) - at - __TLS13_HEAD_BYTES < n:
                break
            head = c.incoming[at:at + __TLS13_HEAD_BYTES]
            body = c.incoming[at + __TLS13_HEAD_BYTES:at + __TLS13_HEAD_BYTES + n]
            at += __TLS13_HEAD_BYTES + n
            __tls13_take_record(c, kind, head, body, authorities)
        c.incoming = [] if c.state == __TLS13_HAS_ENDED else c.incoming[at:]
    except __Tls13Error as e:
        if e.alert >= 0:
            __tls13_send(c, __TLS13_ALERT, [uint8(2), uint8(e.alert)])
        c.state = __TLS13_HAS_FAILED
        raise e

def __tls13_check_head(c: __Tls13Client, kind: int, version: int, n: int) throws __Tls13Error:
    """Refuse a record by its head, before the rest has come.

    c: the connection.
    kind: its type.
    version: the first byte of its version, the same in every TLS.
    n: its bytes.
    throws __Tls13Error: it is none that can come now.
    """
    if kind < __TLS13_CHANGE or kind > __TLS13_TEXT or version != __TLS13_OLD_VERSION >> 8:
        raise __Tls13Error("the server does not speak TLS", __TLS13_UNEXPECTED)
    sealed = len(c.reading) > 0 and kind == __TLS13_TEXT
    if n > (__TLS13_MOST_SEALED if sealed else __TLS13_MOST_TEXT):
        raise __Tls13Error("a record is too long", __TLS13_TOO_LONG)

def __tls13_take_record(
    c: var __Tls13Client,
    kind: int,
    head: list[uint8],
    body: list[uint8],
    authorities: list[__CertAuthority],
) throws __Tls13Error:
    """Take a whole record.

    c: the connection.
    kind: its type.
    head: its head.
    body: the rest.
    authorities: whom to believe.
    throws __Tls13Error: it is refused.
    """
    if kind == __TLS13_CHANGE:
        # a word of older versions, which says nothing in this one
        if c.state == __TLS13_IS_OPEN or len(body) != 1 or body[0] != uint8(1):
            raise __Tls13Error("unexpected message", __TLS13_UNEXPECTED)
        __tls13_count_empty(c)
        return
    if len(c.reading) == 0:
        __tls13_take_inside(c, kind, body, authorities)
        return
    if kind != __TLS13_TEXT:
        raise __Tls13Error("a record without a seal", __TLS13_UNEXPECTED)
    if c.reading[0].count >= __TLS13_MOST_RECORDS:
        raise __Tls13Error("too many records under one key", __TLS13_UNEXPECTED)
    opened = __tls13_unseal(c, c.reading[0], head, body)
    if opened.is_none():
        raise __Tls13Error("a record was changed on the way", __TLS13_BAD_RECORD)
    c.reading[0].count += 1
    inside = opened.unwrap()
    # the zeros count too, and the type is a byte more
    if len(inside) > __TLS13_MOST_TEXT + 1:
        raise __Tls13Error("a record is too long", __TLS13_TOO_LONG)
    # the type is the last byte that is not zero
    var end = len(inside)
    while end > 0 and inside[end - 1] == uint8(0):
        end -= 1
    if end == 0:
        raise __Tls13Error("a record without a type", __TLS13_UNEXPECTED)
    __tls13_take_inside(c, int(inside[end - 1]), inside[:end - 1], authorities)

def __tls13_count_empty(c: var __Tls13Client) throws __Tls13Error:
    """Count what says nothing: a server that sends nothing else is not served for ever.

    c: the connection.
    throws __Tls13Error: there were too many in a row.
    """
    c.empty += 1
    if c.empty > __TLS13_MOST_EMPTY:
        raise __Tls13Error("the server says nothing", __TLS13_UNEXPECTED)

def __tls13_take_inside(
    c: var __Tls13Client,
    kind: int,
    bytes: list[uint8],
    authorities: list[__CertAuthority],
) throws __Tls13Error:
    """Take what a record holds.

    c: the connection.
    kind: what it is.
    bytes: the bytes.
    authorities: whom to believe.
    throws __Tls13Error: it is refused.
    """
    if kind == __TLS13_ALERT:
        __tls13_take_alert(c, bytes)
        return
    # a message is not interrupted by something else
    if kind == __TLS13_TEXT and c.state == __TLS13_IS_OPEN and len(c.messages) == 0:
        if len(bytes) == 0:
            __tls13_count_empty(c)
        else:
            c.empty = 0
            c.text.extend(bytes.clone())
        return
    if kind != __TLS13_HANDSHAKE or len(bytes) == 0:
        raise __Tls13Error("unexpected message", __TLS13_UNEXPECTED)
    c.messages.extend(bytes.clone())
    while len(c.messages) >= 4:
        n = int(c.messages[1]) << 16 | int(c.messages[2]) << 8 | int(c.messages[3])
        if n > __TLS13_MOST_MESSAGE:
            raise __Tls13Error("a message is too long", __TLS13_ILLEGAL)
        if len(c.messages) < 4 + n:
            return
        message = c.messages[:4 + n]
        c.messages = c.messages[4 + n:]
        __tls13_take_message(c, message, authorities)

def __tls13_take_alert(c: var __Tls13Client, bytes: list[uint8]) throws __Tls13Error:
    """Take the server's word that it ends the connection.

    c: the connection.
    bytes: what it says.
    throws __Tls13Error: it ends by an error.
    """
    if len(bytes) != 2:
        raise __Tls13Error("malformed message", __TLS13_CANNOT_READ)
    if (
        int(bytes[1]) == __TLS13_CLOSE_NOTIFY
        and c.state == __TLS13_IS_OPEN
        and len(c.messages) == 0
    ):
        c.state = __TLS13_HAS_ENDED
        return
    raise __Tls13Error(f"the server refused: {__tls13_alert_text(int(bytes[1]))}", -1)

def __tls13_alert_text(alert: int) -> str:
    """An alert in words.

    alert: its number.
    returns: the RFC's words for the usual ones, else the number.
    """
    if alert == __TLS13_CLOSE_NOTIFY:
        return "it closed the connection"
    if alert == 40:
        return "no common settings (40)"
    if alert == __TLS13_WRONG_VERSION:
        return "it has no TLS 1.3 (70)"
    if alert == 112:
        return "it does not know this name (112)"
    if alert == 116:
        return "it wants a certificate (116)"
    return f"alert {alert}"

def __tls13_whole(c: __Tls13Client) throws __Tls13Error:
    """The keys change after this message: nothing may follow it in its record.

    c: the connection.
    throws __Tls13Error: something does.
    """
    if len(c.messages) != 0:
        raise __Tls13Error("unexpected message", __TLS13_UNEXPECTED)

def __tls13_take_message(
    c: var __Tls13Client,
    message: list[uint8],
    authorities: list[__CertAuthority],
) throws __Tls13Error:
    """Take a whole message of the handshake.

    c: the connection.
    message: its bytes, with its type and length.
    authorities: whom to believe.
    throws __Tls13Error: it is not the one that comes now, or it is refused.
    """
    kind = int(message[0])
    var body = __Tls13Reader(message.clone(), 4)
    if c.state == __TLS13_IS_OPEN:
        __tls13_take_later(c, kind, body)
        return
    c.empty = 0
    if c.state == __TLS13_WAITS_HELLO and kind == __TLS13_SERVER_HELLO:
        __tls13_take_hello(c, body, message)
    elif c.state == __TLS13_WAITS_EXTENSIONS and kind == __TLS13_EXTENSIONS:
        __tls13_take_extensions(body)
        c.said.extend(message.clone())
        c.state = __TLS13_WAITS_CERTIFICATE
    elif c.state == __TLS13_WAITS_CERTIFICATE and kind == __TLS13_REQUEST and c.asked.is_none():
        __tls13_take_request(c, body)
        c.said.extend(message.clone())
    elif c.state == __TLS13_WAITS_CERTIFICATE and kind == __TLS13_CERTIFICATE:
        __tls13_take_certificate(c, body, authorities)
        c.said.extend(message.clone())
        c.state = __TLS13_WAITS_PROOF
    elif c.state == __TLS13_WAITS_PROOF and kind == __TLS13_PROOF:
        __tls13_take_proof(c, body)
        c.said.extend(message.clone())
        c.state = __TLS13_WAITS_FINISHED
    elif c.state == __TLS13_WAITS_FINISHED and kind == __TLS13_FINISHED:
        if not compare_digest(message[4:], __sched_finished(c.receiving, c.said)):
            raise __Tls13Error("the handshake was changed on the way", __TLS13_CANNOT_CHECK)
        __tls13_whole(c)
        c.said.extend(message.clone())
        __tls13_finish(c)
    else:
        raise __Tls13Error("unexpected message", __TLS13_UNEXPECTED)

def __tls13_read_extensions(
    body: var __Tls13Reader,
    known: list[int],
) -> dict[int, list[uint8]] throws __Tls13Error:
    """Read a list of extensions to the end of a message.

    body: the message, at the list.
    known: those that can come there: the server answers, it asks for nothing.
    returns: what each holds.
    throws __Tls13Error: the list is malformed, or has one twice, or another.
    """
    var inside = __Tls13Reader(body.vector(2), 0)
    body.end()
    var out: dict[int, list[uint8]] = {}
    while inside.at < len(inside.bytes):
        kind = inside.number(2)
        bytes = inside.vector(2)
        if kind in out:
            raise __Tls13Error("an extension came twice", __TLS13_ILLEGAL)
        if kind not in known:
            raise __Tls13Error(f"an extension that was not asked for ({kind})", __TLS13_NOT_ASKED)
        out[kind] = bytes
    return out

def __tls13_take_hello(
    c: var __Tls13Client,
    body: var __Tls13Reader,
    message: list[uint8],
) throws __Tls13Error:
    """Take the server's choices, and make the handshake's keys.

    c: the connection.
    body: the message.
    message: all its bytes.
    throws __Tls13Error: a choice is none that was offered.
    """
    older = __Tls13Error("the server has no TLS 1.3", __TLS13_WRONG_VERSION)
    if body.number(2) != __TLS13_OLD_VERSION:
        raise older
    random = body.piece(32)
    session = body.vector(1)
    cipher = body.number(2)
    compression = body.number(1)
    # older versions may have no extension at all
    if body.at == len(body.bytes):
        raise older
    # those of older versions are not read, so that the reason is the right one
    var look = __Tls13Reader(body.bytes.clone(), body.at)
    if not __tls13_has_version(look):
        raise older
    if random == sha256(encode_utf8(__TLS13_ASKS_AGAIN)):
        raise __Tls13Error("the server has no X25519", __TLS13_ILLEGAL)
    extensions = __tls13_read_extensions(body, [__TLS13_VERSIONS, __TLS13_KEY_SHARE])
    var version = __Tls13Reader(extensions[__TLS13_VERSIONS].clone(), 0)
    if version.number(2) != __TLS13_VERSION:
        raise older
    version.end()
    if session != c.session or compression != 0:
        raise __Tls13Error("the server answers something else", __TLS13_ILLEGAL)
    if cipher != __TLS13_CHACHA and cipher != __TLS13_AES:
        raise __Tls13Error("the server chose a cipher that was not offered", __TLS13_ILLEGAL)
    if __TLS13_KEY_SHARE not in extensions:
        raise __Tls13Error("the server sent no key", __TLS13_ILLEGAL)
    var share = __Tls13Reader(extensions[__TLS13_KEY_SHARE].clone(), 0)
    group = share.number(2)
    public = share.vector(2)
    share.end()
    if group != __TLS13_X25519 or len(public) != 32:
        raise __Tls13Error("the server chose another key exchange", __TLS13_ILLEGAL)
    shared = __x25519(c.secret, public)
    if shared.is_none():
        raise __Tls13Error("the server's key is not sound", __TLS13_ILLEGAL)
    __tls13_whole(c)
    c.secret = []
    c.cipher = cipher
    c.said.extend(message.clone())
    c.handshake = __sched_handshake_secret(shared.unwrap())
    c.sending = __sched_derive(c.handshake, "c hs traffic", c.said)
    c.receiving = __sched_derive(c.handshake, "s hs traffic", c.said)
    c.reading = [__sched_keys_of(c.receiving.clone(), __tls13_key_bytes(c))]
    c.writing = [__sched_keys_of(c.sending.clone(), __tls13_key_bytes(c))]
    c.state = __TLS13_WAITS_EXTENSIONS

def __tls13_key_bytes(c: __Tls13Client) -> int:
    """The size of the cipher's key.

    c: the connection.
    returns: in bytes.
    """
    return 32 if c.cipher == __TLS13_CHACHA else 16

def __tls13_has_version(body: var __Tls13Reader) -> bool throws __Tls13Error:
    """Whether a ServerHello says its version as TLS 1.3 does.

    body: the message, at its extensions.
    returns: true when it has the extension.
    throws __Tls13Error: the list is malformed.
    """
    var inside = __Tls13Reader(body.vector(2), 0)
    var found = false
    while inside.at < len(inside.bytes):
        kind = inside.number(2)
        inside.vector(2)
        found = found or kind == __TLS13_VERSIONS
    return found

def __tls13_take_extensions(body: var __Tls13Reader) throws __Tls13Error:
    """Take the server's answers to the extensions: none of them matters here.

    body: the message.
    throws __Tls13Error: there is one that answers nothing.
    """
    extensions = __tls13_read_extensions(body, [__TLS13_SERVER_NAME, __TLS13_GROUPS])
    if __TLS13_SERVER_NAME in extensions and len(extensions[__TLS13_SERVER_NAME]) != 0:
        raise __Tls13Error("malformed message", __TLS13_CANNOT_READ)

def __tls13_take_request(c: var __Tls13Client, body: var __Tls13Reader) throws __Tls13Error:
    """The server asks for a certificate: it will be told that there is none.

    c: the connection.
    body: the message.
    throws __Tls13Error: it is malformed.
    """
    context = body.vector(1)
    extensions = body.vector(2)
    body.end()
    if len(context) != 0 or len(extensions) == 0:
        raise __Tls13Error("malformed message", __TLS13_CANNOT_READ)
    c.asked = Some(context)

def __tls13_take_certificate(
    c: var __Tls13Client,
    body: var __Tls13Reader,
    authorities: list[__CertAuthority],
) throws __Tls13Error:
    """Check who the server is.

    c: the connection.
    body: the message.
    authorities: whom to believe.
    throws __Tls13Error: it is malformed, or the server is not believed.
    """
    if len(body.vector(1)) != 0:
        raise __Tls13Error("malformed message", __TLS13_CANNOT_READ)
    var inside = __Tls13Reader(body.vector(3), 0)
    body.end()
    var chain: list[list[uint8]] = []
    while inside.at < len(inside.bytes):
        chain.append(inside.vector(3))
        # nothing was asked for about a certificate
        if len(inside.vector(2)) != 0:
            raise __Tls13Error("an extension that was not asked for", __TLS13_NOT_ASKED)
    if len(chain) == 0:
        raise __Tls13Error("the server sent no certificate", __TLS13_CANNOT_READ)
    try:
        c.key = Some(__cert_check_server(chain, c.name, c.now, authorities))
    except __CertificateError as e:
        raise __Tls13Error(f"certificate refused: {e.message()}", __TLS13_BAD_CERTIFICATE)

def __tls13_take_proof(c: __Tls13Client, body: var __Tls13Reader) throws __Tls13Error:
    """Check that the server has the key of its certificate.

    c: the connection.
    body: the message.
    throws __Tls13Error: it is malformed, or proves nothing.
    """
    scheme = body.number(2)
    signature = body.vector(2)
    body.end()
    var signed = [uint8(0x20)] * 64
    signed.extend(encode_utf8("TLS 1.3, server CertificateVerify"))
    signed.append(uint8(0))
    signed.extend(sha256(c.said))
    key = c.key.unwrap()
    if not __tls13_proves(key, scheme, signed, signature):
        raise __Tls13Error("the server does not have its certificate's key", __TLS13_CANNOT_CHECK)

def __tls13_proves(
    key: __SigPublicKey,
    scheme: int,
    signed: list[uint8],
    signature: list[uint8],
) -> bool:
    """Whether a signature is the key's, in one of the ways that were offered for this use.

    key: the key.
    scheme: the way, by its number in the RFC.
    signed: what is signed.
    signature: the signature.
    returns: false also for a way that does not go with the key.
    """
    # in TLS 1.3 a curve has one hash
    if scheme == 0x0403:
        return (
            key.kind == __SIG_P256_KEY
            and __sig_verify(key, __SIG_ECDSA, __SIG_SHA256, signed, signature)
        )
    if scheme == 0x0503:
        return (
            key.kind == __SIG_P384_KEY
            and __sig_verify(key, __SIG_ECDSA, __SIG_SHA384, signed, signature)
        )
    if scheme == 0x0804:
        return __sig_verify(key, __SIG_PSS, __SIG_SHA256, signed, signature)
    if scheme == 0x0805:
        return __sig_verify(key, __SIG_PSS, __SIG_SHA384, signed, signature)
    if scheme == 0x0806:
        return __sig_verify(key, __SIG_PSS, __SIG_SHA512, signed, signature)
    if scheme == 0x0807:
        return __sig_verify(key, __SIG_ED25519, __SIG_SHA512, signed, signature)
    return false

def __tls13_finish(c: var __Tls13Client):
    """The server is the one it says, and the handshake whole: answer, and change the keys.

    c: the connection, whose `said` ends with the server's Finished.
    """
    # a word of older versions, for the machines on the way
    if len(c.session) > 0:
        __tls13_put(c.out, __TLS13_CHANGE, 1)
        __tls13_put(c.out, __TLS13_OLD_VERSION, 2)
        __tls13_put(c.out, 1, 2)
        __tls13_put(c.out, 1, 1)
    master = __sched_master_secret(c.handshake)
    reading = __sched_derive(master, "s ap traffic", c.said)
    writing = __sched_derive(master, "c ap traffic", c.said)
    if c.asked.is_some():
        nobody = __tls13_message_of(__TLS13_CERTIFICATE, [uint8(0)] * 4)
        __tls13_send(c, __TLS13_HANDSHAKE, nobody)
        c.said.extend(nobody.clone())
    __tls13_send(
        c,
        __TLS13_HANDSHAKE,
        __tls13_message_of(__TLS13_FINISHED, __sched_finished(c.sending, c.said)),
    )
    c.reading = [__sched_keys_of(reading, __tls13_key_bytes(c))]
    c.writing = [__sched_keys_of(writing, __tls13_key_bytes(c))]
    c.said = []
    c.handshake = []
    c.sending = []
    c.receiving = []
    c.state = __TLS13_IS_OPEN

def __tls13_take_later(
    c: var __Tls13Client,
    kind: int,
    body: var __Tls13Reader,
) throws __Tls13Error:
    """Take a message that comes after the handshake.

    c: the connection.
    kind: its type.
    body: the message.
    throws __Tls13Error: it is none that can come, or it is malformed.
    """
    __tls13_count_empty(c)
    if kind == __TLS13_TICKET:
        # for a resumption, which there is not
        body.number(4)
        body.number(4)
        body.vector(1)
        ticket = body.vector(2)
        body.vector(2)
        body.end()
        if len(ticket) == 0:
            raise __Tls13Error("malformed message", __TLS13_CANNOT_READ)
        return
    if kind != __TLS13_KEY_UPDATE:
        raise __Tls13Error("unexpected message", __TLS13_UNEXPECTED)
    asked = body.number(1)
    body.end()
    __tls13_whole(c)
    if asked > 1:
        raise __Tls13Error("malformed message", __TLS13_ILLEGAL)
    c.reading[0] = __sched_next_keys(c.reading[0])
    if asked == 1:
        __tls13_send_update(c)
