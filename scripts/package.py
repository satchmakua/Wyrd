"""Package a release of Wyrd for one platform, and its notes.

    python -I scripts/package.py archive <target> <out dir>
    python -I scripts/package.py component <out dir>
    python -I scripts/package.py vsix <out dir>
    python -I scripts/package.py wheel <target> <out dir> [--binary <path>]
    python -I scripts/package.py notes <version>

`archive` puts the release builds of `wyrd` and `reeve` (target/release), with the
README, the changelog, the license and notice, the examples, and the editor support, into
wyrd-<version>-<target>.zip for Windows and wyrd-<version>-<target>.tar.gz elsewhere,
each beside a .sha256 file. `component` does the same for the WebAssembly component
(`wyrd run --component`), built for wasm32-unknown-unknown. `vsix` packs the VS Code
extension (editors/vscode, without its tests) as wyrd-vscode-<version>.vsix, the file
`code --install-extension` takes. `wheel` packs the Python SDK (sdk/python) as a wheel
of wyrd-weft that carries the release build of `wyrd` for the target, which pip installs
among the environment's scripts; `--binary` names another build, and the target `any`
makes the wheel with no binary, for platforms with no wheel of their own. `notes` prints
the changelog's section for a version, which a release is published with.

The release workflow (.github/workflows/release.yml) runs these; so can anyone, from the
repository's root, after `cargo build --release --locked -p wyrd-cli -p reeve`.
Standard library only.
"""
from __future__ import annotations

import base64
import hashlib
import json
import re
import shutil
import struct
import sys
import tarfile
import tomllib
import zipfile
from pathlib import Path
from typing import Any, cast
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parent.parent
FILES = ["README.md", "CHANGELOG.md", "LICENSE", "NOTICE"]
SDK = ROOT / "sdk" / "python"


def version() -> str:
    """The workspace's version, from Cargo.toml.

    Returns:
        The version.

    Raises:
        SystemExit: If ``[workspace.package]`` names no version.
    """
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    section = manifest.split("[workspace.package]", 1)[1]
    found = re.search(r'^version = "([^"]+)"', section, re.MULTILINE)
    if not found:
        raise SystemExit("Cargo.toml's [workspace.package] names no version")
    return found.group(1)


def sha256(path: Path) -> Path:
    """Write a file's SHA-256 beside it, as ``sha256sum`` would.

    Args:
        path: The file.

    Returns:
        The ``.sha256`` file.
    """
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    beside = path.with_name(path.name + ".sha256")
    beside.write_text(f"{digest}  {path.name}\n", encoding="utf-8", newline="\n")
    return beside


def tree(name: str) -> list[Path]:
    """Every file beneath a directory of the repository, in order.

    Args:
        name: The directory, relative to the repository's root.

    Returns:
        The files.
    """
    return sorted(p for p in (ROOT / name).rglob("*") if p.is_file())


def archive(target: str, out: Path) -> Path:
    """Pack the release builds, the docs, the examples, and the editor support.

    Args:
        target: The target the binaries were built for.
        out: The directory to write into.

    Returns:
        The archive: a .zip for Windows, a .tar.gz elsewhere.

    Raises:
        SystemExit: If a release binary is not built.
    """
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
    """Copy the WebAssembly component, named for the version.

    Args:
        out: The directory to write into.

    Returns:
        The copy.

    Raises:
        SystemExit: If the component is not built.
    """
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
    """Escape text for an XML attribute in double quotes.

    Args:
        text: The text.

    Returns:
        The escaped text.
    """
    return escape(text, {'"': "&quot;"})


def vsixmanifest(manifest: dict[str, Any]) -> str:
    """The package's own manifest, as `vsce package` writes one, from package.json.

    Args:
        manifest: The extension's package.json.

    Returns:
        The manifest's XML.
    """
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
    """The VS Code extension as a .vsix.

    Its files go beneath `extension/`, its tests left out, the license beside them, and the
    two files the package format adds.

    Args:
        out: The directory to write into.

    Returns:
        The .vsix.

    Raises:
        SystemExit: If package.json's version is not the workspace's, or a file has no
            content type.
    """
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


# What a wheel of wyrd-weft carries for each target: the binary's name, and the operating
# system its metadata names.
PLATFORMS = {
    "x86_64-pc-windows-msvc": ("wyrd.exe", "Operating System :: Microsoft :: Windows"),
    "x86_64-unknown-linux-gnu": ("wyrd", "Operating System :: POSIX :: Linux"),
    "any": (None, "Operating System :: OS Independent"),
}

