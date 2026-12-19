"""Stage a self-contained media runtime, the native player and notices."""

import datetime
import json
import os
import shutil
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

from audit import sha256
from notices import rust_notices


def appimage(stage, out, epoch):
    for name in ("AppRun", "suyori-desktop.desktop", "suyori-desktop.svg"):
        shutil.copyfile(Path("packaging") / name, stage / name)
    (stage / "AppRun").chmod(0o755)
    (stage / ".DirIcon").symlink_to("suyori-desktop.svg")
    runtime = Path("archives/runtime-x86_64")
    pinned = {
        n: d
        for d, n, _ in (
            line.split()
            for line in Path("packaging/sources.lock").read_text().splitlines()
        )
    }
    if sha256(runtime) != pinned[runtime.name]:
        raise ValueError("Unexpected AppImage runtime")
    image = stage.parent / "application.squashfs"
    subprocess.run(
        [
            "mksquashfs",
            stage,
            image,
            "-comp",
            "zstd",
            "-noappend",
            "-all-root",
            "-no-xattrs",
            "-no-progress",
            "-mkfs-time",
            str(epoch),
            "-all-time",
            str(epoch),
        ],
        check=True,
        env={k: v for k, v in os.environ.items() if k != "SOURCE_DATE_EPOCH"},
    )
    with out.open("wb") as stream:
        for part in (runtime, image):
            with part.open("rb") as src:
                shutil.copyfileobj(src, stream)
    out.chmod(0o755)


def portable_zip(stage, out, epoch):
    stamp = datetime.datetime.fromtimestamp(epoch, datetime.UTC).timetuple()[:6]
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for path in sorted(stage.rglob("*")):
            if path.is_file():
                name = "Suyori/" + path.relative_to(stage).as_posix()
                info = zipfile.ZipInfo(name, stamp)
                info.create_system = 3
                info.external_attr = 0o100644 << 16
                archive.writestr(
                    info, path.read_bytes(), compress_type=zipfile.ZIP_DEFLATED
                )


def package(platform, runtime, directory):
    windows = platform == "windows"
    if platform not in ("linux", "windows"):
        raise ValueError("Expected linux or windows")
    stage = directory / "stage"
    epoch = int(Path("SOURCE_DATE_EPOCH").read_text())
    metadata = json.loads((runtime / "media-audit.json").read_text())
    library = "libmpv-2.dll" if windows else "libmpv.so.2"
    if (
        metadata["platform"] != platform
        or metadata["library"] != library
        or sha256(runtime / library) != metadata["sha256"]
        or sha256(Path("packaging/sources.lock")) != metadata["sources"]
        or sha256(runtime / "sources.lock") != metadata["sources"]
    ):
        raise ValueError("Media binary or source list does not match the build audit")
    shutil.copytree(runtime, stage)
    shutil.copytree("licenses", stage / "licenses", dirs_exist_ok=True)
    rust_notices(platform, stage / "licenses/rust.txt")
    for name in ("LICENSE", "README.md", "THIRD_PARTY_NOTICES.md", "REVISION"):
        shutil.copyfile(name, stage / name)
    executable = "suyori-desktop" + (".exe" if windows else "")
    binary = stage / executable
    shutil.copy(Path("target/release") / executable, binary)
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    inventory = {
        "version": version,
        "revision": Path("REVISION").read_text().strip(),
        "target": platform + "-x86_64",
        "binary": executable,
        "sha256": sha256(binary),
    }
    (stage / "build.json").write_text(
        json.dumps(inventory, sort_keys=True, indent=2) + "\n"
    )
    out = directory / "dist"
    out.mkdir()
    artifact = (
        out / f"suyori-desktop-{platform}-x86_64.{'zip' if windows else 'AppImage'}"
    )
    (portable_zip if windows else appimage)(stage, artifact, epoch)
    (out / f"SHA256SUMS-{platform}").write_text(
        f"{sha256(artifact)}  {artifact.name}\n", newline="\n"
    )
    print(f"{artifact.name} {sha256(artifact)}")


if __name__ == "__main__":
    package(sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]))
