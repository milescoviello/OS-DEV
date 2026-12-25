#!/usr/bin/env python3
"""usage: make-tls-cases.py DIRECTORY (tests/recorded/tls)

Makes the certificates and the answers of TLS servers that the tests of crates/tls use: servers that behave, and servers
that do not. The client's random numbers are fixed, so an answer fits it every time. Needs the package `cryptography`."""
import datetime, hashlib, hmac, ipaddress, os, sys

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, padding, rsa
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import AESGCM, ChaCha20Poly1305
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

HOST = 'site.test'
START, END = datetime.datetime(2026, 1, 1), datetime.datetime(2056, 1, 1)
SERVER_HELLO, TICKET, EXTENSIONS, CERTIFICATE, PROOF, FINISHED = 2, 4, 8, 11, 15, 20
ALERT, HANDSHAKE, DATA = 21, 22, 23
AES, CHACHA = b'\x13\1', b'\x13\3'
PROOF_TEXT = b' ' * 64 + b'TLS 1.3, server CertificateVerify\0'


def name(text):
    return x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, text)])


class Certificate:
    def __init__(self, subject, issuer=None, signer=None, hosts=(), is_authority=False, most_below=None, key=None,
                 ends=END, purpose=None, uses=None, permitted=None, extra=None):
        self.key = key or ec.generate_private_key(ec.SECP256R1())
        signer = signer or (issuer.key if issuer else self.key)
        builder = (x509.CertificateBuilder().subject_name(name(subject))
                   .issuer_name(issuer.certificate.subject if issuer else name(subject)).public_key(self.key.public_key())
                   .serial_number(x509.random_serial_number()).not_valid_before(START).not_valid_after(ends)
                   .add_extension(x509.BasicConstraints(is_authority, most_below), critical=True))
        if hosts:
            builder = builder.add_extension(x509.SubjectAlternativeName([x509.IPAddress(host) if isinstance(host, ipaddress.IPv4Address)
                                                                         else x509.DNSName(host) for host in hosts]), False)
        if purpose:
            builder = builder.add_extension(x509.ExtendedKeyUsage([purpose]), False)
        if uses:
            fields = ['digital_signature', 'content_commitment', 'key_encipherment', 'data_encipherment', 'key_agreement',
                      'key_cert_sign', 'crl_sign', 'encipher_only', 'decipher_only']
            builder = builder.add_extension(x509.KeyUsage(**{field: field in uses for field in fields}), True)
        if permitted:
            builder = builder.add_extension(x509.NameConstraints([x509.DNSName(permitted)], None), True)
        if extra:
            builder = builder.add_extension(x509.UnrecognizedExtension(x509.ObjectIdentifier('1.2.3.4'), b'\5\0'), extra == 'critical')
        algorithm = hashes.SHA384() if isinstance(signer, ec.EllipticCurvePrivateKey) and signer.key_size == 384 else hashes.SHA256()
        self.certificate = builder.sign(signer, algorithm)
        self.der = self.certificate.public_bytes(serialization.Encoding.DER)


def client_entropy(state=12345):
    out = bytearray()
    for _ in range(96):
        state ^= state << 13 & 0xFFFFFFFF
        state ^= state >> 17
        state ^= state << 5 & 0xFFFFFFFF
        out.append(state & 0xFF)
    return bytes(out)


def sized(count, content):
    return len(content).to_bytes(count, 'big') + content


def message(kind, body):
    return bytes([kind]) + sized(3, body)


def client_hello(private, random, session, host):
    share, host = private.public_key().public_bytes_raw(), host.encode()
    extensions = bytes.fromhex('002B0003020304' '000A00040002001D' '000D000A00080403050308040401' '003300260024001D0020')
    extensions += share + b'\0\0' + sized(2, sized(2, b'\0' + sized(2, host)))
    return message(1, b'\3\3' + random + sized(1, session) + sized(2, bytes.fromhex('13011303')) + b'\1\0' + sized(2, extensions))


def expand(secret, label, context, length):
    info = length.to_bytes(2, 'big') + sized(1, b'tls13 ' + label) + sized(1, context)
    return hmac.digest(secret, info + b'\1', 'sha256')[:length]


def proof(key, transcript):
    text = PROOF_TEXT + transcript
    if isinstance(key, ec.EllipticCurvePrivateKey):
        scheme, algorithm = (b'\5\3', hashes.SHA384()) if key.key_size == 384 else (b'\4\3', hashes.SHA256())
        return scheme + sized(2, key.sign(text, ec.ECDSA(algorithm)))
    return b'\x08\x04' + sized(2, key.sign(text, padding.PSS(padding.MGF1(hashes.SHA256()), 32), hashes.SHA256()))