# The libraries a manylinux wheel may take from the system (PEP 600): glibc's own, and
# libgcc_s, which every glibc system has.
MANYLINUX_LIBRARIES = {
    "libc.so.6",
    "libm.so.6",
    "libpthread.so.0",
    "libdl.so.2",
    "librt.so.1",
    "libutil.so.1",
    "libgcc_s.so.1",
    "ld-linux-x86-64.so.2",
}

# The DLLs a Windows wheel's binary may not ask of the machine: the Visual C++
# redistributable's, which a clean Windows does not have.
REDISTRIBUTABLE = re.compile(r"(vcruntime|msvcp|concrt|vccorlib)\d+.*\.dll", re.IGNORECASE)

# Every entry of a wheel is dated this, so the same inputs make the same bytes.
WHEEL_DATE = (1980, 1, 1, 0, 0, 0)


def project() -> dict[str, Any]:
    """The SDK's metadata, from its pyproject.toml: one source for both ways it is built.

    Returns:
        The ``[project]`` table.
    """
    text = (SDK / "pyproject.toml").read_text(encoding="utf-8")
    return cast(dict[str, Any], tomllib.loads(text)["project"])


def lf(path: Path) -> bytes:
    """A text file's bytes with LF line ends, however the checkout wrote them.

    Args:
        path: The file.

    Returns:
        Its bytes.
    """
    return path.read_bytes().replace(b"\r\n", b"\n")


def elf_needs(binary: bytes) -> tuple[list[str], dict[str, set[str]]]:
    """What an x86-64 ELF binary asks of the system.

    That is the libraries it names (DT_NEEDED), and for each library the symbol versions it
    asks for (the .gnu.version_r section).

    Args:
        binary: The binary's bytes.

    Returns:
        The libraries, and each one's symbol versions.

    Raises:
        SystemExit: If it is not a 64-bit little-endian x86-64 ELF binary.
    """
    if binary[:4] != b"\x7fELF" or binary[4] != 2 or binary[5] != 1:
        raise SystemExit("not a 64-bit little-endian ELF binary")
    (machine,) = struct.unpack_from("<H", binary, 0x12)
    if machine != 62:
        raise SystemExit(f"not an x86-64 binary (ELF machine {machine})")
    (start,) = struct.unpack_from("<Q", binary, 0x28)
    size, count = struct.unpack_from("<HH", binary, 0x3A)
    # Each section: name, type, flags, address, offset, size, link, info, align, entry size.
    sections = [struct.unpack_from("<IIQQQQIIQQ", binary, start + i * size) for i in range(count)]

    def string(table: int, at: int) -> str:
        first = sections[table][4] + at
        return binary[first : binary.index(b"\0", first)].decode("ascii")

    needed: list[str] = []
    versions: dict[str, set[str]] = {}
    for _, kind, _, _, offset, length, link, info, _, _ in sections:
        if kind == 6:  # SHT_DYNAMIC
            for at in range(offset, offset + length, 16):
                tag, value = struct.unpack_from("<qQ", binary, at)
                if tag == 0:
                    break
                if tag == 1:  # DT_NEEDED
                    needed.append(string(link, value))
        elif kind == 0x6FFFFFFE:  # SHT_GNU_verneed
            at = offset
            for _ in range(info):
                _, entries, file, aux, following = struct.unpack_from("<HHIII", binary, at)
                names = versions.setdefault(string(link, file), set())
                entry = at + aux
                for _ in range(entries):
                    _, _, _, name, next_aux = struct.unpack_from("<IHHII", binary, entry)
                    names.add(string(link, name))
                    entry += next_aux
                at += following
    return needed, versions


def manylinux_tag(binary: bytes) -> str:
    """The manylinux tag a Linux binary earns (PEP 600).

    That is the newest glibc it asks for, as long as it needs nothing a manylinux system
    does not promise.

    Args:
        binary: The binary's bytes.

    Returns:
        The tag: ``manylinux_2_34_x86_64``.

    Raises:
        SystemExit: If it needs a library or a symbol version manylinux does not promise.
    """
    needed, versions = elf_needs(binary)
    foreign = sorted(set(needed) - MANYLINUX_LIBRARIES)
    if foreign:
        raise SystemExit(f"the binary needs {', '.join(foreign)}, which manylinux does not promise")
    newest = (2, 17)
    for library, names in sorted(versions.items()):
        for name in sorted(names):
            glibc = re.fullmatch(r"GLIBC_(\d+)\.(\d+)(?:\.\d+)?", name)
            gcc = re.fullmatch(r"GCC_(\d+(?:\.\d+)*)", name)
            if glibc:
                newest = max(newest, (int(glibc[1]), int(glibc[2])))
            elif gcc and tuple(int(p) for p in gcc[1].split(".")) <= (4, 8, 0):
                pass
            else:
                raise SystemExit(f"the binary asks {library} for {name}, which manylinux does not cover")
    return f"manylinux_{newest[0]}_{newest[1]}_x86_64"


