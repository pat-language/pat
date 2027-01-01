"""Certificates and chains: `pat test certificates_test.pat`, here.

Three sources: the certificates that OpenSSL made (testdata/certificates_sent.pem);
some of x509-limbo; and some made here, signed with Ed25519, for what OpenSSL does not make.
"""

DATA = "testdata/certificates"
GOOD = "good"
# 2027-01-01
NOW = 1798761600
YEAR = 31536000
HOST = "server.example.org"

# ---- what OpenSSL made

def file(name: str) -> list[uint8]:
    """A file of the test.

    name: the end of its name.
    returns: its bytes.
    """
    return read_bytes(DATA + name).expect("the tests run in this folder")

def sent() -> dict[str, list[uint8]]:
    """The certificates that servers send.

    returns: them, in DER, by name.
    """
    var all: dict[str, list[uint8]] = {}
    var name = ""
    var text = ""
    for line in (try decode_utf8(file("_sent.pem")) except "").split("\n"):
        if line.starts_with("-----BEGIN"):
            text = ""
        elif line.starts_with("-----END"):
            all[name] = from_base64(text)
        elif len(line) == 64 or text != "" or line.starts_with("MI"):
            text += line
        else:
            name = line
        if line.starts_with("-----END"):
            text = ""
    return all

def from_base64(text: str) -> list[uint8]:
    """Bytes.

    text: them, in base64.
    returns: the bytes.
    """
    return try b64decode(text) except []

def answer(
    chain: list[list[uint8]],
    host: str,
    now: int,
    authorities: list[__CertAuthority],
) -> str:
    """What is said of a server.

    chain: what it sent.
    host: the name that is asked for.
    now: the date.
    authorities: those that are trusted.
    returns: GOOD, or the reason.
    """
    try:
        _ = __cert_check_server(chain, host, now, authorities)
        return GOOD
    except __CertificateError as e:
        return e.reason

def reason_of(word: str) -> str:
    """The reason that a word of the cases means.

    word: the constant's name.
    returns: the reason.
    """
    return match word:
        case "GOOD": GOOD
        case "ANOTHER_NAME": __CERT_ANOTHER_NAME
        case "PAST": __CERT_PAST
        case "NOT_YET": __CERT_NOT_YET
        case "UNKNOWN_AUTHORITY": __CERT_UNKNOWN_AUTHORITY
        case "NOT_AUTHORITY": __CERT_NOT_AUTHORITY
        case "FALSE_SIGNATURE": __CERT_FALSE_SIGNATURE
        case "NOT_ACCEPTED": __CERT_NOT_ACCEPTED
        case "UNKNOWN_EXTENSION": __CERT_UNKNOWN_EXTENSION
        case "NOT_FOR_SERVERS": __CERT_NOT_FOR_SERVERS
        case "OUTSIDE": __CERT_OUTSIDE
        case "TOO_COSTLY": __CERT_TOO_COSTLY
        case _: f"no reason {word}"

def test_cases():
    """Each case has its answer, and each reason its case."""
    certificates = sent()
    authorities = __cert_read_authorities(file("_list.pem"))
    var seen: set[str] = set()
    var wrong = 0
    for line in (try decode_utf8(file("_cases.txt")) except "").split("\n"):
        if line == "":
            continue
        words = line.split(" ")
        got = answer([certificates[n].clone() for n in words[2:]], words[1], NOW, authorities)
        if got != reason_of(words[0]):
            print(f"{line}: {got}")
            wrong += 1
        seen.add(got)
    assert wrong == 0
    assert len(seen) == 12, f"{len(seen)} answers"

def test_key():
    """The key given is the server's, and not another of the chain."""
    certificates = sent()
    authorities = __cert_read_authorities(file("_list.pem"))
    for name, kind in [("rsa-256", __SIG_RSA_KEY), ("p256-256", __SIG_P256_KEY)]:
        try:
            key = __cert_check_server([certificates[name].clone()], HOST, NOW, authorities)
            assert key.kind == kind, name
        except __CertificateError as e:
            panic(e.message())

def test_dates():
    """A certificate counts from its first second to its last one, both included."""
    certificates = sent()
    authorities = __cert_read_authorities(file("_list.pem"))
    chain = [certificates["by-past"].clone()]
    good = [certificates["p256-256"].clone()]
    # 2020-01-01, 2120-01-01
    for now, wanted in [
        (1577836799, __CERT_NOT_YET),
        (1577836800, GOOD),
        (4733510400, GOOD),
        (4733510401, __CERT_PAST),
        (0, __CERT_NOT_YET),
        (-1, __CERT_NOT_YET),
    ]:
        got = answer(good, HOST, now, authorities)
        assert got == wanted, f"{now}: {got}"
    # its authority ends on 2021-01-01
    for now, wanted in [
        (1609459200, GOOD),
        (1609459201, __CERT_PAST),
        (1577836799, __CERT_NOT_YET),
    ]:
        got = answer(chain, HOST, now, authorities)
        assert got == wanted, f"{now}: {got}"