def sealed(secret, cipher, contents):
    """The records for these contents, each with its kind."""
    algorithm, length = (ChaCha20Poly1305, 32) if cipher == CHACHA else (AESGCM, 16)
    key, iv, records = algorithm(expand(secret, b'key', b'', length)), expand(secret, b'iv', b'', 12), b''
    for number, (kind, content) in enumerate(contents):
        plain = content + bytes([kind])
        header = b'\x17\3\3' + (len(plain) + 16).to_bytes(2, 'big')
        nonce = bytes(a ^ b for a, b in zip(iv, number.to_bytes(12, 'big')))
        records += header + key.encrypt(nonce, plain, header)
    return records


def answer(chain, key, script=(EXTENSIONS, CERTIFICATE, PROOF, FINISHED), later=None, host=HOST, cipher=AES, page=None):
    """What the server sends up to its end of the handshake, and then the page. `script` is the order of the messages;
    `later` is the chain of every Certificate message after the first."""
    entropy = client_entropy()
    client, random, session = X25519PrivateKey.from_private_bytes(entropy[:32]), entropy[32:64], entropy[64:]
    own = X25519PrivateKey.generate()
    share = own.public_key().public_bytes_raw()
    extensions = bytes.fromhex('002B00020304' '00330024001D0020') + share
    hello = message(SERVER_HELLO, b'\3\3' + os.urandom(32) + sized(1, session) + cipher + b'\0' + sized(2, extensions))
    transcript = client_hello(client, random, session, host) + hello
    digest = lambda: hashlib.sha256(transcript).digest()
    early = hmac.digest(b'\0' * 32, b'\0' * 32, 'sha256')
    shared = own.exchange(client.public_key())
    handshake = hmac.digest(expand(early, b'derived', hashlib.sha256().digest(), 32), shared, 'sha256')
    secret = expand(handshake, b's hs traffic', digest(), 32)
    flight, chains = b'', iter([chain, later])
    for kind in script:
        if kind == EXTENSIONS:
            body = sized(2, b'')
        elif kind == CERTIFICATE:
            body = b'\0' + sized(3, b''.join(sized(3, one.der) + b'\0\0' for one in next(chains)))
        elif kind == PROOF:
            body = proof(key, digest())
        else:
            body = hmac.digest(expand(secret, b'finished', b'', 32), digest(), 'sha256')
        flight += message(kind, body)
        transcript += message(kind, body)
    records = b'\x16\3\3' + sized(2, hello) + b'\x14\3\3\0\1\1'
    records += sealed(secret, cipher, [(HANDSHAKE, flight[at:at + 4000]) for at in range(0, len(flight), 4000)])
    if page is not None:
        master = hmac.digest(expand(handshake, b'derived', hashlib.sha256().digest(), 32), b'\0' * 32, 'sha256')
        ticket = message(TICKET, bytes(8) + sized(1, b'1') + sized(2, bytes(100)) + sized(2, b''))
        parts = [(DATA, page[at:at + 900]) for at in range(0, len(page), 900)]
        records += sealed(expand(master, b's ap traffic', digest(), 32), cipher,
                          [(HANDSHAKE, ticket), *parts, (ALERT, b'\1\0')])
    return records


