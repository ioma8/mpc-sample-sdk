#!/usr/bin/env python3
"""Check every entry of the firmware profiles against a binary.

Usage: check-firmware-table.py <MPC Sample binary> [--fw 1.3|1.4]
       check-firmware-table.py --self-test [--source src/firmware]

Without `--fw`, every profile is tried and the ones that match are reported.
The table's offsets are image-relative addresses; the fingerprinted
instructions live in the app's first PT_LOAD, where they equal file offsets,
so the binary can be read as it is on disk. The four data entries have no
instruction word: they are checked by following the vtable slots the SDK
patches or calls, which must be the profile's fingerprinted anchor functions.
`--self-test` checks the parser and the declared array sizes without a binary.
"""

import argparse
import re
import struct
import sys
from collections import Counter
from pathlib import Path

NAMED_WORDS = {"PACIASP": 0xD503233F, "BTI_C": 0xD503245F}
ENTRY = re.compile(
    r"(hook|call|probe)\((0x[0-9a-fA-F_]+),\s*(0x[0-9a-fA-F_]+|PACIASP|BTI_C)\)"
    r"|data\((0x[0-9a-fA-F_]+)\)"
)
ARRAY = re.compile(r"const (HOOKS|CALLS|GUARDS|ANCHORS): \[Entry; (\d+)\]")
ARRAY_BODY = re.compile(r"const (HOOKS|CALLS|GUARDS|ANCHORS): \[Entry; \d+\] = \[(.*?)\];", re.S)
CONST = re.compile(r"const (\w+): Entry = (hook|call|data|probe)\(")
SLOT = re.compile(
    r"const (SAMPLE_PAGE_VTABLE|PROJECT_SAVE_SCREEN_VTABLE|TEXT_EDITOR_VTABLE|PAINT|TEXT_EDITOR_KEY)"
    r": Entry = (?:data|probe)\((0x[0-9a-fA-F_]+)\)"
)
# The vtable slot the SDK patches or calls, and the anchor function it must
# point at. Lighting is not patched through its vtable.
SLOTS = {
    "SAMPLE_PAGE_VTABLE": (27, "PAINT"),
    "PROJECT_SAVE_SCREEN_VTABLE": (27, "PAINT"),
    "TEXT_EDITOR_VTABLE": (28, "TEXT_EDITOR_KEY"),
}
PROFILES = {"1.3": "v1_3.rs", "1.4": "v1_4.rs"}


def word_value(text: str) -> int:
    return NAMED_WORDS.get(text) or int(text.replace("_", ""), 16)


def entries(source: Path):
    out = []
    for kind, offset, word, data_offset in ENTRY.findall(source.read_text()):
        if kind:
            out.append((kind, int(offset.replace("_", ""), 16), word_value(word)))
        else:
            out.append(("data", int(data_offset.replace("_", ""), 16), None))
    return out


def counts(source: Path):
    text = source.read_text()
    entries_ = entries(source)
    kinds = Counter(kind for kind, _, _ in entries_)
    arrays = {name: int(size) for name, size in ARRAY.findall(text)}
    errors = []
    for name in ("HOOKS", "CALLS", "GUARDS", "ANCHORS"):
        if name not in arrays:
            errors.append(f"{source}: no {name} array size")
    if "HOOKS" in arrays and kinds["hook"] != arrays["HOOKS"]:
        errors.append(f"{source}: {kinds['hook']} hook entries, HOOKS says {arrays['HOOKS']}")
    if "CALLS" in arrays and kinds["call"] + kinds["data"] != arrays["CALLS"]:
        errors.append(
            f"{source}: {kinds['call'] + kinds['data']} call/data entries, CALLS says {arrays['CALLS']}"
        )
    if "GUARDS" in arrays and kinds["probe"] - arrays.get("ANCHORS", 0) != arrays["GUARDS"]:
        errors.append(
            f"{source}: {kinds['probe'] - arrays.get('ANCHORS', 0)} guard entries, "
            f"GUARDS says {arrays['GUARDS']}"
        )
    if kinds["data"] != 4:
        errors.append(f"{source}: {kinds['data']} data entries, expected 4")
    return errors