def test_names_asked():
    """A name that no host has is refused before the rest."""
    certificates = sent()
    authorities = __cert_read_authorities(file("_list.pem"))
    chain = [certificates["names"].clone()]
    assert answer(chain, "one.example.org", NOW, authorities) == GOOD
    for host in [
        "",
        ".",
        "one.example.org.",
        ".one.example.org",
        "one..example.org",
        "*.wild.example.org",
        "-one.example.org",
        "one-.example.org",
        "one.example.org\0",
        "one.example.org\0.net",
        "one example.org",
        "one.example.org:443",
        "oné.example.org",
        "192.0.2",
        "192.0.2.1.",
        "192.0.2.01",
        "192.0.2.256",
        "192.0.2.1.1",
        "3221225985",
        "0xc0.0.2.1",
        "[::1]",
        "::1",
        "a" * 64 + ".example.org",
        "a.example." * 26 + "org",
    ]:
        got = answer(chain, host, NOW, authorities)
        # 0xc0.0.2.1 ends with a number, as an address does
        assert got == __CERT_BAD_NAME, f"{host}: {got}"
    assert answer([], "one.example.org", NOW, authorities) == __CERT_MALFORMED
    assert answer(chain, "one.example.org", NOW, []) == __CERT_UNKNOWN_AUTHORITY

# ---- the list

def test_list():
    """The authorities that can be used are kept, whatever is between them."""
    list_file = file("_list.pem")
    # 14, without P-521, RSA of 1024 bits, no authority, no right to sign, a critical extension
    assert len(__cert_read_authorities(list_file)) == 9
    text = try decode_utf8(list_file) except ""
    assert len(__cert_read_authorities(encode_utf8(text.replace("\n", "\r\n")))) == 9
    var noise = encode_utf8("-----BEGIN CERTIFICATE-----\nMIIB\n-----BEGIN X509 CRL-----\nMIIB\n")
    noise.append(0xff)
    noise.extend(list_file.clone())
    assert len(__cert_read_authorities(noise)) == 9, "one cut short, and bytes that are not UTF-8"
    first = text.find("MI")
    assert len(__cert_read_authorities(encode_utf8(text[:first] + "*" + text[first:]))) == 8
    assert len(__cert_read_authorities(encode_utf8(text[:first] + "=" + text[first:]))) == 8
    assert len(__cert_read_authorities([])) == 0
    var most = 0
    for cut in range(0, len(list_file), 41):
        count = len(__cert_read_authorities(list_file[:cut]))
        assert count >= most and count <= most + 1
        most = count
    assert most >= 8

def test_purposes():
    """An authority for clients alone is not one for servers."""
    pem = file("_purposes.pem")
    all = __cert_read_authorities(pem)
    assert (
        len(all) == 1
        and hexlify(all[0].subject).ends_with(hexlify(encode_utf8("for serverAuth")))
    )

def test_cut():
    """A certificate that is cut at any length is refused, and so is one with a byte more."""
    certificates = sent()
    for name in ["p256-256", "pss-256", "middle-names"]:
        der = certificates[name].clone()
        for cut in range(len(der)):
            assert reading(der[:cut]) == __CERT_MALFORMED, f"{name} cut at {cut}"
        var more = der.clone()
        more.append(0)
        assert reading(more) == __CERT_MALFORMED
        assert reading(der) == GOOD

def reading(der: list[uint8]) -> str:
    """What is said of a certificate alone.

    der: its bytes.
    returns: GOOD, or the reason.
    """
    try:
        _ = __cert_read_certificate(der)
        return GOOD
    except __CertificateError as e:
        return e.reason

def test_each_byte():
    """No byte can change in what a server sends: all is signed, or is the signature. In an
    authority, the signature and the number may change, and not the name nor the key."""
    certificates = sent()
    authorities = __cert_read_authorities(file("_list.pem"))
    leaf = certificates["under-middle"].clone()
    middle = certificates["middle"].clone()
    assert answer([leaf.clone(), middle.clone()], HOST, NOW, authorities) == GOOD
    for i in range(len(leaf)):
        var changed = leaf.clone()
        changed[i] = changed[i] ^ uint8(1 << i % 8)
        assert answer([move changed, middle.clone()], HOST, NOW, authorities) != GOOD, f"leaf, {i}"
    for i in range(len(middle)):
        var changed = middle.clone()
        changed[i] = changed[i] ^ uint8(1 << i % 8)
        got = answer([leaf.clone(), move changed], HOST, NOW, authorities)
        assert got != GOOD, f"intermediate, {i}"

