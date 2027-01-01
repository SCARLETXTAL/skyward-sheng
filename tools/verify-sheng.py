#!/usr/bin/env python3
"""Offline checks for a sheng 306 candidate. No device access or extraction to /."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import stat
import struct
import subprocess
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parent.parent
VERSION = "OS3.0.306.0.WNXCNXM"
STOCK = "6262172299c1a4b275d262fcead0b72f27a2775cae345df1e0c3e9ae0b646bce"
SIZE = 104857600


def check(condition, why):
    if not condition:
        raise ValueError(why)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def footer(data):
    magic, major, minor, length, position, size = struct.unpack_from(">4sIIQQQ", data, len(data) - 64)
    check((magic, major, minor) == (b"AVBf", 1, 0), "unexpected AVB footer")
    check(0 < length <= position and position % 4096 == 0 and
          256 <= size <= len(data) - 64 - position, "AVB bounds")
    meta = data[position:position + size]
    check(meta[:4] == b"AVB0", "vbmeta missing")
    authentication, auxiliary, algorithm = struct.unpack_from(">QQI", meta, 12)
    check(256 + authentication + auxiliary == size, "vbmeta size")
    offset, count, rollback = struct.unpack_from(">3Q", meta, 96)
    check(offset + count <= auxiliary, "descriptor bounds")
    start = 256 + authentication + offset
    descriptors = meta[start:start + count]
    digest = None
    while descriptors:
        tag, size = struct.unpack_from(">QQ", descriptors)
        check(size and size % 8 == 0 and 16 + size <= len(descriptors), "malformed descriptor")
        d, descriptors = descriptors[:16 + size], descriptors[16 + size:]
        if tag != 2:
            continue
        check(digest is None and len(d) >= 132, "ambiguous hash descriptors")
        covered, hash_type, name_len, salt_len, digest_len = struct.unpack_from(">Q32sIII", d, 16)
        check(covered == length and hash_type.rstrip(b"\0") == b"sha256", "unexpected hash coverage")
        check(132 + name_len + salt_len + digest_len <= len(d), "hash descriptor bounds")
        check(d[132:132 + name_len] == b"recovery" and digest_len == 32, "unexpected partition name or digest length")
        at = 132 + name_len
        salt = d[at:at + salt_len]
        digest = d[at + salt_len:at + salt_len + digest_len]
        h = hashlib.sha256(salt)
        h.update(memoryview(data)[:covered])
        check(digest == h.digest(), "AVB recovery descriptor digest differs")
    check(digest is not None, "no recovery hash descriptor")
    return dict(rollback_index=rollback, algorithm=algorithm, image_bytes=length,
                vbmeta_offset=position, digest=digest.hex())


def ramdisk(data):
    check(len(data) == SIZE and data[:8] == b"ANDROID!", "bad partition size or Android magic")
    kernel, size, _, header = struct.unpack_from("<4I", data, 8)
    check(kernel == 0 and header == 1584 and struct.unpack_from("<I", data, 40)[0] == 4, "expected a v4 ramdisk-only image")
    check(0 < size < len(data) - 4096 and data[4096:4100] == bytes.fromhex("02214c18"), "expected legacy LZ4")
    cpio = subprocess.run(["lz4", "-dc"], input=data[4096:4096 + size], stdout=subprocess.PIPE, check=True).stdout
    entries = {}
    i = 0
    while True:
        check(cpio[i:i + 6] == b"070701", f"bad newc header at {i}")
        fields = [int(cpio[j:j + 8], 16) for j in range(i + 6, i + 110, 8)]
        filename = cpio[i + 110:i + 110 + fields[11]]
        check(filename.endswith(b"\0") and b"\0" not in filename[:-1], "bad archive path")
        name = filename[:-1].decode()
        i = (i + 110 + fields[11] + 3) & ~3
        content = cpio[i:i + fields[6]]
        check(len(content) == fields[6], f"short {name}")
        i = (i + fields[6] + 3) & ~3
        if name == "TRAILER!!!":
            check(not any(cpio[i:]), "unexpected trailing archive")
            break
        check(name and not name.startswith("/") and ".." not in name.split("/") and name not in entries,
              f"duplicate or unsafe archive path {name}")
        # Repacking renumbers inodes. Compare mode, uid, gid, nlink, mtime,
        # device pairs and bytes independently for every retained name.
        entries[name] = (fields[1:6] + fields[7:11], content)
    return entries, size


def elf(name, data, files):
    check(data[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", data, 18)[0] == 183, f"{name} is not AArch64")
    with tempfile.NamedTemporaryFile() as f:
        f.write(data)
        f.flush()
        report = subprocess.check_output(["readelf", "-lWd", f.name], text=True, env={"LC_ALL": "C", "PATH": "/usr/bin:/bin"})
    needed = sorted(re.findall(r"\(NEEDED\).*?\[([^]]+)\]", report))
    loader = re.findall(r"Requesting program interpreter: ([^]]+)", report)
    for lib in needed:
        check(f"system/lib64/{lib}" in files, f"missing {lib} for {name}")
    if name == "system/bin/recovery":
        check(loader == ["/system/bin/linker64"] and "system/bin/linker64" in files and needed, "missing Android linker")
    elif name in ("skyward/system-init", "system/bin/ntfs-3g"):
        check(not loader and not needed, f"{name} is not static")
    return dict(path=name, sha256=sha(data), bytes=len(data), interpreter=loader, needed=needed)


def compare(stock, candidate, target):
    old, before = ramdisk(stock)
    new, after = ramdisk(candidate)
    check(stock[:12] == candidate[:12] and stock[16:4096] == candidate[16:4096], "boot header drift")
    check(set(old) <= set(new), "stock entries removed")
    changed = {k for k in old if old[k][1] != new[k][1]}
    check(changed == {"prop.default", "init.recovery.qcom.rc", "system/bin/recovery", "system/bin/unzip"},
          f"unexpected modified entries {changed}")
    for k in old:
        check(old[k][0] == new[k][0], f"stock metadata changed for {k}")
    android = target / "aarch64-linux-android/release"
    sources = {
        "system/bin/recovery": android / "skyward",
        "system/lib64/libicu.so": android / "libicu.so",
        "skyward/system-init": target / "system-init/aarch64-linux-android/release/system-init",
        "skyward/device.toml": ROOT / "devices/sheng.toml",
        "system/bin/ntfs-3g": ROOT / "resources/ntfs-3g/ntfs-3g",
        "system/etc/init/skyward-mtp.rc": ROOT / "crates/skyward-pack/src/mtp.rc",
        "system/etc/task_profiles.json": ROOT / "crates/skyward-pack/src/task_profiles.json",
    }
    for k in ["KirkMono-OFL.txt", "KirkMono-Regular.ttf", "MiSansVF.ttf"]:
        sources["skyward/" + k] = ROOT / "resources/fonts" / k
    for k in ["COPYING", "COPYING.LIB", "README"]:
        sources["skyward/ntfs-3g-" + k] = ROOT / "resources/ntfs-3g" / k
    links = {"system/bin/" + k for k in ["7za", "avbctl", "resetprop", "unzip", "zstd", "skyward"]}
    check(set(new) == set(old) | set(sources) | links | {"skyward"}, "unexpected archive additions")
    check(new["skyward"][0][:3] == [0o40755, 0, 0], "bad skyward directory")
    for name in links:
        check(stat.S_ISLNK(new[name][0][0]) and new[name][1] == b"recovery" and new[name][0][1:3] == [0, 0], f"bad link {name}")
    programs = {"system/bin/recovery", "skyward/system-init", "system/bin/ntfs-3g"}
    for name, path in sources.items():
        meta, data = new[name]
        check(data == path.read_bytes(), f"source mismatch {name}")
        mode = 0o100755 if name in programs else 0o100644
        check(meta[:3] == [mode, 0, 0], f"wrong permissions on {name}")
    binaries = [elf(name, new[name][1], new) for name in sorted(programs | {"system/lib64/libicu.so"})]
    cfg = tomllib.loads(new["skyward/device.toml"][1].decode())
    check(cfg["device"]["codename"] == "sheng" and cfg["device"]["tablet"] and cfg["device"]["ab"], "wrong device")
    check(cfg["stock"]["recovery"] == STOCK and cfg["stock"]["version"] == VERSION and
          VERSION in cfg["stock"]["package"], "wrong stock configuration")
    check(cfg["firmware"] == {"partition": "modem", "remoteproc": "adsp"}, "processor configuration")
    check(cfg["backup"]["efs"] == ["persist"], "unexpected EFS backup set")
    enforce = next((w["value"] for w in cfg["init"]["writes"] if w["path"] == "/sys/fs/selinux/enforce"), "unchanged")
    rc = "init.recovery.qcom.rc"
    loader = "    wait /sys/kernel/boot_adsp/boot\n    write /sys/kernel/boot_adsp/boot 1\n"
    base = old[rc][1].decode()
    check(base.count(loader) == 1, "unexpected original loader")
    expected = base.replace(loader, "    exec_start skyward-firmware\n")
    expected += ("\nservice skyward-firmware /system/bin/skyward firmware\n    user root\n"
                 "    group root system drmrpc input\n    disabled\n    oneshot\n    seclabel u:r:recovery:s0\n\non init\n")
    expected += "".join("    write {path} {value}\n".format(**w) for w in cfg["init"]["writes"])
    expected += "".join(f"    setprop {k} {v}\n" for k, v in sorted(cfg["init"]["properties"].items()))
    check(new[rc][1] == expected.encode(), "unexpected init changes")
    steps = ["on fs\n", "mount_all /vendor/etc/charger_fstab.qti --early",
             "mount none /vendor/firmware_mnt/image /vendor/firmware bind rec",
             "exec_start skyward-firmware", "wait /sys/class/power_supply/battery"]
    check([expected.index(s) for s in steps] == sorted(expected.index(s) for s in steps), "wrong init order")
    check(any(b"modem" in row and b"slotselect" in row and b"ro" in row
              for row in new["vendor/etc/charger_fstab.qti"][1].splitlines() if not row.lstrip().startswith(b"#")), "firmware fstab")
    props = old["prop.default"][1]
    check(f"ro.build.version.incremental={VERSION}\n".encode() in props and
          b"ro.product.system.device=sheng\n" in props, "wrong stock properties")
    removed = {b"ro.build.version.release", b"ro.build.version.security_patch", b"ro.vendor.build.security_patch"}
    expected_props = b"".join(row for row in props.splitlines(keepends=True) if row.split(b"=", 1)[0] not in removed)
    expected_props += b"\nro.secure=0\nro.adb.secure=0\nro.debuggable=1\nro.ota.allow_downgrade=true\n"
    check(expected_props == new["prop.default"][1], "unexpected property changes")
    return dict(header=4, kernel_bytes=0, stock_entries=len(old), candidate_entries=len(new),
                stock_ramdisk_bytes=before, candidate_ramdisk_bytes=after, stock_unchanged=len(old) - len(changed),
                added=sorted(set(new) - set(old)), modified=sorted(changed), binaries=binaries,
                source_files={k: sha(new[k][1]) for k in sorted(sources)}, init_sequence=steps,
                build_policy=dict(adb_authorization=False, selinux_enforce=enforce, unsigned_vbmeta=True))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("stock", type=Path)
    p.add_argument("candidate", type=Path)
    p.add_argument("target", type=Path)
    p.add_argument("--zip", type=Path)
    args = p.parse_args()
    stock, candidate = args.stock.read_bytes(), args.candidate.read_bytes()
    check(sha(stock) == STOCK, "unexpected stock SHA-256")
    original, packed = footer(stock), footer(candidate)
    check(packed["rollback_index"] == original["rollback_index"] and packed["algorithm"] == 0, "unexpected AVB fields")
    check(packed["image_bytes"] == packed["vbmeta_offset"] == (4096 + struct.unpack_from("<I", candidate, 12)[0] + 4095) & ~4095,
          "unexpected ramdisk coverage")
    result = dict(device="sheng", version=VERSION, stock_sha256=STOCK, stock_avb=original, candidate_avb=packed,
                  image=args.candidate.name, bytes=len(candidate), sha256=sha(candidate), status="offline candidate, hardware untested")
    result.update(compare(stock, candidate, args.target))
    if args.zip:
        with zipfile.ZipFile(args.zip) as archive:
            check(archive.namelist() == [args.candidate.name] and archive.read(args.candidate.name) == candidate, "archive content")
        result["zip"] = dict(name=args.zip.name, bytes=args.zip.stat().st_size, sha256=sha(args.zip.read_bytes()))
    print(json.dumps(result, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
