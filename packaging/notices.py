"""Collect the license declarations and notices for the packaged Rust target."""

import json
import subprocess
from pathlib import Path


def rust_notices(platform, output):
    target = "x86_64-" + (
        "unknown-linux-gnu" if platform == "linux" else "pc-windows-msvc"
    )
    metadata = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--frozen",
                "--format-version",
                "1",
                "--filter-platform",
                target,
            ]
        )
    )
    resolve = metadata["resolve"]
    root_id = resolve.get("root")
    if root_id:
        by_id = {node["id"]: node for node in resolve["nodes"]}
        active = set()
        stack = [root_id]
        while stack:
            current = stack.pop()
            if current in active or current not in by_id:
                continue
            active.add(current)
            stack.extend(by_id[current].get("dependencies", []))
    else:
        active = {node["id"] for node in resolve["nodes"]}
    packages = [p for p in metadata["packages"] if p["id"] in active and p["source"]]
    if not packages:
        raise ValueError("Missing Rust dependency graph")
    with output.open("w", encoding="utf-8", newline="\n") as stream:
        for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
            crate = Path(package["manifest_path"]).parent
            label = f"{package['name']} {package['version']}"
            license_id = package["license"] or package["license_file"]
            if not license_id:
                raise ValueError(f"Missing license declaration for {label}")
            print(f"\n{'=' * 72}\n{label} ({license_id})", file=stream)
            print(package["repository"] or package["homepage"] or "", file=stream)
            for name in package["authors"]:
                print(name, file=stream)
            texts = [
                f
                for f in crate.iterdir()
                if f.is_file()
                and f.name.lower().startswith(
                    (
                        "license",
                        "licence",
                        "copyright",
                        "copying",
                        "notice",
                        "third_party",
                    )
                )
            ]
            if package["name"] == "aws-lc-sys":
                texts.append(crate / "aws-lc/LICENSE")
            if not texts:
                # Some workspace crates declare Apache-2.0 in Cargo.toml
                # without republishing their repository-wide license text.
                if "Apache-2.0" in license_id:
                    texts.append(next(Path("vendor").glob("serde-*/LICENSE-APACHE")))
                elif "MIT" in license_id:
                    texts.append(next(Path("vendor").glob("serde-*/LICENSE-MIT")))
                elif license_id == "BSL-1.0":
                    texts.append(next(Path("vendor").glob("error-code-*/LICENSE")))
                elif license_id == "CC0-1.0":
                    texts.append(
                        next(
                            Path("vendor").glob(
                                "wayland-protocols-plasma-*/plasma-wayland-protocols/LICENSES/CC0-1.0.txt"
                            )
                        )
                    )
                else:
                    raise ValueError(f"Missing notice for {label}")
            for text in sorted(texts):
                print(text.read_text(encoding="utf-8"), file=stream)
    print(f"Collected notices for {len(packages)} Rust packages")