def test_mutations():
    """Bytes changed, removed, doubled at random: refused, without a panic."""
    certificates = sent()
    authorities = __cert_read_authorities(file("_list.pem"))
    var rng = chacha8(20270101)
    for name in ["under-middle", "pss-256", "names", "under-names"]:
        original = certificates[name].clone()
        for _ in range(150):
            var der = original.clone()
            for _ in range(rng.randrange(1, 5)):
                at = rng.randrange(0, len(der))
                kind = rng.randrange(0, 4)
                if kind == 0:
                    der[at] = uint8(rng.randrange(0, 256))
                elif kind == 1:
                    _ = der.pop(at)
                elif kind == 2:
                    der.insert(at, der[at])
                else:
                    size = rng.randrange(0, 20)
                    der.extend(der[at:at + size])
            if der == original:
                continue
            _ = reading(der)
            chain = [der.clone(), certificates["middle"].clone()]
            assert answer(chain, HOST, NOW, authorities) != GOOD, hexlify(der)

# ---- certificates made here, in hexadecimal

def tlv(tag: str, contents: str) -> str:
    """A value.

    tag: its tag.
    contents: its contents.
    returns: it, in DER.
    """
    size = len(contents) / 2
    if size < 128:
        return f"{tag}{size:02x}{contents}"
    if size < 256:
        return f"{tag}81{size:02x}{contents}"
    if size < 65536:
        return f"{tag}82{size:04x}{contents}"
    return f"{tag}83{size:06x}{contents}"

def text_of(text: str) -> str:
    """A text in hexadecimal.

    text: it.
    returns: its bytes.
    """
    return hexlify(encode_utf8(text))

def name_of(text: str) -> str:
    """A name with one part.

    text: the part.
    returns: the Name.
    """
    return tlv("30", tlv("31", tlv("30", "0603550403" + tlv("0c", text_of(text)))))

def extension(oid: str, contents: str, critical: bool) -> str:
    """An extension.

    oid: which one.
    contents: its value.
    critical: whether it is.
    returns: it.
    """
    return tlv("30", tlv("06", oid) + ("0101ff" if critical else "") + tlv("04", contents))

def dns(names: list[str]) -> str:
    """The other names of a server.

    names: DNS names.
    returns: the extension.
    """
    return extension("551d11", tlv("30", "".join([tlv("82", text_of(n)) for n in names])), false)

def constraints(permitted: list[str], excluded: list[str]) -> str:
    """Name constraints.

    permitted: the trees, each a GeneralName.
    excluded: the same.
    returns: the extension.
    """
    inside = "".join([tlv("30", n) for n in permitted])
    outside = "".join([tlv("30", n) for n in excluded])
    both = (
        (tlv("a0", inside) if inside != "" else "")
        + (tlv("a1", outside) if outside != "" else "")
    )
    return extension("551d1e", tlv("30", both), true)

def seed_of(number: int) -> list[uint8]:
    """A secret key.

    number: which one.
    returns: it.
    """
    return [uint8(number)] * 32

def key_of(number: int) -> str:
    """A public key.

    number: whose.
    returns: the SubjectPublicKeyInfo.
    """
    public = try ed25519_public_key(seed_of(number)) except []
    return tlv("30", "300506032b6570" + tlv("03", "00" + hexlify(public)))

ALGORITHM = "300506032b6570"
DATES = "301e170d3230303130313030303030305a170d3330303130313030303030305a"
AUTHORITY = "300f0603551d130101ff040530030101ff"

@clone
class Made:
    """The parts of a certificate to make, each in DER, whole.

    version: 3.
    serial: the certificate's number.
    algorithm: the way to sign said inside, Ed25519.
    issuer: who signs.
    dates: from 2020 to 2030.
    subject: whose key it is.
    key: the SubjectPublicKeyInfo.
    numbers: the unique identifiers.
    extensions: one after the other.
    last: what follows the extensions.
    outside: the algorithm said outside; as inside when it is empty.
    unused: the first byte of the signature, the count of bits that are not used.
    after: what follows the signature.
    signer: whose secret key signs.
    """
    version: str = "a003020102"
    serial: str = "020101"
    algorithm: str = ALGORITHM
    issuer: str = ""
    dates: str = DATES
    subject: str = ""
    key: str = ""
    numbers: str = ""
    extensions: str = ""
    last: str = ""
    outside: str = ""
    unused: str = "00"
    after: str = ""
    signer: int = 1

    def der(self) -> list[uint8]:
        """Sign it.

        returns: the certificate.
        """
        all = tlv("a3", tlv("30", self.extensions)) if self.extensions != "" else ""
        signed = tlv(
            "30",
            self.version + self.serial + self.algorithm + self.issuer + self.dates + self.subject + self.key + self.numbers + all + self.last,
        )
        proof = try ed25519_sign(seed_of(self.signer), bytes_of(signed)) except []
        outside = self.algorithm if self.outside == "" else self.outside
        signature = tlv("03", self.unused + hexlify(proof))
        return bytes_of(tlv("30", signed + outside + signature + self.after))

