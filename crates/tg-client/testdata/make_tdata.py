"""Writes tdata folders as Telegram Desktop lays them out, for tests.

Usage: make_tdata.py OUT_DIR PASSCODE
Two accounts: index 0 (user 777000123 on DC 2, keys for DC 2 and 4),
index 1 (user 5_000_000_001, a 64-bit id, on DC 1, a key for DC 1).
Keys are made-up bytes.
"""
import hashlib, os, struct, sys
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

def aes_ige(data, key, iv, encrypt):
    ecb = Cipher(algorithms.AES(key), modes.ECB())
    op = ecb.encryptor() if encrypt else ecb.decryptor()
    prev_c, prev_p = iv[:16], iv[16:]
    out = b""
    for i in range(0, len(data), 16):
        block = data[i:i + 16]
        if encrypt:
            x = bytes(a ^ b for a, b in zip(block, prev_c))
            y = op.update(x)
            c = bytes(a ^ b for a, b in zip(y, prev_p))
            prev_c, prev_p = c, block
            out += c
        else:
            x = bytes(a ^ b for a, b in zip(block, prev_p))
            y = op.update(x)
            p = bytes(a ^ b for a, b in zip(y, prev_c))
            prev_c, prev_p = block, p
            out += p
    return out

def old_kdf(auth_key, msg_key, x=8):
    sha1 = lambda b: hashlib.sha1(b).digest()
    a = sha1(msg_key + auth_key[x:x + 32])
    b = sha1(auth_key[32 + x:48 + x] + msg_key + auth_key[48 + x:64 + x])
    c = sha1(auth_key[64 + x:96 + x] + msg_key)
    d = sha1(msg_key + auth_key[96 + x:128 + x])
    key = a[:8] + b[8:20] + c[4:16]
    iv = a[8:20] + b[:8] + c[16:20] + d[:8]
    return key, iv

def encrypt_local(data, key):
    body = struct.pack("<I", len(data) + 4) + data
    body += bytes((i * 7) % 256 for i in range(-len(body) % 16))
    msg_key = hashlib.sha1(body).digest()[:16]
    aes_key, aes_iv = old_kdf(key, msg_key)
    return msg_key + aes_ige(body, aes_key, aes_iv, True)

def qbytes(b):
    return struct.pack(">I", len(b)) + b

def write_tdf(path, data, version=5008003):
    md5 = hashlib.md5(data + struct.pack("<i", len(data)) + struct.pack("<i", version) + b"TDF$").digest()
    with open(path, "wb") as f:
        f.write(b"TDF$" + struct.pack("<i", version) + data + md5)

def file_part(name):
    md5 = hashlib.md5(name.encode()).digest()
    out = ""
    for byte in md5[:8]:
        out += "%X%X" % (byte & 0xF, byte >> 4)
    return out

def make(out, passcode):
    os.makedirs(out, exist_ok=True)
    salt = bytes(range(100, 132))
    iterations = 100000 if passcode else 1
    hash_key = hashlib.sha512(salt + passcode + salt).digest()
    passcode_key = hashlib.pbkdf2_hmac("sha512", hash_key, salt, iterations, 256)
    local_key = bytes((i * 13 + 5) % 256 for i in range(256))
    info = struct.pack(">i", 2) + struct.pack(">i", 0) + struct.pack(">i", 1) + struct.pack(">i", 0)
    key_data = qbytes(salt) + qbytes(encrypt_local(local_key, passcode_key)) + qbytes(encrypt_local(info, local_key))
    write_tdf(os.path.join(out, "key_datas"), key_data)

    def key(seed):
        return bytes((i * seed + seed) % 256 for i in range(256))

    # Account 0: the older layout, 32-bit ids.
    mtp = struct.pack(">ii", 777000123, 2)
    mtp += struct.pack(">i", 2) + struct.pack(">i", 2) + key(3) + struct.pack(">i", 4) + key(5)
    mtp += struct.pack(">i", 0)
    block = struct.pack(">I", 0x4B) + qbytes(mtp)
    write_tdf(os.path.join(out, file_part("data") + "s"), qbytes(encrypt_local(block, local_key)))

    # Account 1: -1, -1, then a 64-bit id.
    mtp = struct.pack(">ii", -1, -1) + struct.pack(">Qi", 5_000_000_001, 1)
    mtp += struct.pack(">i", 1) + struct.pack(">i", 1) + key(7)
    mtp += struct.pack(">i", 1) + struct.pack(">i", 3) + key(9)
    block = struct.pack(">I", 0x4B) + qbytes(mtp)
    write_tdf(os.path.join(out, file_part("data#2") + "s"), qbytes(encrypt_local(block, local_key)))

make(sys.argv[1], sys.argv[2].encode())
