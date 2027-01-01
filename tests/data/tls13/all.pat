"""The tests of the files beside this one in one program, compiled once and as a
program is (tests/freestanding_target.rs); `pat test` runs them one by one.
"all" runs those that pass; "aes_test.test_long_key", one that ends with a panic."""

import aes_test
import certificates_test
import chacha_test
import client_test
import der_test
import numbers_test
import schedule_test
import signatures_test
import x25519_test

def main() throws ValueError, __DerError:
    """Run them.

    throws ValueError: never, unless a test fails.
    throws __DerError: never, unless a test fails.
    """
    match argv()[0]:
        case "aes_test.test_long_key":
            aes_test.test_long_key()
        case "aes_test.test_short_key":
            aes_test.test_short_key()
        case "aes_test.test_short_nonce":
            aes_test.test_short_nonce()
        case "aes_test.test_long_nonce":
            aes_test.test_long_nonce()
        case "chacha_test.test_short_key":
            chacha_test.test_short_key()
        case "chacha_test.test_long_key":
            chacha_test.test_long_key()
        case "chacha_test.test_short_nonce":
            chacha_test.test_short_nonce()
        case "chacha_test.test_long_nonce":
            chacha_test.test_long_nonce()
        case "numbers_test.test_place":
            numbers_test.test_place()
        case "numbers_test.test_empty_field":
            numbers_test.test_empty_field()
        case "numbers_test.test_power_place":
            numbers_test.test_power_place()
        case "x25519_test.test_short_secret":
            x25519_test.test_short_secret()
        case "x25519_test.test_long_secret":
            x25519_test.test_long_secret()
        case "x25519_test.test_short_public":
            x25519_test.test_short_public()
        case "x25519_test.test_long_public":
            x25519_test.test_long_public()
        case _:
            aes_test.test_specification()
            aes_test.test_wycheproof()
            aes_test.test_lengths()
            aes_test.test_changes()
            certificates_test.test_cases()
            certificates_test.test_key()
            certificates_test.test_dates()
            certificates_test.test_names_asked()
            certificates_test.test_list()
            certificates_test.test_purposes()
            certificates_test.test_cut()
            certificates_test.test_each_byte()
            certificates_test.test_mutations()
            certificates_test.test_made()
            certificates_test.test_forms()
            certificates_test.test_harmless_forms()
            certificates_test.test_near_names()
            certificates_test.test_constraints_above()
            certificates_test.test_constraints()
            certificates_test.test_hostile()
            certificates_test.test_furthest()
            certificates_test.test_many_sent()
            certificates_test.test_limbo()
            chacha_test.test_rfc()
            chacha_test.test_wycheproof()
            chacha_test.test_lengths()
            chacha_test.test_changes()
            chacha_test.test_poly1305()
            chacha_test.test_erase()
            client_test.test_sessions()
            client_test.test_who()
            client_test.test_cuts()
            client_test.test_damage()
            client_test.test_records()
            client_test.test_good_plans()
            client_test.test_bad_plans()
            client_test.test_told()
            client_test.test_ways()
            client_test.test_out()
            client_test.test_worn_keys()
            client_test.test_before()
            client_test.test_published()
            client_test.test_noise()
            der_test.test_lengths()
            der_test.test_inside()
            der_test.test_walk()
            der_test.test_whole()
            der_test.test_same()
            der_test.test_boolean()
            der_test.test_integer()
            der_test.test_bits()
            der_test.test_oid()
            der_test.test_time()
            der_test.test_any_bytes()
            numbers_test.test_python()
            numbers_test.test_same_place()
            numbers_test.test_own_places()
            numbers_test.test_moduli()
            numbers_test.test_load()
            numbers_test.test_compare()
            numbers_test.test_lengths()
            schedule_test.test_hkdf()
            schedule_test.test_handshake()
            schedule_test.test_nonces()
            signatures_test.test_pkcs1()
            signatures_test.test_pss()
            signatures_test.test_ecdsa()
            signatures_test.test_ed25519()
            signatures_test.test_own()
            signatures_test.test_rfc8448()
            signatures_test.test_changed()
            signatures_test.test_hostile()
            signatures_test.test_der()
            signatures_test.test_ecdsa_range()
            signatures_test.test_same_as_std()
            signatures_test.test_points()
            signatures_test.test_point_above()
            signatures_test.test_rsa_keys()
            signatures_test.test_zeros_ahead()
            signatures_test.test_ed25519_keys()
            signatures_test.test_sha384()
            signatures_test.test_sha384_long()
            signatures_test.test_digest()
            x25519_test.test_rfc()
            x25519_test.test_rfc_chain()
            x25519_test.test_rfc_exchange()
            x25519_test.test_wycheproof()
            x25519_test.test_ignored_bits()
            print("all passed")