def bytes_of(text: str) -> list[uint8]:
    """Bytes.

    text: them, in hexadecimal.
    returns: the bytes.
    """
    return try unhexlify(text) except []

def made_server(extensions: str) -> Made:
    """A server's certificate, number 2, signed by authority 1.

    extensions: its extensions.
    returns: its parts.
    """
    return Made(
        issuer = name_of("one"),
        subject = name_of("server"),
        key = key_of(2),
        extensions = extensions,
    )

def made_authority(extensions: str) -> Made:
    """Authority 1.

    extensions: its extensions, but that it is an authority.
    returns: its parts.
    """
    return Made(
        issuer = name_of("one"),
        subject = name_of("one"),
        key = key_of(1),
        extensions = AUTHORITY + extensions,
    )

def trusted(made: Made) -> list[__CertAuthority]:
    """A list of one authority.

    made: its certificate.
    returns: the list, empty when it cannot be used.
    """
    text = b64encode(made.der())
    return __cert_read_authorities(
        encode_utf8(f"-----BEGIN CERTIFICATE-----\n{text}\n-----END CERTIFICATE-----\n"),
    )

def test_made():
    """What is made here is as good as what OpenSSL makes."""
    assert answer([made_server(dns([HOST])).der()], HOST, NOW, trusted(made_authority(""))) == GOOD
    var other = made_server(dns([HOST]))
    other.signer = 3
    got = answer([other.der()], HOST, NOW, trusted(made_authority("")))
    assert got == __CERT_FALSE_SIGNATURE, got