def pe_imports(binary: bytes) -> list[str]:
    """The DLLs an x86-64 Windows binary imports, from its import directory.

    Args:
        binary: The binary's bytes.

    Returns:
        The DLLs' names, in the order the directory lists them.

    Raises:
        SystemExit: If it is not an x86-64 PE32+ binary.
    """
    if binary[:2] != b"MZ":
        raise SystemExit("not a Windows binary")
    (pe,) = struct.unpack_from("<I", binary, 0x3C)
    if binary[pe : pe + 4] != b"PE\0\0":
        raise SystemExit("not a PE binary")
    machine, count, _, _, _, optional_size, _ = struct.unpack_from("<HHIIIHH", binary, pe + 4)
    if machine != 0x8664:
        raise SystemExit(f"not an x86-64 binary (PE machine {machine:#x})")
    optional = pe + 24
    if struct.unpack_from("<H", binary, optional)[0] != 0x20B:
        raise SystemExit("not a PE32+ binary")
    # A PE32+ optional header's data directories begin 112 bytes in; the second is imports.
    imports, _ = struct.unpack_from("<II", binary, optional + 112 + 8)
    table = optional + optional_size
    # Each section's virtual size, address, raw size, and file offset.
    sections = [struct.unpack_from("<IIII", binary, table + 40 * i + 8) for i in range(count)]

    def offset(rva: int) -> int:
        for size, address, raw_size, raw in sections:
            if address <= rva < address + max(size, raw_size):
                return cast(int, rva - address + raw)
        raise SystemExit(f"the import directory names {rva:#x}, which lies in no section")

    names: list[str] = []
    at = offset(imports)
    while True:
        lookup, _, _, name, thunks = struct.unpack_from("<IIIII", binary, at)
        if not (lookup or name or thunks):
            return names
        first = offset(name)
        names.append(binary[first : binary.index(b"\0", first)].decode("ascii"))
        at += 20


def windows_tag(binary: bytes) -> str:
    """The tag a Windows binary earns, once it asks nothing of the Visual C++ redistributable.

    Its C runtime must be linked in.

    Args:
        binary: The binary's bytes.

    Returns:
        The tag: ``win_amd64``.

    Raises:
        SystemExit: If it imports a DLL of the redistributable.
    """
    needed = sorted(n for n in pe_imports(binary) if REDISTRIBUTABLE.fullmatch(n))
    if needed:
        raise SystemExit(
            f"the binary needs {', '.join(needed)} from the Visual C++ redistributable, which a "
            "clean Windows does not have: build it with the C runtime linked statically "
            "(-C target-feature=+crt-static, as .cargo/config.toml sets)"
        )
    return "win_amd64"


def wheel_metadata(meta: dict[str, Any], system: str) -> str:
    """The wheel's METADATA (version 2.1, which every pip reads), from pyproject.toml.

    Args:
        meta: The ``[project]`` table.
        system: The operating-system classifier for the wheel's target.

    Returns:
        The METADATA file's text.
    """
    lines = [
        "Metadata-Version: 2.1",
        f"Name: {meta['name']}",
        f"Version: {meta['version']}",
        f"Summary: {meta['description']}",
        f"Author: {', '.join(author['name'] for author in meta.get('authors', []))}",
        f"License: {meta['license']['text']}",
    ]
    lines += [f"Project-URL: {label}, {url}" for label, url in meta.get("urls", {}).items()]
    lines += [
        f"Classifier: {c}"
        for c in meta.get("classifiers", [])
        if not c.startswith("Operating System ::")
    ]
    lines += [
        f"Classifier: {system}",
        f"Requires-Python: {meta['requires-python']}",
        "Description-Content-Type: text/markdown",
    ]
    readme = lf(SDK / meta["readme"]).decode("utf-8")
    return "\n".join(lines) + "\n\n" + readme


def record_hash(data: bytes) -> str:
    """A file's hash, as a wheel's RECORD writes it.

    Args:
        data: The file's bytes.

    Returns:
        ``sha256=`` and the digest, URL-safe base64 without padding.
    """
    digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=")
    return f"sha256={digest.decode('ascii')}"