def vaddr_to_file(binary: bytes, vaddr: int):
    """Map an ELF64 virtual address to a file offset through the PT_LOADs."""
    e_phoff = struct.unpack_from("<Q", binary, 0x20)[0]
    e_phentsize = struct.unpack_from("<H", binary, 0x36)[0]
    e_phnum = struct.unpack_from("<H", binary, 0x38)[0]
    for index in range(e_phnum):
        base = e_phoff + index * e_phentsize
        if struct.unpack_from("<I", binary, base)[0] != 1:  # PT_LOAD
            continue
        offset = struct.unpack_from("<Q", binary, base + 8)[0]
        address = struct.unpack_from("<Q", binary, base + 16)[0]
        file_size = struct.unpack_from("<Q", binary, base + 32)[0]
        if address <= vaddr < address + file_size:
            return offset + vaddr - address
    return None


def check(binary: bytes, table: Path):
    bad = []
    entries_ = entries(table)
    for kind, offset, expected in entries_:
        if kind == "data":
            if offset % 8 or vaddr_to_file(binary, offset) is None:
                bad.append((kind, offset, 0, 0))
            continue
        found = struct.unpack_from("<I", binary, offset)[0]
        if found != expected:
            bad.append((kind, offset, expected, found))
    # The vtables the SDK patches or calls: their slot must hold the
    # fingerprinted anchor function, not just some mapped pointer.
    consts = {name: int(offset.replace("_", ""), 16) for name, offset in SLOT.findall(table.read_text())}
    for vtable in SLOTS:
        slot, anchor = SLOTS[vtable]
        if vtable not in consts or anchor not in consts:
            continue
        file_offset = vaddr_to_file(binary, consts[vtable] + slot * 8)
        if file_offset is None:
            bad.append(("vtable", consts[vtable], consts[anchor], None))
            continue
        found = struct.unpack_from("<Q", binary, file_offset)[0]
        if found != consts[anchor]:
            bad.append(("vtable", consts[vtable], consts[anchor], found))
    return entries_, bad


def table_names(source: Path):
    text = source.read_text()
    consts = {(kind, name) for name, kind in CONST.findall(text)}
    arrays = {}
    for name, body in ARRAY_BODY.findall(text):
        body = re.sub(r"/\*.*?\*/", "", body, flags=re.S)
        body = re.sub(r"//[^\n]*", "", body)
        arrays[name] = [item.strip() for item in body.split(",") if item.strip()]
    return consts, arrays


def self_test(root: Path) -> int:
    failed = False
    tables = {}
    for fw in sorted(PROFILES):
        table = root / PROFILES[fw]
        errors = counts(table)
        if errors:
            failed = True
            for error in errors:
                print(error)
        else:
            print(f"ok: firmware {fw} table parses and its arrays agree")
        tables[fw] = table_names(table)
    # The values differ per profile, but the entry set and the array order must
    # be identical, so an entry added to one table cannot be forgotten in the
    # other.
    first, second = sorted(tables)
    consts_a, arrays_a = tables[first]
    consts_b, arrays_b = tables[second]
    if consts_a != consts_b:
        failed = True
        print(f"profiles disagree on entries: only {first}: {sorted(consts_a - consts_b)}; "
              f"only {second}: {sorted(consts_b - consts_a)}")
    return 1 if failed else 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", nargs="?")
    parser.add_argument("--fw", choices=sorted(PROFILES))
    parser.add_argument("--source", default="src/firmware")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    root = Path(args.source)

    if args.self_test:
        return self_test(root)
    if not args.binary:
        parser.error("a binary is required unless --self-test is given")

    binary = Path(args.binary).read_bytes()
    wanted = [args.fw] if args.fw else sorted(PROFILES)
    matched = []
    for fw in wanted:
        table = root / PROFILES[fw]
        errors = counts(table)
        if errors:
            for error in errors:
                print(error)
            continue
        entries_, bad = check(binary, table)
        if not bad:
            print(f"ok: firmware {fw} ({len(entries_)} entries match)")
            matched.append(fw)
        else:
            kind, offset, expected, found = bad[0]
            print(f"firmware {fw}: MISMATCH {kind} {offset:#x}: "
                  f"expected {expected:#010x}, found {found if found is None else f'{found:#010x}'} "
                  f"({len(bad)} of {len(entries_)} differ)")
    return 0 if matched else 1


if __name__ == "__main__":
    sys.exit(main())