def test_forms():
    """Each part of a certificate has one form."""
    good = made_server(dns([HOST]))
    var wrong: list[(str, Made)] = []
    for what, version in [
        ("no version", ""),
        ("version 1", "a003020100"),
        ("version 2", "a003020101"),
        ("version 4", "a003020103"),
        ("a version and more", "a006020102020102"),
        ("a version in a long form", "a00402020002"),
    ]:
        var m = good.clone()
        m.version = version
        wrong.append((what, move m))
    for what, serial in [
        ("no number", ""),
        ("an empty number", "0200"),
        ("a number in a long form", "02020001"),
        ("a number of 22 bytes", "021600" + "81" * 21),
    ]:
        var m = good.clone()
        m.serial = serial
        wrong.append((what, move m))
    for what, algorithm in [
        ("another algorithm outside", "300a06082a8648ce3d040302"),
        ("a parameter outside", "300706032b65700500"),
    ]:
        var m = good.clone()
        m.outside = algorithm
        wrong.append((what, move m))
    for what, algorithm in [
        ("Ed25519 with a parameter", "300706032b65700500"),
        ("ECDSA with a parameter", "300c06082a8648ce3d0403020500"),
        ("RSA with another parameter", "300e06092a864886f70d01010b020100"),
        ("no algorithm", "3000"),
        ("an algorithm cut short", "300406022b86"),
    ]:
        var m = good.clone()
        m.algorithm = algorithm
        wrong.append((what, move m))
    for what, name in [
        ("no issuer", "3000"),
        ("a name that is a set", "3100"),
        ("an empty part", "30023100"),
        ("a part without a text", tlv("30", tlv("31", tlv("30", "0603550403")))),
        ("a part with two", tlv("30", tlv("31", tlv("30", "06035504030c01410c0141")))),
        ("a part that is no set", tlv("30", tlv("30", tlv("30", "06035504030c0141")))),
    ]:
        var m = good.clone()
        m.issuer = name
        wrong.append((what, m.clone()))
        if name != "3000":
            m = good.clone()
            m.subject = name
            wrong.append((what + ", the subject", move m))
    first = "170d3230303130313030303030305a"
    for what, dates in [
        ("one date", tlv("30", first)),
        ("three dates", tlv("30", first * 3)),
        ("a date without Z", tlv("30", first + tlv("17", text_of("3001010000000")))),
        ("a date without seconds", tlv("30", first + tlv("17", text_of("3001010000Z")))),
        ("the 30th of February", tlv("30", first + tlv("17", text_of("300230000000Z")))),
        ("a date that is a text", tlv("30", first + tlv("0c", text_of("300101000000Z")))),
    ]:
        var m = good.clone()
        m.dates = dates
        wrong.append((what, move m))
    for what, key in [
        ("a key with a parameter", tlv("30", "300706032b65700500" + tlv("03", "00" + "11" * 32))),
        ("a key of 31 bytes", tlv("30", ALGORITHM + tlv("03", "00" + "11" * 31))),
        ("a key with bits that are not used", tlv("30", ALGORITHM + tlv("03", "01" + "10" * 32))),
        ("a key and more", tlv("30", ALGORITHM + tlv("03", "00" + "11" * 32) + "0500")),
        ("RSA without NULL", tlv("30", "300b06092a864886f70d010101" + tlv("03", "003003020103"))),
        (
            "RSA without an exponent",
            tlv("30", "300d06092a864886f70d0101010500" + tlv("03", "003003020103")),
        ),
        (
            "a point that is not of the curve",
            tlv("30", "301306072a8648ce3d020106082a8648ce3d030107" + tlv("03", "0004" + "11" * 64)),
        ),
        (
            "half a point",
            tlv("30", "301306072a8648ce3d020106082a8648ce3d030107" + tlv("03", "0002" + "11" * 32)),
        ),
    ]:
        var m = good.clone()
        m.key = key
        wrong.append((what, move m))
    names = dns([HOST])
    for what, extensions in [
        ("an extension twice", names + names),
        ("an unknown extension twice", names + extension("2a0304", "0500", false) * 2),
        ("no extension in the list", "00"),
        ("an extension without a value", names + tlv("30", "06032a0304")),
        ("an extension and more", names + tlv("30", "06032a030404000500")),
        ("critical that is not true", names + tlv("30", "06032a03040101010400")),
        ("an authority and more", extension("551d13", "30030101ff0500", true)),
        ("an authority that is 1", extension("551d13", "3003010101", true)),
        ("a length below 0", extension("551d13", "30060101ff0201ff", true)),
        ("a usage of no byte", extension("551d0f", "0300", true)),
        ("a usage with a bit past its end", extension("551d0f", "03020107", true)),
        ("no extended usage", extension("551d25", "3000", false)),
        ("an extended usage that is a text", extension("551d25", "30030c0141", false)),
        ("no other name", extension("551d11", "3000", false)),
        ("other names and more", extension("551d11", tlv("30", "820161") + "0500", false)),
        ("an address of 5 bytes", extension("551d11", tlv("30", "87050102030405"), false)),
        ("an unknown kind of name", extension("551d11", tlv("30", "890161"), false)),
        ("a name that is not in ASCII", extension("551d11", tlv("30", "8202c3a9"), false)),
        ("a name cut short", extension("551d11", "3003820561", false)),
        ("constraints on a server", names + constraints([tlv("82", text_of("example.org"))], [])),
        ("empty constraints", AUTHORITY + extension("551d1e", "3000", true)),
        ("constraints with an empty list", AUTHORITY + extension("551d1e", "3002a000", true)),
        (
            "a constraint with a depth",
            AUTHORITY + extension("551d1e", "3008a00630048200800100", true),
        ),
        ("a constraint with a star", AUTHORITY + constraints([tlv("82", text_of("*.a.org"))], [])),
        ("a constraint that is a dot", AUTHORITY + constraints([tlv("82", "2e")], [])),
        ("a constraint of 4 bytes", AUTHORITY + constraints([tlv("87", "0a000000")], [])),
        ("a mask with a hole", AUTHORITY + constraints([tlv("87", "0a000000ff00ff00")], [])),
    ]:
        var m = good.clone()
        m.extensions = extensions
        wrong.append((what, move m))
    var m = good.clone()
    m.last = "0500"
    wrong.append(("something after the extensions", m.clone()))
    m = good.clone()
    m.after = "0500"
    wrong.append(("something after the signature", m.clone()))
    m = good.clone()
    m.unused = "01"
    wrong.append(("a signature with bits that are not used", m.clone()))
    m = made_authority("")
    m.subject = "3000"
    wrong.append(("an authority without a name", m.clone()))
    m = good.clone()
    m.extensions = names + "".join([extension(f"2a03{i:02x}", "0500", false) for i in range(64)])
    wrong.append(("65 extensions", m.clone()))
    m.extensions = names + extension("2a0304", "00" * 65536, false)
    wrong.append(("more than 64 KB", m.clone()))

    var missed = 0
    for what, one in wrong:
        got = reading(one.der())
        if got != __CERT_MALFORMED:
            print(f"{what}: {got}")
            missed += 1
    assert missed == 0
    assert reading(good.der()) == GOOD

def test_harmless_forms():
    """What is unusual and allowed."""
    good = made_server(dns([HOST]))
    authorities = trusted(made_authority(""))
    var right: list[(str, Made)] = []
    for what, serial in [
        ("number 0", "020100"),
        ("a number below 0", "020180"),
        ("20 bytes", "0214" + "71" * 20),
        ("21 bytes", "021500" + "81" * 20),
    ]:
        var m = good.clone()
        m.serial = serial
        right.append((what, move m))
    var m = good.clone()
    m.numbers = "8102000182020002"
    right.append(("unique identifiers", m.clone()))
    m = good.clone()
    m.subject = "3000"
    right.append(("no subject", m.clone()))
    m = good.clone()
    m.dates = tlv(
        "30",
        tlv("18", text_of("20200101000000Z")) + tlv("18", text_of("99991231235959Z")),
    )
    right.append(("no end", m.clone()))
    for what, more in [
        ("not critical, and written so", tlv("30", "06032a03040101000400")),
        ("no authority, and written so", extension("551d13", "3003010100", true)),
        ("no authority", extension("551d13", "3000", true)),
        ("an extension that is not known", extension("2a0304", "deadbeef", false)),
    ]:
        m = good.clone()
        m.extensions = dns([HOST]) + more
        right.append((what, m.clone()))
    for what, one in right:
        got = answer([one.der()], HOST, NOW, authorities)
        assert got == GOOD, f"{what}: {got}"

