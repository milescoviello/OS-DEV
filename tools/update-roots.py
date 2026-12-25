#!/usr/bin/env python3
"""usage: update-roots.py BUNDLE.pem > crates/tls/src/roots.der

Keeps the name and the public key of every certificate in a bundle of Mozilla's TLS roots, such as
/etc/ssl/certs/ca-certificates.crt. Each becomes a DER sequence of the two."""
import base64, re, sys

SEQUENCE, VERSION = 0x30, 0xA0


def element(der, at):
    """The tag, the start of the content, and the end of the element at `at`."""
    tag, length, start = der[at], der[at + 1], at + 2
    if length & 0x80:
        count = length & 0x7F
        length, start = int.from_bytes(der[start:start + count], 'big'), start + count
    return tag, start, start + length


def parts(der, start, end):
    while start < end:
        tag, _, after = element(der, start)
        yield tag, der[start:after]
        start = after


def name_and_key(certificate):
    _, start, _ = element(certificate, 0)
    _, start, end = element(certificate, start)
    fields = [field for tag, field in parts(certificate, start, end) if tag != VERSION]
    _serial, _algorithm, _issuer, _validity, subject, key = fields[:6]
    return subject + key


def sequence(content):
    length = len(content).to_bytes((len(content).bit_length() + 7) // 8, 'big')
    header = bytes([len(content)]) if len(content) < 0x80 else bytes([0x80 | len(length)]) + length
    return bytes([SEQUENCE]) + header + content


bundle = open(sys.argv[1]).read()
certificates = re.findall(r'-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----', bundle, re.S)
roots = sorted({sequence(name_and_key(base64.b64decode(certificate))) for certificate in certificates})
sys.stdout.buffer.write(b''.join(roots))
print(f'{len(roots)} roots', file=sys.stderr)
