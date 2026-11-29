"""Package a release of Wyrd for one platform, and its notes.

    python -I scripts/package.py archive <target> <out dir>
    python -I scripts/package.py component <out dir>
    python -I scripts/package.py vsix <out dir>
    python -I scripts/package.py notes <version>

`archive` puts the release builds of `wyrd` and `reeve` (target/release), with the
README, the changelog, the license and notice, the examples, and the editor support, into
wyrd-<version>-<target>.zip for Windows and wyrd-<version>-<target>.tar.gz elsewhere,
each beside a .sha256 file. `component` does the same for the WebAssembly component
(`wyrd run --component`), built for wasm32-unknown-unknown. `vsix` packs the VS Code
extension (editors/vscode, without its tests) as wyrd-vscode-<version>.vsix, the file
`code --install-extension` takes. `notes` prints the changelog's section for a version,
which a release is published with.

The release workflow (.github/workflows/release.yml) runs these; so can anyone, from the
repository's root, after `cargo build --release --locked -p wyrd-cli -p reeve`.
Standard library only.
"""
from __future__ import annotations

import hashlib
import json
import re
import shutil
import sys
import tarfile
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parent.parent
FILES = ["README.md", "CHANGELOG.md", "LICENSE", "NOTICE"]


def version() -> str:
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    section = manifest.split("[workspace.package]", 1)[1]
    found = re.search(r'^version = "([^"]+)"', section, re.MULTILINE)
    if not found:
        raise SystemExit("Cargo.toml's [workspace.package] names no version")
    return found.group(1)


def sha256(path: Path) -> Path:
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    beside = path.with_name(path.name + ".sha256")
    beside.write_text(f"{digest}  {path.name}\n", encoding="utf-8", newline="\n")
    return beside


def tree(name: str) -> list[Path]:
    """Every file beneath a directory of the repository, in order."""
    return sorted(p for p in (ROOT / name).rglob("*") if p.is_file())


def archive(target: str, out: Path) -> Path:
    windows = "windows" in target
    exe = ".exe" if windows else ""
    binaries = [ROOT / "target" / "release" / f"{name}{exe}" for name in ("wyrd", "reeve")]
    for binary in binaries:
        if not binary.is_file():
            raise SystemExit(f"{binary} is not built: cargo build --release --locked -p wyrd-cli -p reeve")
    name = f"wyrd-{version()}-{target}"
    entries = [(binary, binary.name) for binary in binaries]
    entries += [(ROOT / f, f) for f in FILES]
    for directory in ("examples", "editors"):
        entries += [(p, p.relative_to(ROOT).as_posix()) for p in tree(directory)]
    out.mkdir(parents=True, exist_ok=True)
    if windows:
        path = out / f"{name}.zip"
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zipped:
            for source, inside in entries:
                zipped.write(source, f"{name}/{inside}")
    else:
        path = out / f"{name}.tar.gz"
        with tarfile.open(path, "w:gz") as tarred:
            for source, inside in entries:
                info = tarred.gettarinfo(str(source), f"{name}/{inside}")
                info.mode = 0o755 if source in binaries else 0o644
                info.uid = info.gid = 0
                info.uname = info.gname = ""
                with source.open("rb") as data:
                    tarred.addfile(info, data)
    return path


def component(out: Path) -> Path:
    built = ROOT / "target" / "wasm32-unknown-unknown" / "release" / "weft_component.wasm"
    if not built.is_file():
        raise SystemExit(
            f"{built} is not built: cargo build --release --locked -p weft-component "
            "--target wasm32-unknown-unknown"
        )
    out.mkdir(parents=True, exist_ok=True)
    path = out / f"weft_component-{version()}.wasm"
    shutil.copyfile(built, path)
    return path


# What each kind of file in a .vsix is, as the package format requires it be said.
CONTENT_TYPES = {
    ".js": "application/javascript",
    ".json": "application/json",
    ".txt": "text/plain",
    ".vsixmanifest": "text/xml",
}


def attribute(text: str) -> str:
    return escape(text, {'"': "&quot;"})