def test_near_names():
    """Names that are nearly the one that is asked for."""
    authorities = trusted(made_authority(""))
    for name, host, wanted in [
        ("example.org", "example.org", GOOD),
        ("example.org", "server.example.org", __CERT_ANOTHER_NAME),
        ("server.example.org", "example.org", __CERT_ANOTHER_NAME),
        ("ver.example.org", "server.example.org", __CERT_ANOTHER_NAME),
        ("server.example.org.", "server.example.org", __CERT_ANOTHER_NAME),
        ("server.example.org\0", "server.example.org", __CERT_ANOTHER_NAME),
        ("server.example.org\0.net", "server.example.org", __CERT_ANOTHER_NAME),
        ("*.example.org", "x-1.example.org", GOOD),
        ("*.example.org", ".example.org", __CERT_BAD_NAME),
        ("localhost", "localhost", GOOD),
        ("", "localhost", __CERT_ANOTHER_NAME),
        ("a.bc", "97.46.98.99", __CERT_ANOTHER_NAME),
    ]:
        # the bytes of this name are those of the address

        got = answer([made_server(dns([name])).der()], host, NOW, authorities)
        assert got == wanted, f"{name} for {host}: {got}"

def test_constraints_above():
    """Constraints count for all that is below, an intermediate's own names too, and not for
    an authority that signs its own name."""
    authorities = trusted(made_authority(constraints([tlv("82", text_of("example.org"))], [])))
    var leaf = made_server(dns([HOST]))
    leaf.issuer = name_of("middle")
    leaf.signer = 5
    for subject, name, wanted in [
        ("middle", "a.example.org", GOOD),
        ("middle", "a.example.net", __CERT_OUTSIDE),
        ("one", "a.example.net", GOOD),
    ]:
        var middle = made_authority(dns([name]))
        middle.subject = name_of(subject)
        middle.key = key_of(5)
        leaf.issuer = name_of(subject)
        got = answer([leaf.der(), middle.der()], HOST, NOW, authorities)
        assert got == wanted, f"{subject}, {name}: {got}"
    # a server of its authority's name is a server
    leaf = made_server(dns(["a.example.net"]))
    leaf.subject = name_of("one")
    assert answer([leaf.der()], "a.example.net", NOW, authorities) == __CERT_OUTSIDE

def test_constraints():
    """Names and the trees that they have to be in, or not."""
    for permitted, excluded, names, wanted in [
        ("", "", "a.org", GOOD),
        ("org", "", "a.org", GOOD),
        ("a.org", "", "a.org", GOOD),
        ("A.ORG", "", "b.a.org", GOOD),
        ("a.org", "", "ba.org", __CERT_OUTSIDE),
        ("a.org", "", "org", __CERT_OUTSIDE),
        ("b.org,a.org", "", "a.org", GOOD),
        ("b.org,a.org", "", "a.org,c.org", __CERT_OUTSIDE),
        ("a.org", "", "*.a.org", GOOD),
        ("b.a.org", "", "*.a.org", __CERT_OUTSIDE),
        (".org", "", "a.org", GOOD),
        (".a.org", "", "a.org", __CERT_OUTSIDE),
        (".a.org", "", "b.a.org", GOOD),
        (".a.org", "", "*.a.org", GOOD),
        ("", "a.org", "a.org", __CERT_OUTSIDE),
        ("", "a.org", "b.A.org", __CERT_OUTSIDE),
        ("", ".a.org", "a.org", __CERT_OUTSIDE),
        ("", ".a.org", "b.a.org", __CERT_OUTSIDE),
        ("", "a.org", "ba.org", GOOD),
        ("", "b.a.org", "*.a.org", __CERT_OUTSIDE),
        ("", "b.c.org", "*.a.org", GOOD),
        ("org", "a.org", "b.org", GOOD),
        ("org", "a.org", "a.org", __CERT_OUTSIDE),
        ("a.org", "", "b.org,b..a.org", __CERT_OUTSIDE),
        ("a.org", "", "b.a.org,c..a.org", __CERT_OUTSIDE),
        ("", "b.org", "a.org,c..d.org", __CERT_OUTSIDE),
    ]:
        # a dot ahead: below the name alone

        # a name that cannot be a host's is nowhere

        trees = [[tlv("82", text_of(n)) for n in l.split(",") if n != ""] for l in [permitted, excluded]]
        more = constraints(trees[0], trees[1]) if permitted + excluded != "" else ""
        authorities = trusted(made_authority(more))
        assert len(authorities) == 1
        hosts = names.split(",")
        host = hosts[0].replace("*", "x")
        got = answer([made_server(dns(hosts)).der()], host, NOW, authorities)
        assert got == wanted, f"{permitted} but {excluded}: {names}: {got}"
    # every name, and the whole of IPv4 and of IPv6, excluded
    everything = trusted(made_authority(constraints([], ["8200"])))
    assert answer([made_server(dns([HOST])).der()], HOST, NOW, everything) == __CERT_OUTSIDE
    no_address = trusted(
        made_authority(constraints([], [tlv("87", "00" * 8), tlv("87", "00" * 32)])),
    )
    assert answer([made_server(dns([HOST])).der()], HOST, NOW, no_address) == GOOD
    for address, wanted in [("c0000201", __CERT_OUTSIDE), ("20" * 16, __CERT_OUTSIDE)]:
        both = extension("551d11", tlv("30", tlv("82", text_of(HOST)) + tlv("87", address)), false)
        got = answer([made_server(both).der()], HOST, NOW, no_address)
        assert got == wanted, f"{address}: {got}"
    # IPv6 is permitted, which leaves no IPv4
    only_6 = trusted(made_authority(constraints([tlv("87", "00" * 32)], [])))
    address = extension("551d11", tlv("30", tlv("87", "c0000201")), false)
    assert answer([made_server(address).der()], "192.0.2.1", NOW, only_6) == __CERT_OUTSIDE

