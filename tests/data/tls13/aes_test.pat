"""AES-128-GCM on the host: `pat test aes_test.pat`, here."""

from chacha_test import check_cases, check_changes, check_lengths, sample

def test_specification():
    """The examples of GCM's specification with this size of key and of nonce."""
    check_cases(__aes_gcm_seal, __aes_gcm_open, embed_str("testdata/aes_gcm_cases.txt"), 4, 0)

def test_wycheproof():
    """Project Wycheproof's: 40 to seal and open, 27 whose tag is wrong."""
    check_cases(__aes_gcm_seal, __aes_gcm_open, embed_str("testdata/aes_wycheproof.txt"), 40, 27)

def test_lengths():
    """Every length up to 300, and some round 16 KB."""
    check_lengths(__aes_gcm_seal, __aes_gcm_open, embed_str("testdata/aes_lengths.txt"), 16)

def test_changes():
    """Nothing opens that was changed."""
    check_changes(__aes_gcm_seal, __aes_gcm_open, 16)

@panics("a key of AES-128-GCM is 16 bytes")
def test_long_key():
    """A key of AES-256 is a mistake of the program."""
    print(__aes_gcm_seal(sample(32, 1), sample(12, 2), [], []))

@panics("a key of AES-128-GCM is 16 bytes")
def test_short_key():
    """So is a shorter one, to open too."""
    print(__aes_gcm_open(sample(15, 1), sample(12, 2), [], sample(40, 3)))

@panics("a nonce of AES-128-GCM is 12 bytes")
def test_short_nonce():
    """GCM has a way to take a nonce of 8 bytes; TLS never asks for it."""
    print(__aes_gcm_seal(sample(16, 1), sample(8, 2), [], []))

@panics("a nonce of AES-128-GCM is 12 bytes")
def test_long_nonce():
    """Nor for one of 16."""
    print(__aes_gcm_open(sample(16, 1), sample(16, 2), [], sample(40, 3)))
