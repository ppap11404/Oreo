"""Conservative PE debug-closure admission for Cargo cache retention.

A single local CodeView RSDS record can use a matching full MSF 7 PDB.
Unknown, stripped, external and FASTLINK debug formats stay blocked.
Embedded DWARF still needs the shared streamed split-DWARF check.

PE32/PE32+ headers, COFF strings and image debug directory layouts:
https://learn.microsoft.com/en-us/windows/win32/debug/pe-format
"""
import mmap
from pathlib import Path
import struct


def _range(offset: int, size: int, limit: int, what: str):
    if offset < 0 or size < 0 or offset > limit or size > limit - offset:
        raise ValueError(f'Unsupported PE: malformed {what} extent')


def sidecars(binary: Path) -> tuple[Path, ...]:
    # Cargo normalizes '-' in the crate name even for a hyphenated .exe.
    exact = binary.with_suffix('.pdb')
    normalized = binary.with_name(binary.stem.replace('-', '_') + '.pdb')
    return (exact,) if exact == normalized else (exact, normalized)


def _pdb_info(data):
    """Read only stream 1 from a bounded MSF 7 directory."""
    def check(ok):
        if not ok:
            raise ValueError('Unsupported PE debug directory: malformed MSF 7 PDB')

    check(len(data) >= 56 and data[:32] == b'Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0')
    page, _, pages, size, _, index = struct.unpack_from('<6I', data, 32)
    check(page in (512, 1024, 2048, 4096, 8192, 16384, 32768) and pages * page == len(data))
    check(12 <= size <= min(16 << 20, page * page // 4) and 3 <= index < pages)

    def blocks(table, start, length):
        count = (length + page - 1) // page
        check(start + 4 * count <= len(table))
        ids = struct.unpack_from(f'<{count}I', table, start)
        check(len(set(ids)) == count and all(3 <= n < pages and n != index for n in ids))
        return b''.join(data[n * page:(n + 1) * page] for n in ids)[:length]

    directory = blocks(data, index * page, size)
    streams, first, second = struct.unpack_from('<3I', directory)
    check(streams >= 2 and 4 + 4 * streams <= size and 32 <= second <= 4 << 20)
    skip = 0 if first == 0xffffffff else (first + page - 1) // page
    return blocks(directory, 4 * (1 + streams + skip), second)


def _full_pdb(info, rsds):
    # PDB information stream, named stream map, then feature signatures.
    # MinimalDebugInfo ('MINI') means /DEBUG:FASTLINK still needs objects.
    version, _, age, guid, names = struct.unpack_from('<III16sI', info)
    if version != 20000404 or guid != rsds[4:20] or not age or age != int.from_bytes(rsds[20:24], 'little'):
        raise ValueError('Unsupported PE debug directory: mismatched PDB')
    pos = 32 + names
    _range(pos, 8, len(info), 'PDB named streams')
    used, capacity = struct.unpack_from('<II', info, pos)
    pos += 8
    for _ in range(2):
        _range(pos, 4, len(info), 'PDB hash table')
        pos += 4 + 4 * struct.unpack_from('<I', info, pos)[0]
    pos += 8 * used
    _range(pos, 4, len(info), 'PDB features')
    if used > capacity or (len(info) - pos) % 4:
        raise ValueError('Unsupported PE debug directory: malformed PDB features')
    features = [v for v, in struct.iter_unpack('<I', info[pos:])]
    if 20140508 not in features or any(v not in (0, 20140508, 20091201) for v in features):
        raise ValueError('Unsupported PE debug directory: FASTLINK or unknown PDB features')


def _codeview(data, rva, size, sections, binary, references):
    def offset(address, count):
        for va, raw, length in sections:
            if va <= address and address + count <= va + length:
                return raw + address - va
        raise ValueError('Unsupported PE debug directory: unmapped RVA')

    if not rva or size != 28:
        raise ValueError('Unsupported PE debug directory layout')
    entry = offset(rva, size)
    flags, _, _, _, kind, length, address, raw = struct.unpack_from('<IIHHIIII', data, entry)
    if flags or kind != 2 or not 26 <= length <= 4096 or raw != offset(address, length):
        raise ValueError('Unsupported PE debug directory record')
    record = data[raw:raw + length]
    name = record[24:].rstrip(b'\0')
    pdb = next((path for path in sidecars(binary) if path.name.encode() == name), None)
    if record[:4] != b'RSDS' or pdb is None or record[-1]:
        raise ValueError('Unsupported PE debug directory: expected local RSDS PDB')
    # Only a validated sibling. Never follow a pathname taken from an image.
    from tools._cargo_cache import _regular
    if not _regular(pdb).st_size:
        raise ValueError('Unsupported PE debug directory: empty PDB')
    with pdb.open('rb') as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as view:
        _full_pdb(_pdb_info(view), record)
    if references is not None:
        references.add(pdb)


def embedded_dwarf(binary: Path, references=None) -> bool:
    """Validate the image and return whether it contains DWARF compilation units.

    A full local PDB, when present, is recorded in references.
    """
    with binary.open('rb') as source:
        if source.seek(0, 2) < 64:
            raise ValueError('Unsupported PE: truncated DOS header')
        with mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as data:
            return _image(data, binary, references)


def _image(data, binary, references) -> bool:
    if data[:2] != b'MZ':
        raise ValueError('Unsupported PE: missing DOS signature')
    pe, = struct.unpack_from('<I', data, 0x3c)
    _range(pe, 24, len(data), 'PE header')
    if pe < 64 or data[pe:pe + 4] != b'PE\0\0':
        raise ValueError('Unsupported PE: invalid image signature')
    _, count, _, symbols, symbol_count, optional_size, flags = struct.unpack_from('<HHIIIHH', data, pe + 4)
    if not flags & 2 or not 1 <= count <= 96:
        raise ValueError('Unsupported PE: non-executable or invalid section count')
    optional = pe + 24
    _range(optional, optional_size, len(data), 'optional header')
    if optional_size < 2:
        raise ValueError('Unsupported PE: missing optional header')
    magic, = struct.unpack_from('<H', data, optional)
    fixed = {0x10b: 96, 0x20b: 112}.get(magic)
    if fixed is None or optional_size < fixed:
        raise ValueError('Unsupported PE optional header format')
    directories, = struct.unpack_from('<I', data, optional + fixed - 4)
    if directories > (optional_size - fixed) // 8:
        raise ValueError('Unsupported PE: truncated data directories')
    headers, = struct.unpack_from('<I', data, optional + 60)
    sections = optional + optional_size
    _range(sections, count * 40, len(data), 'section table')
    if not sections + count * 40 <= headers <= len(data):
        raise ValueError('Unsupported PE: invalid image header size')

    # GNU PE long section names use /decimal offsets into the COFF string table.
    strings = None
    strings_end = 0
    if symbols:
        _range(symbols, symbol_count * 18 + 4, len(data), 'COFF symbol table')
        strings = symbols + symbol_count * 18
        string_size, = struct.unpack_from('<I', data, strings)
        if string_size < 4:
            raise ValueError('Unsupported PE: invalid COFF string table size')
        _range(strings, string_size, len(data), 'COFF string table')
        strings_end = strings + string_size
    elif symbol_count:
        raise ValueError('Unsupported PE: missing COFF symbol table')

    raw_ranges, virtual_ranges = [], []
    mapped = []
    has_dwarf = False
    for index in range(count):
        section = sections + index * 40
        name, virtual_size, rva, size, offset = struct.unpack_from('<8sIIII', data, section)
        name = name.rstrip(b'\0')
        if name.startswith(b'/'):
            digits = name[1:]
            if not digits.isdigit() or strings is None:
                raise ValueError('Unsupported PE: unresolved long section name')
            start = strings + int(digits)
            if not strings + 4 <= start < strings_end:
                raise ValueError('Unsupported PE: invalid section-name string offset')
            end = data.find(b'\0', start, strings_end)
            if end < 0:
                raise ValueError('Unsupported PE: unterminated long section name')
            name = data[start:end]
        if not name or any(byte < 33 or byte > 126 for byte in name):
            raise ValueError('Unsupported PE: invalid section name')
        if name == b'.debug' or name.startswith((b'.gnu_debug', b'.debug_sup', b'.debug_cu_index',
                            b'.debug_tu_index', b'.zdebug_', b'.stab', b'.debug$')):
            raise ValueError('Unsupported external/compressed/legacy PE debug closure')
        if name.endswith(b'.dwo'):
            raise ValueError('Unsupported split-DWARF PE debug closure')
        has_dwarf |= name in (b'.debug_info', b'.debug_types')
        if size:
            _range(offset, size, len(data), 'section data')
            if offset < headers:
                raise ValueError('Unsupported PE: section overlaps image headers')
            mapped.append((rva, offset, min(size, virtual_size or size)))
            raw_ranges.append((offset, offset + size))
        span = max(virtual_size, size)
        if span:
            if rva < headers or rva + span > 0x100000000:
                raise ValueError('Unsupported PE: invalid section virtual extent')
            virtual_ranges.append((rva, rva + span))
    for ranges in (raw_ranges, virtual_ranges):
        ordered = sorted(ranges)
        if any(a[1] > b[0] for a, b in zip(ordered, ordered[1:])):
            raise ValueError('Unsupported PE: overlapping image sections')
    if symbols and (symbols < headers or any(symbols < end and strings_end > start
                                             for start, end in raw_ranges)):
        raise ValueError('Unsupported PE: COFF table overlaps image data')

    if directories > 6:
        debug_rva, debug_size = struct.unpack_from('<II', data, optional + fixed + 6 * 8)
        if debug_rva or debug_size:
            if flags & 0x200:
                raise ValueError('Unsupported stripped PE debug directory')
            _codeview(data, debug_rva, debug_size, mapped, binary, references)
    # GNU ld also sets IMAGE_FILE_DEBUG_STRIPPED on ordinary no-debug images.
    # The bit alone is not a DBG reference. Microsoft's locator requires a
    # CodeView/MISC directory entry to find debug information in this image:
    # https://github.com/microsoft/microsoft-pdb/blob/master/PDB/dbi/locator.cpp
    return has_dwarf