# ---- costs

def test_hostile():
    """A chain made to cost much costs little."""
    authorities = trusted(made_authority(""))
    var leaf = made_server(dns([HOST]))
    leaf.issuer = name_of("many")
    # as many as can be looked at, all of the name that is looked for
    var chain = [leaf.der()]
    for i in range(100):
        var m = made_authority("")
        m.subject = name_of("many")
        m.issuer = name_of("many")
        m.key = key_of(9)
        m.serial = f"0201{i % 100:02x}"
        m.signer = 9
        chain.append(m.der())
    assert answer(chain, HOST, NOW, authorities) == __CERT_TOO_COSTLY, "false signatures"
    # and all of the key that signed it: a path goes on through each of them
    leaf.signer = 9
    chain[0] = leaf.der()
    assert answer(chain, HOST, NOW, authorities) == __CERT_TOO_COSTLY, "true signatures"

    # names and constraints by the thousand
    trees = [tlv("82", text_of(f"n{i}.net")) for i in range(1000)]
    many = trusted(made_authority(constraints([], trees)))
    assert len(many) == 1
    names = [HOST]
    assert answer([made_server(dns(names)).der()], HOST, NOW, many) == GOOD
    lots = [HOST if i == 0 else f"h{i}.org" for i in range(1000)]
    assert answer([made_server(dns(lots)).der()], HOST, NOW, many) == __CERT_TOO_COSTLY

def test_furthest():
    """The reason is that of the path that came furthest, in any order."""
    authorities = trusted(made_authority(""))
    var leaf = made_server(dns([HOST]))
    leaf.issuer = name_of("middle")
    leaf.signer = 5
    var middle = made_authority("")
    middle.subject = name_of("middle")
    middle.key = key_of(5)
    assert answer([leaf.der(), middle.der()], HOST, NOW, authorities) == GOOD
    var old = middle.clone()
    old.dates = tlv("30", "170d3230303130313030303030305a170d3231303130313030303030305a")
    var false_one = middle.clone()
    false_one.signer = 7
    var other_key = middle.clone()
    other_key.key = key_of(6)
    var no_right = middle.clone()
    no_right.extensions = dns(["a.org"])
    var broken = middle.clone()
    broken.extensions = AUTHORITY + extension("2a0304", "0500", true)
    for first, second, wanted in [
        (old.der(), no_right.der(), __CERT_NOT_AUTHORITY),
        (old.der(), other_key.der(), __CERT_FALSE_SIGNATURE),
        (no_right.der(), other_key.der(), __CERT_FALSE_SIGNATURE),
        (other_key.der(), false_one.der(), __CERT_FALSE_SIGNATURE),
        (broken.der(), no_right.der(), __CERT_NOT_AUTHORITY),
        (broken.der(), broken.der(), __CERT_UNKNOWN_EXTENSION),
        (old.der(), middle.der(), GOOD),
        (other_key.der(), middle.der(), GOOD),
        (false_one.der(), middle.der(), GOOD),
        (no_right.der(), middle.der(), GOOD),
        (broken.der(), middle.der(), GOOD),
    ]:
        for chain in [[first.clone(), second.clone()], [second.clone(), first.clone()]]:
            var all = [leaf.der()]
            all.extend(chain.clone())
            got = answer(all, HOST, NOW, authorities)
            assert got == wanted, f"{wanted}: {got}"

