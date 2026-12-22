"""Validate the built libmpv, linked components and build flags before staging."""

import configparser
import hashlib
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

LINUX_LIBS = {
    "libm.so.6",
    "libc.so.6",
    "libstdc++.so.6",
    "libgcc_s.so.1",
    "libatomic.so.1",
    "libfontconfig.so.1",
    "libasound.so.2",
    "libgnutls.so.30",
}
WINDOWS_LIBS = {
    name + ".dll"
    for name in [
        "advapi32",
        "avrt",
        "bcrypt",
        "crypt32",
        "d3d11",
        "d3dcompiler_47",
        "dwmapi",
        "dxgi",
        "gdi32",
        "imm32",
        "kernel32",
        "msvcrt",
        "ncrypt",
        "ntdll",
        "ole32",
        "api-ms-win-core-path-l1-1-0",
        "secur32",
        "shcore",
        "shell32",
        "shlwapi",
        "user32",
        "uxtheme",
        "version",
        "ws2_32",
    ]
}
NOTICES = [
    "mpv/Copyright",
    "mpv/LICENSE.LGPL",
    "mpv/LICENSE.GPL",
    "ffmpeg/LICENSE.md",
    "ffmpeg/COPYING.LGPLv2.1",
    "libass/COPYING",
    "libplacebo/LICENSE",
    "dav1d/COPYING",
    "zlib/LICENSE",
    "fribidi/COPYING",
    "harfbuzz/COPYING",
    "fast_float/LICENSE-MIT",
    "freetype/docs/FTL.TXT",
    "freetype/LICENSE.TXT",
    "Vulkan-Headers/LICENSE.md",
    "Vulkan-Headers/LICENSES/Apache-2.0.txt",
    "Vulkan-Headers/LICENSES/MIT.txt",
]


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def flags(path, expected):
    defines = dict(re.findall(r"^#define (\w+) (.+)$", path.read_text(), re.MULTILINE))
    for name, value in expected.items():
        if defines.get(name) != str(value):
            raise ValueError(f"{path.name} requires {name}={value}")
    return defines


def configuration(work, windows):
    mpv_expected = {
        "HAVE_GPL": 0,
        "HAVE_GL": 1,
        "HAVE_LIBASS": 1,
        "HAVE_LIBPLACEBO": 1,
        "HAVE_WASAPI" if windows else "HAVE_ALSA": 1,
    }
    if windows:
        mpv_expected["HAVE_D3D11"] = 1
    mpv = flags(work / "build-mpv/config.h", mpv_expected)
    ffmpeg = flags(
        work / "build-ffmpeg/config.h",
        {
            "CONFIG_GPL": 0,
            "CONFIG_VERSION3": 0,
            "CONFIG_NONFREE": 0,
            "FFMPEG_LICENSE": '"LGPL version 2.1 or later"',
            "CONFIG_SCHANNEL" if windows else "CONFIG_GNUTLS": 1,
        },
    )
    flags(
        work / "build-ffmpeg/config_components.h",
        {
            "CONFIG_HTTPS_PROTOCOL": 1,
            "CONFIG_LIBDAV1D_DECODER": 1,
            "CONFIG_HEVC_DECODER": 1,
            "CONFIG_H264_DECODER": 1,
            "CONFIG_AAC_DECODER": 1,
            "CONFIG_MATROSKA_DEMUXER": 1,
        },
    )
    flags(
        work / "build-libass/config.h",
        {
            "CONFIG_ASM": 1,
            "CONFIG_DIRECTWRITE" if windows else "CONFIG_FONTCONFIG": 1,
        },
    )
    builds = {}
    for name in (
        "mpv",
        "libass",
        "libplacebo",
        "dav1d",
        "fribidi",
        "harfbuzz",
        "freetype",
    ):
        build = work / f"build-{name}"
        info = json.loads((build / "meson-info/intro-projectinfo.json").read_text())
        config = configparser.ConfigParser()
        config.read(build / "meson-private/cmd_line.txt")
        builds[name] = {"version": info["version"], "options": dict(config["options"])}
    builds["mpv"]["flags"] = json.loads(mpv["CONFIGURATION"])
    builds["mpv"]["features"] = json.loads(mpv["FULLCONFIG"])
    builds["ffmpeg"] = {
        "version": (work / "ffmpeg/RELEASE").read_text().strip(),
        "flags": json.loads(ffmpeg["FFMPEG_CONFIGURATION"]),
        "license": json.loads(ffmpeg["FFMPEG_LICENSE"]),
    }
    return builds


def stage(platform, work, destination):
    if platform not in {"windows", "linux"}:
        raise ValueError("Expected windows or linux")
    windows = platform == "windows"
    builds = configuration(work, windows)
    library = "libmpv-2.dll" if windows else "libmpv.so.2"
    destination.mkdir(parents=True, exist_ok=False)
    path = destination / library
    shutil.copyfile(work / "install" / ("bin" if windows else "lib") / library, path)
    prefix = "x86_64-w64-mingw32-" if windows else ""
    subprocess.run([prefix + "strip", "--strip-unneeded", path], check=True)
    header = subprocess.check_output([prefix + "objdump", "-p", path], text=True)
    linked = sorted(
        n.lower() for n in re.findall(r"(?:NEEDED|DLL Name:)\s+(\S+)", header)
    )
    unexpected = set(linked) - (WINDOWS_LIBS if windows else LINUX_LIBS)
    if not linked or unexpected:
        raise ValueError(f"Unexpected media dependencies {unexpected}")

    notices = destination / "licenses/media"
    names = NOTICES.copy()
    if windows:
        names += [
            "shaderc/LICENSE",
            "glslang/LICENSE.txt",
            "SPIRV-Headers/LICENSE",
            "SPIRV-Tools/LICENSE",
            "SPIRV-Cross/LICENSE",
        ]
    else:
        names += [
            "type2-runtime/LICENSE",
            "fuse/LICENSE",
            "fuse/LGPL2.txt",
            "squashfuse/LICENSE",
        ]
    for name in names:
        target = notices / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(work / name, target)
    if windows:
        for package in ("gcc-13-base", "mingw-w64-common"):
            shutil.copyfile(
                Path("/usr/share/doc") / package / "copyright", notices / package
            )
    lock = Path(__file__).with_name("sources.lock")
    shutil.copyfile(lock, destination / "sources.lock")
    audit = {
        "platform": platform,
        "library": library,
        "sha256": sha256(path),
        "sources": sha256(lock),
        "system_libraries": linked,
        "builds": builds,
    }
    (destination / "media-audit.json").write_text(
        json.dumps(audit, indent=2, sort_keys=True) + "\n"
    )
    print(f"Audited {platform} {library} {sha256(path)}")


if __name__ == "__main__":
    stage(sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]))
