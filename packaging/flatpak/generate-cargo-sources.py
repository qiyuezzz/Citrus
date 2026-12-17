#!/usr/bin/env python3
"""Generate Flatpak offline cargo-sources.json from Cargo.lock using only the Python stdlib."""

import argparse
import json
import tomllib
from pathlib import Path
from urllib.parse import parse_qs, urlparse

CRATES_IO_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"


def parse_git_source(source: str) -> tuple[str, str, dict[str, str], str]:
    raw_url = source.removeprefix("git+")
    parsed = urlparse(raw_url)
    commit = parsed.fragment
    if not commit:
        raise ValueError(f"Git dependency missing commit fragment: {source}")
    base_url = parsed._replace(query="", fragment="").geturl()
    source_key = parsed._replace(fragment="").geturl()
    params = parse_qs(parsed.query)
    selector: dict[str, str] = {}
    for key in ("rev", "branch", "tag"):
        if key in params and params[key]:
            selector[key] = params[key][0]
            break
    return source_key, base_url, selector, commit


def generate_sources(lock_path: Path) -> list[dict]:
    lock_data = tomllib.loads(lock_path.read_text(encoding="utf-8"))
    packages = lock_data.get("package", [])

    sources: list[dict] = []
    git_sources: dict[str, tuple[str, dict[str, str]]] = {}

    for pkg in packages:
        name = pkg["name"]
        version = pkg["version"]
        source = pkg.get("source")
        if not source:
            continue

        dest = f"cargo/vendor/{name}-{version}"

        if source == CRATES_IO_SOURCE:
            checksum = pkg["checksum"]
            sources.append(
                {
                    "type": "archive",
                    "archive-type": "tar-gzip",
                    "url": f"https://static.crates.io/crates/{name}/{name}-{version}.crate",
                    "sha256": checksum,
                    "dest": dest,
                }
            )
            sources.append(
                {
                    "type": "inline",
                    "dest": dest,
                    "dest-filename": ".cargo-checksum.json",
                    "contents": json.dumps({"files": {}, "package": checksum}),
                }
            )
        elif source.startswith("git+"):
            source_key, base_url, selector, commit = parse_git_source(source)
            sources.append(
                {
                    "type": "git",
                    "url": base_url,
                    "commit": commit,
                    "dest": dest,
                }
            )
            sources.append(
                {
                    "type": "inline",
                    "dest": dest,
                    "dest-filename": ".cargo-checksum.json",
                    "contents": json.dumps({"files": {}, "package": None}),
                }
            )
            git_sources[source_key] = (base_url, selector)
        else:
            raise ValueError(f"Unsupported Cargo.lock package source for {name}: {source}")

    config_lines = [
        "[source.crates-io]",
        'replace-with = "vendored-sources"',
        "",
    ]
    for source_key, (base_url, selector) in sorted(git_sources.items()):
        config_lines.append(f'[source."{source_key}"]')
        config_lines.append(f'git = "{base_url}"')
        for k, v in selector.items():
            config_lines.append(f'{k} = "{v}"')
        config_lines.append('replace-with = "vendored-sources"')
        config_lines.append("")

    config_lines.extend(
        [
            "[source.vendored-sources]",
            'directory = "cargo/vendor"',
            "",
        ]
    )

    sources.append(
        {
            "type": "inline",
            "dest": "cargo",
            "dest-filename": "config.toml",
            "contents": "\n".join(config_lines),
        }
    )

    return sources


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Generate Flatpak cargo-sources.json from Cargo.lock."
    )
    parser.add_argument(
        "lockfile",
        nargs="?",
        default="Cargo.lock",
        help="Path to Cargo.lock (default: Cargo.lock)",
    )
    parser.add_argument(
        "-o",
        "--output",
        default="packaging/flatpak/cargo-sources.json",
        help="Output JSON path (default: packaging/flatpak/cargo-sources.json)",
    )
    args = parser.parse_args()

    sources = generate_sources(Path(args.lockfile))
    output_path = Path(args.output)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_text(json.dumps(sources, indent=2) + "\n", encoding="utf-8")
    print(f"Generated {len(sources)} source entries in {output_path}")


if __name__ == "__main__":
    main()