def main(directory):
    os.makedirs(directory, exist_ok=True)
    root = Certificate('Test Root', is_authority=True, key=rsa.generate_private_key(65537, 2048))
    middle = Certificate('Test Middle', root, is_authority=True, most_below=0, key=ec.generate_private_key(ec.SECP384R1()),
                         uses=['key_cert_sign'])
    site = Certificate('Site', middle, hosts=[HOST, 'www.' + HOST], uses=['digital_signature'],
                       purpose=ExtendedKeyUsageOID.SERVER_AUTH)
    itself = Certificate('Itself', hosts=[HOST])
    stranger = Certificate('Test Middle', is_authority=True)
    other = Certificate('Other', middle, hosts=['other.test'])

    def under(authority, **limits):
        limits.setdefault('hosts', [HOST])
        return Certificate('Site', authority, **limits)

    old = Certificate('Old Middle', root, is_authority=True, ends=datetime.datetime(2026, 6, 1))
    narrow = Certificate('Narrow Middle', root, is_authority=True, permitted='elsewhere.test')
    second = Certificate('Second Middle', middle, is_authority=True)
    no_signer = Certificate('No Signer', root, is_authority=True, uses=['digital_signature'])
    many = [f'n{index}.test' for index in range(40)]
    chains = {
        'good': [site, middle],
        'with-root': [site, middle, root],
        'other-order': [site, stranger, other, middle],
        'under-root': [under(root)],
        'many-names': [under(middle, hosts=many + [HOST]), middle],
        'other-host-whole-domain': [under(middle, hosts=['*.test']), middle],
        'other-host-address': [under(middle, hosts=[ipaddress.IPv4Address('192.0.2.7'), '192.0.2.8']), middle],
        'harmless-extension': [under(middle, extra='harmless'), middle],
        'other-host-many-names': [under(middle, hosts=many), middle],
        'other-host-longer': [under(middle, hosts=[HOST + '.evil.test']), middle],
        'other-host-no-names': [under(middle, hosts=[]), middle],
        'unknown-itself': [itself],
        'unknown-no-middle': [site],
        'unknown-broken-link': [Certificate('Site', middle, signer=stranger.key, hosts=[HOST]), middle],
        'unknown-same-name': [Certificate('Site', stranger, hosts=[HOST]), stranger],
        'old-site': [under(middle, ends=datetime.datetime(2026, 6, 1)), middle],
        'old-middle': [under(old), old],
        'not-allowed-signed-by-site': [under(other), other, middle],
        'not-allowed-too-deep': [under(second), second, middle],
        'not-allowed-for-clients': [under(middle, purpose=ExtendedKeyUsageOID.CLIENT_AUTH), middle],
        'not-allowed-names': [under(narrow), narrow],
        'not-allowed-no-signer': [under(no_signer), no_signer],
        'not-allowed-no-handshakes': [under(middle, uses=['key_encipherment']), middle],
        'not-allowed-extension': [under(middle, extra='critical'), middle],
    }
    wrong_key = ec.generate_private_key(ec.SECP256R1())
    rsa_site = under(middle, key=rsa.generate_private_key(65537, 2048))
    large_site = under(middle, key=ec.generate_private_key(ec.SECP384R1()))
    answers = {
        'good-ec': answer([site, middle], site.key),
        'good-rsa': answer([rsa_site, middle], rsa_site.key),
        'good-p384': answer([large_site, middle], large_site.key),
        'itself': answer([itself], itself.key),
        'broken-link': answer(chains['unknown-broken-link'], chains['unknown-broken-link'][0].key),
        'wrong-proof': answer([site, middle], wrong_key),
        'wrong-proof-itself': answer([itself], wrong_key),
        'no-proof': answer([site, middle], site.key, (EXTENSIONS, CERTIFICATE, FINISHED)),
        'no-certificate': answer([], site.key, (EXTENSIONS, FINISHED)),
        'swapped': answer([other, middle], other.key, (EXTENSIONS, CERTIFICATE, PROOF, CERTIFICATE, FINISHED), [site, middle]),
        'swapped-first': answer([site, middle], other.key, (EXTENSIONS, CERTIFICATE, CERTIFICATE, PROOF, FINISHED), [other, middle]),
    }
    html = b''.join(b'<p>line %d of the page</p>\n' % number for number in range(150))
    page = b'HTTP/1.1 200 OK\r\nContent-Length: %d\r\n\r\n' % len(html) + html
    whole = {'ec-aes': (site, AES), 'rsa-chacha': (rsa_site, CHACHA), 'wrong-host': (other, AES),
             'out-of-date': (chains['old-site'][0], AES)}
    for title, (certificate, cipher) in whole.items():
        with open(f'{directory}/{title}.server', 'wb') as file:
            file.write(answer([certificate, middle], certificate.key, cipher=cipher, page=page))
    for title, certificate in {'ec': site, 'rsa': rsa_site, 'mid': middle}.items():
        with open(f'{directory}/{title}.der', 'wb') as file:
            file.write(certificate.der)
    with open(f'{directory}/root.pem', 'wb') as file:
        file.write(root.certificate.public_bytes(serialization.Encoding.PEM))
    with open(f'{directory}/chains.bin', 'wb') as file:
        for title, chain in chains.items():
            file.write(sized(1, title.encode()) + sized(2, b''.join(one.der for one in chain)))
    with open(f'{directory}/answers.bin', 'wb') as file:
        for title, records in answers.items():
            file.write(sized(1, title.encode()) + sized(2, records))


main(sys.argv[1])
