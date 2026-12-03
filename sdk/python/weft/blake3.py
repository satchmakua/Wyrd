"""BLAKE3, written out in Python with nothing but the standard library.

Weft names every record of a journal, and every payload it keeps, by a BLAKE3 hash, and
Python's ``hashlib`` has no BLAKE3. This module computes the default hash: 32 bytes, with
no key, as the BLAKE3 specification defines it. It is written to be read and checked
against that specification, not to be fast: it hashes about 2 MB a second on CPython 3.11,
which is the price of a journal checked by nothing but the interpreter.

    >>> hexdigest(b"abc")
    '6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85'

The input is split into chunks of 1024 bytes, each chunk into blocks of 64. A chunk's
blocks are compressed in turn into its chaining value. The chunks' chaining values are
then merged in pairs, as a binary tree, into one. The compression that makes the final
value carries the ``ROOT`` flag, and its first 32 bytes are the hash.

BLAKE3 has two more modes, which a journal uses for the payloads it keeps sealed (section
18 of the format's specification): the keyed hash (``keyed_digest``), which names a sealed
payload, and key derivation (``derive_key``), which makes a key's id and the keys it names
and seals with. Each is the same tree with other starting words and a flag of its own.
"""

import struct

__all__ = ["digest", "hexdigest", "keyed_digest", "derive_key"]

# The initial chaining value: the first 32 bits of the fractional parts of the square roots
# of the first eight primes, as SHA-256 has them.
_IV = (
    0x6A09E667,
    0xBB67AE85,
    0x3C6EF372,
    0xA54FF53A,
    0x510E527F,
    0x9B05688C,
    0x1F83D9AB,
    0x5BE0CD19,
)

# How the message words are reordered between one round and the next.
_PERMUTATION = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)

# The domain flags a compression is given.
_CHUNK_START = 1
_CHUNK_END = 2
_PARENT = 4
_ROOT = 8
# The mode's flag, on every compression of a hash made in it: none for the default hash.
_KEYED_HASH = 16
_DERIVE_KEY_CONTEXT = 32
_DERIVE_KEY_MATERIAL = 64

_BLOCK_LEN = 64
_CHUNK_LEN = 1024
_MASK = 0xFFFFFFFF

_Words = tuple[int, ...]

# A block's 16 little-endian 32-bit words, read from a buffer at an offset.
_WORDS = struct.Struct("<16I")


def _schedule() -> tuple[tuple[int, ...], ...]:
    """The message word each of the seven rounds reads at each of its 16 places.

    Round 0 reads the words in order. Each later round reads them in the order the
    permutation makes of the round before: place ``i`` takes the word the round before
    read at place ``_PERMUTATION[i]``.

    Returns:
        Seven tuples of 16 word indices.
    """
    order = list(range(16))
    rounds = []
    for _ in range(7):
        rounds.append(tuple(order))
        order = [order[i] for i in _PERMUTATION]
    return tuple(rounds)


_SCHEDULE = _schedule()


def _g(a: int, b: int, c: int, d: int, x: int, y: int) -> tuple[int, int, int, int]:
    """The quarter-round: mixes four state words with two message words.

    Args:
        a: The first state word.
        b: The second.
        c: The third.
        d: The fourth.
        x: The first message word.
        y: The second.

    Returns:
        The four state words, mixed.
    """
    a = (a + b + x) & _MASK
    d ^= a
    d = (d >> 16 | d << 16) & _MASK
    c = (c + d) & _MASK
    b ^= c
    b = (b >> 12 | b << 20) & _MASK
    a = (a + b + y) & _MASK
    d ^= a
    d = (d >> 8 | d << 24) & _MASK
    c = (c + d) & _MASK
    b ^= c
    b = (b >> 7 | b << 25) & _MASK
    return a, b, c, d


def _compress(cv: _Words, m: _Words, counter: int, length: int, flags: int) -> _Words:
    """The compression function, giving the first eight words of its output.

    Args:
        cv: The chaining value it starts from: eight words.
        m: The block: sixteen words.
        counter: The chunk's index, for a chunk's block; 0 for a parent.
        length: How many bytes of the block are input, from 0 to 64.
        flags: The domain flags.

    Returns:
        The eight words of the next chaining value, or of the hash when ``flags`` has
        ``_ROOT``.
    """
    s0, s1, s2, s3, s4, s5, s6, s7 = cv
    s8, s9, s10, s11 = _IV[0], _IV[1], _IV[2], _IV[3]
    s12, s13, s14, s15 = counter & _MASK, counter >> 32 & _MASK, length, flags
    for r in _SCHEDULE:
        # The columns, then the diagonals.
        s0, s4, s8, s12 = _g(s0, s4, s8, s12, m[r[0]], m[r[1]])
        s1, s5, s9, s13 = _g(s1, s5, s9, s13, m[r[2]], m[r[3]])
        s2, s6, s10, s14 = _g(s2, s6, s10, s14, m[r[4]], m[r[5]])
        s3, s7, s11, s15 = _g(s3, s7, s11, s15, m[r[6]], m[r[7]])
        s0, s5, s10, s15 = _g(s0, s5, s10, s15, m[r[8]], m[r[9]])
        s1, s6, s11, s12 = _g(s1, s6, s11, s12, m[r[10]], m[r[11]])
        s2, s7, s8, s13 = _g(s2, s7, s8, s13, m[r[12]], m[r[13]])
        s3, s4, s9, s14 = _g(s3, s4, s9, s14, m[r[14]], m[r[15]])
    return (s0 ^ s8, s1 ^ s9, s2 ^ s10, s3 ^ s11, s4 ^ s12, s5 ^ s13, s6 ^ s14, s7 ^ s15)