def vsixmanifest(manifest: dict) -> str:
    """The package's own manifest, as `vsce package` writes one, from package.json."""
    categories = ",".join(manifest.get("categories", []))
    return f"""<?xml version="1.0" encoding="utf-8"?>
<PackageManifest Version="2.0.0" xmlns="http://schemas.microsoft.com/developer/vsx-schema/2011" xmlns:d="http://schemas.microsoft.com/developer/vsx-schema-design/2011">
  <Metadata>
    <Identity Language="en-US" Id="{attribute(manifest["name"])}" Version="{attribute(manifest["version"])}" Publisher="{attribute(manifest["publisher"])}" />
    <DisplayName>{escape(manifest["displayName"])}</DisplayName>
    <Description xml:space="preserve">{escape(manifest["description"])}</Description>
    <Tags>wyrd</Tags>
    <Categories>{escape(categories)}</Categories>
    <GalleryFlags>Public</GalleryFlags>
    <Properties>
      <Property Id="Microsoft.VisualStudio.Code.Engine" Value="{attribute(manifest["engines"]["vscode"])}" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionDependencies" Value="" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionPack" Value="" />
      <Property Id="Microsoft.VisualStudio.Code.ExtensionKind" Value="workspace" />
      <Property Id="Microsoft.VisualStudio.Code.LocalizedLanguages" Value="" />
      <Property Id="Microsoft.VisualStudio.Services.Links.Source" Value="{attribute(manifest["repository"]["url"])}" />
    </Properties>
    <License>extension/LICENSE.txt</License>
  </Metadata>
  <Installation>
    <InstallationTarget Id="Microsoft.VisualStudio.Code" />
  </Installation>
  <Dependencies />
  <Assets>
    <Asset Type="Microsoft.VisualStudio.Code.Manifest" Path="extension/package.json" Addressable="true" />
    <Asset Type="Microsoft.VisualStudio.Services.Content.License" Path="extension/LICENSE.txt" Addressable="true" />
  </Assets>
</PackageManifest>
"""


def vsix(out: Path) -> Path:
    """The VS Code extension as a .vsix: its files beneath `extension/`, its tests left
    out, the license beside them, and the two files the package format adds."""
    source = ROOT / "editors" / "vscode"
    manifest = json.loads((source / "package.json").read_text(encoding="utf-8"))
    if manifest["version"] != version():
        raise SystemExit(
            f"editors/vscode/package.json is version {manifest['version']}, "
            f"the workspace {version()}"
        )
    entries = [
        (p, "extension/" + p.relative_to(source).as_posix())
        for p in tree("editors/vscode")
        if p.relative_to(source).parts[0] != "test"
    ]
    entries.append((ROOT / "LICENSE", "extension/LICENSE.txt"))
    suffixes = {Path(inside).suffix for _, inside in entries} | {".vsixmanifest"}
    unknown = suffixes - CONTENT_TYPES.keys()
    if unknown:
        raise SystemExit(f"no content type for {sorted(unknown)}: add it to CONTENT_TYPES")
    defaults = "".join(
        f'<Default Extension="{suffix}" ContentType="{CONTENT_TYPES[suffix]}" />'
        for suffix in sorted(suffixes)
    )
    types = (
        '<?xml version="1.0" encoding="utf-8"?>\n'
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
        f"{defaults}</Types>\n"
    )
    out.mkdir(parents=True, exist_ok=True)
    path = out / f"wyrd-vscode-{version()}.vsix"
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zipped:
        zipped.writestr("[Content_Types].xml", types)
        zipped.writestr("extension.vsixmanifest", vsixmanifest(manifest))
        for file, inside in entries:
            zipped.write(file, inside)
    return path


def notes(wanted: str) -> str:
    wanted = wanted.removeprefix("v")
    text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    sections = re.split(r"^## ", text, flags=re.MULTILINE)
    for section in sections[1:]:
        heading = section.split("\n", 1)[0]
        if heading.split()[0] == wanted:
            return "\n".join(section.split("\n")[1:]).strip() + "\n"
    raise SystemExit(f"CHANGELOG.md has no section for {wanted}")


def main() -> None:
    match sys.argv[1:]:
        case ["archive", target, out]:
            path = archive(target, Path(out))
            print(path)
            print(sha256(path))
        case ["component", out]:
            path = component(Path(out))
            print(path)
            print(sha256(path))
        case ["vsix", out]:
            path = vsix(Path(out))
            print(path)
            print(sha256(path))
        case ["notes", wanted]:
            sys.stdout.write(notes(wanted))
        case _:
            raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
