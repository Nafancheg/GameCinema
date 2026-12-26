"""Compare GameCinema.exe and a local rebuild from the 0.4.1 release archive."""
from hashlib import sha256
from pathlib import Path
from struct import unpack_from
import sys
import zipfile

ROOT = Path(__file__).resolve().parent
EXPECTED = "46c900c357ffe5d1523385eac5e61e3f7daa06c5a63369010f6c357d369ea388"


def inspect(image):
    pe = unpack_from("<I", image, 60)[0]
    if image[pe:pe+4] != b"PE\0\0" or unpack_from("<H", image, pe+24)[0] != 0x20b:
        raise ValueError("Expected Windows PE32+")
    table = pe + 24 + unpack_from("<H", image, pe+20)[0]
    sections = {}
    debug_rva, debug_size = unpack_from("<II", image, pe+24+112+6*8)
    metadata = set(range(pe+8, pe+12))
    for j in range(unpack_from("<H", image, pe+6)[0]):
        k = table + j*40
        name = image[k:k+8].rstrip(b"\0").decode()
        va, size, offset = unpack_from("<III", image, k+12)
        sections[name] = sha256(image[offset:offset+size]).hexdigest()
        if va <= debug_rva < va + size:
            start = offset + debug_rva - va
            for index in range(start, start+debug_size, 28):
                metadata.update(range(index+4, index+8))
                kind = unpack_from("<I", image, index+12)[0]
                pos = unpack_from("<I", image, index+24)[0]
                if kind == 2 and image[pos:pos+4] == b"RSDS":
                    metadata.update(range(pos+4, pos+20))
    return sections, metadata


if __name__ == "__main__":
    a = (ROOT / "GameCinema.exe").read_bytes()
    b = Path(sys.argv[1]).read_bytes()
    with zipfile.ZipFile(ROOT / "GameCinema-0.4.1-win64.zip") as archive:
        if archive.read("GameCinema.exe") != a or sha256(a).hexdigest() != EXPECTED:
            raise SystemExit("Local release mismatch")
    print("Release + archive SHA-256:", sha256(a).hexdigest())
    print("Rebuild SHA-256:", sha256(b).hexdigest())
    if len(a) != len(b):
        raise SystemExit("Different lengths")
    left, first = inspect(a)
    right, second = inspect(b)
    print("Identical sections:", [k for k in left if right.get(k) == left[k]])
    changes = {i for i in range(len(a)) if a[i] != b[i]}
    extra = changes - (first & second)
    print("Different bytes:", len(changes))
    print("Outside PE timestamps and RSDS GUID:", len(extra))
    if extra or left.get(".text") != right.get(".text"):
        raise SystemExit(1)