def _chunk(data: bytes, start: int, end: int, counter: int, root: int, key: _Words,
           mode: int) -> _Words:
    """A chunk's chaining value: its blocks compressed in turn.

    Args:
        data: The whole input.
        start: Where the chunk begins in ``data``.
        end: Where it ends: at most 1024 bytes after ``start``, and only at ``start`` for an
            empty input.
        counter: The chunk's index.
        root: ``_ROOT`` when the chunk is the whole input, else 0.
        key: The words the chunk starts from: ``_IV``, or a key's.
        mode: The mode's flag, 0 for the default hash.

    Returns:
        The chunk's chaining value, or the hash's words when ``root`` is ``_ROOT``.
    """
    cv = key
    flags = _CHUNK_START | mode
    offset = start
    while end - offset > _BLOCK_LEN:
        cv = _compress(cv, _WORDS.unpack_from(data, offset), counter, _BLOCK_LEN, flags)
        flags = mode
        offset += _BLOCK_LEN
    last = data[offset:end]
    block = _WORDS.unpack(last.ljust(_BLOCK_LEN, b"\0"))
    return _compress(cv, block, counter, len(last), flags | _CHUNK_END | root)


def _parent(left: _Words, right: _Words, root: int, key: _Words, mode: int) -> _Words:
    """A parent's chaining value: its children's, compressed as one block.

    Args:
        left: The left child's chaining value.
        right: The right child's.
        root: ``_ROOT`` when the parent is the tree's root, else 0.
        key: The words a parent starts from: ``_IV``, or a key's.
        mode: The mode's flag, 0 for the default hash.

    Returns:
        The parent's chaining value, or the hash's words at the root.
    """
    return _compress(key, left + right, 0, _BLOCK_LEN, _PARENT | mode | root)


def _hash(data: bytes, key: _Words, mode: int) -> bytes:
    """The hash of ``data`` in one of BLAKE3's modes.

    Args:
        data: The input.
        key: The words every chunk and parent starts from: ``_IV``, or a key's.
        mode: The mode's flag, 0 for the default hash.

    Returns:
        The hash: 32 bytes.
    """
    data = bytes(data)
    if len(data) <= _CHUNK_LEN:
        return struct.pack("<8I", *_chunk(data, 0, len(data), 0, _ROOT, key, mode))
    chunks = (len(data) + _CHUNK_LEN - 1) // _CHUNK_LEN
    # Every chunk but the last, each merged with the subtrees it completes: after chunk
    # ``n``, the stack holds one subtree for each bit set in ``n + 1``.
    stack: list[_Words] = []
    for index in range(chunks - 1):
        cv = _chunk(data, index * _CHUNK_LEN, (index + 1) * _CHUNK_LEN, index, 0, key, mode)
        done = index + 1
        while done & 1 == 0:
            cv = _parent(stack.pop(), cv, 0, key, mode)
            done >>= 1
        stack.append(cv)
    # The last chunk, merged with every subtree left, from the nearest; the last merge is
    # the root.
    cv = _chunk(data, (chunks - 1) * _CHUNK_LEN, len(data), chunks - 1, 0, key, mode)
    while len(stack) > 1:
        cv = _parent(stack.pop(), cv, 0, key, mode)
    return struct.pack("<8I", *_parent(stack.pop(), cv, _ROOT, key, mode))


def digest(data: bytes) -> bytes:
    """The BLAKE3 hash of ``data``.

    Args:
        data: The input.

    Returns:
        The hash: 32 bytes.
    """
    return _hash(data, _IV, 0)


def keyed_digest(key: bytes, data: bytes) -> bytes:
    """The BLAKE3 keyed hash of ``data`` under ``key``.

    Args:
        key: The key: 32 bytes.
        data: The input.

    Returns:
        The hash: 32 bytes.

    Raises:
        ValueError: The key is not 32 bytes.
    """
    if len(key) != 32:
        raise ValueError("a BLAKE3 key is 32 bytes")
    return _hash(data, struct.unpack("<8I", key), _KEYED_HASH)


def derive_key(context: str, material: bytes) -> bytes:
    """A key derived from ``material`` for the purpose ``context`` names.

    The context is hashed first, in a mode of its own, and the material is then hashed
    with what that gives as its key. Two contexts give keys that say nothing of each other.

    Args:
        context: What the key is for: a string fixed in the program that derives it.
        material: What it is derived from.

    Returns:
        The derived key: 32 bytes.
    """
    of_context = _hash(context.encode("utf-8"), _IV, _DERIVE_KEY_CONTEXT)
    return _hash(material, struct.unpack("<8I", of_context), _DERIVE_KEY_MATERIAL)


def hexdigest(data: bytes) -> str:
    """The BLAKE3 hash of ``data``, in lowercase hex, as a journal writes it.

    Args:
        data: The input.

    Returns:
        64 hexadecimal digits.
    """
    return digest(data).hex()