def test_many_sent():
    """One that is sent again and again counts once, and those past __CERT_MOST_SENT not at all."""
    authorities = trusted(made_authority(""))
    var leaf = made_server(dns([HOST]))
    leaf.issuer = name_of("middle")
    leaf.signer = 5
    var middle = made_authority("")
    middle.subject = name_of("middle")
    middle.key = key_of(5)
    var other = middle.clone()
    other.key = key_of(6)
    var chain = [other.der()] * (__CERT_MOST_SENT - 1)
    chain[0] = leaf.der()
    chain.append(middle.der())
    assert answer(chain, HOST, NOW, authorities) == GOOD
    # others that cannot be read, all different
    for i in range(1, __CERT_MOST_SENT - 1):
        chain[i] = [0x30, uint8(i)]
    assert answer(chain, HOST, NOW, authorities) == GOOD
    chain.insert(1, [0x30, 0xff])
    assert answer(chain, HOST, NOW, authorities) == __CERT_UNKNOWN_AUTHORITY

# ---- x509-limbo

# the cases where the answer is not x509-limbo's, and why
DIFFERENCES = [
    ("pathlen::validation-ignores-pathlen-in-leaf", "its key may not sign, which TLS 1.3 needs"),
    ("rfc5280::ca-as-leaf", "the same"),
    ("rfc5280::nc::permitted-ipv6-match", "no IPv6 address can be asked for"),
    ("rfc5280::nc::permitted-dns-match-noncritical", "constraints count, critical or not"),
    ("rfc5280::nc::invalid-dnsname-leading-period", "an authority in use has such constraints"),
    ("rfc5280::pc::ica-noncritical-pc", "policies are not read unless they are critical"),
    ("rfc5280::san::noncritical-with-empty-subject", "a form that changes nothing"),
    ("rfc5280::san::underscore-dns", "some hosts have such names"),
    ("rfc5280::serial::zero", "old authorities have it"),
    ("rfc5280::root-non-critical-basic-constraints", "old authorities have it"),
    ("rfc5280::leaf-ku-keycertsign", "it still may not sign certificates"),
    ("webpki::cn::ipv4-hex-mismatch", "the common name is not looked at"),
    ("webpki::cn::ipv4-leading-zeros-mismatch", "the same"),
    ("webpki::cn::punycode-not-in-san", "the same"),
    ("webpki::cn::utf8-vs-punycode-mismatch", "the same"),
    ("webpki::cn::not-in-san", "the same"),
    ("webpki::cn::case-mismatch", "the same"),
    ("webpki::eku::ee-anyeku", "what authorities of the web promise, and no danger"),
    ("webpki::eku::ee-critical-eku", "the same"),
    ("webpki::eku::ee-without-eku", "the same"),
    ("webpki::eku::root-has-eku", "the same"),
    ("webpki::san::san-critical-with-nonempty-subject", "the same"),
    ("webpki::malformed-aia", "where to ask for more: not read"),
    ("webpki::forbidden-rsa-not-divisible-by-8-in-root", "as strong as another"),
    ("webpki::forbidden-rsa-key-not-divisible-by-8-in-leaf", "the same"),
    ("webpki::ee-basicconstraints-ca", "an authority may be a server"),
    ("webpki::san::public-suffix-multi-label-wildcard-san", "no list of public suffixes"),
]

def test_limbo():
    """The cases of x509-limbo have its answer, but for those above."""
    lines = (try decode_utf8(file("_limbo.txt")) except "").split("\n")
    count = lines[1].parse_int().unwrap_or(0)
    all = [from_base64(text) for text in lines[2:count + 2]]
    var differences = {name: why for name, why in DIFFERENCES}
    var cases = 0
    var wrong = 0
    for line in lines[count + 2:]:
        if line == "":
            continue
        parts = line.split("|")
        var pem = ""
        for i in parts[4].split(","):
            pem += f"-----BEGIN CERTIFICATE-----{lines[2 + i.parse_int().unwrap()]}-----END CERTIFICATE-----"
        chain = [all[i.parse_int().unwrap()].clone() for i in parts[5].split(",")]
        now = parts[3].parse_int().unwrap()
        got = answer(chain, parts[2], now, __cert_read_authorities(encode_utf8(pem)))
        is_expected = (got == GOOD) == (parts[1] == "SUCCESS")
        is_known = differences.remove(parts[0]).is_some()
        if is_expected == is_known:
            print(f"{parts[0]}: {got}, not {parts[1]}; known: {is_known}")
            wrong += 1
        cases += 1
    for name in differences.keys():
        print(f"{name} is not there")
        wrong += 1
    assert wrong == 0
    assert cases == 85, f"{cases} cases"