def wheel(target: str, out: Path, binary: Path | None = None) -> Path:
    """The SDK as a wheel for one target, carrying `wyrd` built for it.

    The entries are sorted, dated alike, and written with LF line ends, so the same build
    makes the same bytes.

    Args:
        target: The target, or ``any`` for a wheel with no binary.
        out: The directory to write into.
        binary: The `wyrd` to carry; the release build when omitted.

    Returns:
        The wheel.

    Raises:
        SystemExit: If the target is unknown, a version disagrees with the workspace's, or
            the binary is not built.
    """
    if target not in PLATFORMS:
        raise SystemExit(f"no wheel for {target}: the targets are {', '.join(PLATFORMS)}")
    meta = project()
    if meta["version"] != version():
        raise SystemExit(
            f"sdk/python/pyproject.toml is version {meta['version']}, the workspace {version()}"
        )
    said = re.search(r'^__version__ = "([^"]+)"', lf(SDK / "weft" / "__init__.py").decode(), re.M)
    if not said or said.group(1) != version():
        raise SystemExit(f"sdk/python/weft/__init__.py's __version__ is not {version()}")
    exe, system = PLATFORMS[target]
    dist = re.sub(r"[-_.]+", "_", meta["name"]).lower()
    # The package's modules, and py.typed, which says they carry their types (PEP 561).
    entries = [
        (p.relative_to(SDK).as_posix(), lf(p), 0o644)
        for p in sorted((SDK / "weft").rglob("*"))
        if p.suffix == ".py" or p.name == "py.typed"
    ]
    if exe is None:
        platform = "any"
    else:
        built = binary or ROOT / "target" / "release" / exe
        if not built.is_file():
            raise SystemExit(f"{built} is not built: cargo build --release --locked -p wyrd-cli")
        data = built.read_bytes()
        platform = windows_tag(data) if "windows" in target else manylinux_tag(data)
        entries.append((f"{dist}-{meta['version']}.data/scripts/{exe}", data, 0o755))
    tag = f"py3-none-{platform}"
    info = f"{dist}-{meta['version']}.dist-info"
    pure = "true" if exe is None else "false"
    described = f"Wheel-Version: 1.0\nGenerator: wyrd scripts/package.py\nRoot-Is-Purelib: {pure}\nTag: {tag}\n"
    entries += [
        (f"{info}/METADATA", wheel_metadata(meta, system).encode("utf-8"), 0o644),
        (f"{info}/WHEEL", described.encode("utf-8"), 0o644),
        (f"{info}/LICENSE", lf(ROOT / "LICENSE"), 0o644),
        (f"{info}/NOTICE", lf(ROOT / "NOTICE"), 0o644),
    ]
    record = "".join(f"{name},{record_hash(data)},{len(data)}\n" for name, data, _ in entries)
    entries.append((f"{info}/RECORD", (record + f"{info}/RECORD,,\n").encode("utf-8"), 0o644))
    out.mkdir(parents=True, exist_ok=True)
    path = out / f"{dist}-{meta['version']}-{tag}.whl"
    with zipfile.ZipFile(path, "w") as zipped:
        for name, data, mode in entries:
            item = zipfile.ZipInfo(name, WHEEL_DATE)
            item.create_system = 3  # Unix, so the mode below is read on every platform
            item.external_attr = (0o100000 | mode) << 16
            item.compress_type = zipfile.ZIP_DEFLATED
            zipped.writestr(item, data)
    return path


def notes(wanted: str) -> str:
    """The changelog's section for a version, which a release is published with.

    Args:
        wanted: The version, with or without a leading ``v``.

    Returns:
        The section's text, without its heading.

    Raises:
        SystemExit: If the changelog has no section for it.
    """
    wanted = wanted.removeprefix("v")
    text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    sections = re.split(r"^## ", text, flags=re.MULTILINE)
    for section in sections[1:]:
        heading = section.split("\n", 1)[0]
        if heading.split()[0] == wanted:
            return "\n".join(section.split("\n")[1:]).strip() + "\n"
    raise SystemExit(f"CHANGELOG.md has no section for {wanted}")


def main() -> None:
    """Run the command the arguments name, printing what it wrote.

    Raises:
        SystemExit: With the usage, if the arguments name no command.
    """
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
        case ["wheel", target, out]:
            path = wheel(target, Path(out))
            print(path)
            print(sha256(path))
        case ["wheel", target, out, "--binary", binary]:
            path = wheel(target, Path(out), Path(binary))
            print(path)
            print(sha256(path))
        case ["notes", wanted]:
            sys.stdout.write(notes(wanted))
        case _:
            raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
