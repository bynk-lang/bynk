#!/usr/bin/env python3
"""Check a macOS binary that Linux built, before it is packaged.

    apple-macho.py <target> <oldest macOS> <binary>

Fails unless the file is a Mach-O for the target's processor, declares exactly that oldest macOS,
loads only libraries that every Mac has, and (arm64) carries a code signature, without which macOS
kills it. It reads the headers itself, because Linux has no `lipo`, `otool` or `codesign`.
"""

import struct
import sys

CPU = {"aarch64-apple-darwin": 0x0100000C, "x86_64-apple-darwin": 0x01000007}
MH_MAGIC_64, MH_EXECUTE = 0xFEEDFACF, 2
LC_VERSION_MIN_MACOSX, LC_BUILD_VERSION, LC_CODE_SIGNATURE = 0x24, 0x32, 0x1D
# LOAD_DYLIB, LOAD_WEAK_DYLIB, REEXPORT_DYLIB, LOAD_UPWARD_DYLIB, LAZY_LOAD_DYLIB
DYLIB = {0xC, 0x80000018, 0x8000001F, 0x80000023, 0x20}
SYSTEM = ("/usr/lib/", "/System/Library/Frameworks/")


def version(packed):
    major, minor, patch = packed >> 16, packed >> 8 & 0xFF, packed & 0xFF
    return f"{major}.{minor}" + (f".{patch}" if patch else "")


def read(data):
    """The processor, oldest macOS, libraries and signature of a thin 64-bit executable."""
    if len(data) < 32:
        raise ValueError("too short to be a Mach-O")
    magic, cpu, _, kind, count, _, _, _ = struct.unpack_from("<8I", data)
    if magic != MH_MAGIC_64 or kind != MH_EXECUTE:
        raise ValueError("not a 64-bit Mach-O executable")
    oldest, libraries, signed, at = None, [], False, 32
    for _ in range(count):
        cmd, size = struct.unpack_from("<2I", data, at)
        if cmd == LC_VERSION_MIN_MACOSX:
            oldest = version(struct.unpack_from("<I", data, at + 8)[0])
        elif cmd == LC_BUILD_VERSION:
            oldest = version(struct.unpack_from("<I", data, at + 12)[0])
        elif cmd == LC_CODE_SIGNATURE:
            signed = True
        elif cmd in DYLIB:
            name = at + struct.unpack_from("<I", data, at + 8)[0]
            libraries.append(data[name : at + size].split(b"\0")[0].decode())
        at += size
    return cpu, oldest, libraries, signed


def problems(target, want_oldest, data):
    try:
        cpu, oldest, libraries, signed = read(data)
    except (ValueError, struct.error) as e:
        return [str(e)]
    out = []
    if cpu != CPU[target]:
        out.append(f"is for processor {cpu:#x}, not {target}")
    if oldest != want_oldest:
        out.append(f"needs macOS {oldest}, expected {want_oldest}")
    out += [f"loads {lib}, which is not part of macOS" for lib in libraries if not lib.startswith(SYSTEM)]
    if target.startswith("aarch64") and not signed:
        out.append("has no code signature, so an Apple silicon Mac would not run it")
    return out


def main():
    target, oldest, path = sys.argv[1:]
    with open(path, "rb") as f:
        found = problems(target, oldest, f.read())
    for p in found:
        print(f"::error::{path} {p}")
    if not found:
        print(f"{path}: {target}, macOS {oldest} or later")
    sys.exit(1 if found else 0)


if __name__ == "__main__":
    main()
