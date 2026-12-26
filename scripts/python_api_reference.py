#!/usr/bin/env python3
"""Write the Python API reference from the docstrings and annotations of the package.

It reads the source only, so the native libraries are not needed. Every name that the
package exports must stand in PAGES, which gives the order. Needs
``pip install griffe==2.4.1``; ``--check`` fails if the files are out of date.
"""

from __future__ import annotations

import argparse
import re
import sys
import textwrap
from dataclasses import dataclass, field
from pathlib import Path

import griffe

ROOT = Path(__file__).resolve().parent.parent
FOLDER = ROOT / "bindings/python"
WIDTH = 88
# The files, with the modules that they describe and the topics of each module.
PAGES: dict[str, tuple[str, dict[str, dict[str, str]]]] = {
    "API.md": (
        """# Python API reference

```python
import tapirscan

for barcode in tapirscan.scan("label.jpg"):
    print(barcode.format, barcode.text)
```

The [Python guide](README.md) explains installation, images and speed with examples.
Generating barcodes has [its own reference](API_WRITE.md).
""",
        {
            "tapirscan": {
                "Scanning": "scan scan_many Scanner scan_first",
                "Results": "ScanResult Barcode Rect Point ImageSize StructuredAppend "
                "Composite",
                "Structured content": "Content parse_content ContentKind",
                "Formats": "BarcodeFormat FORMAT_GROUPS FormatSelection FormatName "
                "FormatGroup",
                "Images and options": "ImageInput PixelImage ColorOrder Mode "
                "EanAddOnPolicy",
                "Places that were not read": "InspectionResult UndecodedRegion",
                "Errors and version": "ImageError ScannerError __version__",
            }
        },
    ),
    "API_WRITE.md": (
        """# Python API reference: generating barcodes

```python
from tapirscan import write

write.image("EAN13", "400638133393", module_size=3).save("label.png")
page = write.svg("QRCode", "https://example.com")
```

`tapirscan.write` needs nothing but the installed package. The guide
[Generating barcodes](../../docs/GENERATING_BARCODES.md) shows every option with
examples; reading barcodes has [its own reference](API.md).
""",
        {
            "tapirscan.write": {
                "Barcodes": "image svg encode verify WrittenImage EncodedSymbol",
                "Options": "RenderOptions SymbolOptions Padding QuietZone Logo Variant "
                "ModuleShape EyeShape",
                "Formats": "WRITE_FORMATS WriteFormat Payload",
                "Checks and errors": "VerifyResult VerifyContrast VerifyFailure "
                "WriteError WriteErrorCode",
            },
            "tapirscan.write.scenes": {
                "Test scenes": "scene random_scene Code RandomCode Scene CodeTruth "
                "RandomScene",
                "Distortions": "SceneEffects Glare Specular RandomSpecular Occluder "
                "OccluderKind DamageKind Bottle Draw",
                "Backgrounds": "SceneBackground SolidBackground GradientBackground "
                "TextureBackground ClutterBackground ImageBackground "
                "TransparentBackground",
            },
            "tapirscan.write.payload": {
                "Texts for QR codes": "url wifi vcard mecard mailto matmsg tel sms geo "
                "event epc swiss_qr upn_qr",
                "Parts of contacts and bills": "Typed PhoneType EmailType AddressType "
                "PostalAddress SwissParty",
            },
        },
    ),
}
# Classes that a caller creates; the others only come out of a function.
CREATED = {"PixelImage", "Logo", "Code", "RandomCode"}


@dataclass
class Entry:
    """One section: its heading, text and the names that only mean something there."""

    module: str
    name: str
    level: str
    text: str = ""
    lines: list[str] = field(default_factory=list)
    own: set[str] = field(default_factory=set)
    anchor: str = ""


def target(obj: griffe.Object | griffe.Alias) -> griffe.Object:
    """Resolve a re-exported name to its definition."""
    return obj.final_target if isinstance(obj, griffe.Alias) else obj


def quoted(value: object) -> str:
    """Write a value with the double quotes that the source has."""
    text = str(value).replace("_Image", "ImageInput")  # The bound of the type variable.
    return text if '"' in text else text.replace("'", '"')


def types(annotation: object) -> str:
    """Render an annotation as `A` or `B`, with one code span for each alternative."""
    text = re.sub(r"^NotRequired\[(.*)\]$", r"\1", quoted(annotation))
    parts = [""]
    depth = 0
    for char in text:
        depth += (char in "[(") - (char in "])")
        if char == "|" and not depth:
            parts.append("")
        else:
            parts[-1] += char
    spans = [f"`{part.strip()}`" for part in parts]
    return " or ".join(filter(None, [", ".join(spans[:-1]), spans[-1]]))


def code(text: str) -> list[str]:
    """Wrap text in a fenced Python code block."""
    return ["```python", text, "```", ""]


def signature(name: str, function: griffe.Function, *, typed: bool) -> str:
    """Render a call as in the source, one parameter per line when it is long."""
    kinds = griffe.ParameterKind
    params = []
    keyword = False
    for param in function.parameters:
        if param.name in {"self", "cls"}:
            continue
        if param.kind is kinds.var_keyword:
            params.append(f"**{param.name}")
            continue
        if param.kind is kinds.keyword_only and not keyword:
            keyword = True
            params.append("*")
        text = param.name + (f": {quoted(param.annotation)}" if typed else "")
        if param.default is not None:
            text += f"{' = ' if typed else '='}{quoted(param.default)}"
        params.append(text)
    returns = quoted(function.returns)
    end = "" if returns == "None" else f" -> {returns}"
    line = f"{name}({', '.join(params)}){end}"
    if len(line) <= WIDTH:
        return line
    if not typed:  # Fill the lines, because the names alone are short.
        lines = textwrap.fill(", ".join(params), WIDTH - 4, break_on_hyphens=False)
        return f"{name}(\n{textwrap.indent(lines, '    ')}\n){end}"
    return f"{name}(\n" + "".join(f"    {param},\n" for param in params) + f"){end}"


def documented(obj: griffe.Object) -> dict[str, str]:
    """Split a docstring into its text and its sections."""
    value = obj.docstring.value if obj.docstring else ""
    value = re.sub(r"``([^`\n]+)``", r"`\1`", value)
    parts = re.split(r"^(Args|Returns|Raises|Example):\n", value, flags=re.MULTILINE)
    titles = ["", *parts[1::2]]
    return {
        title: textwrap.dedent(text).strip()
        for title, text in zip(titles, parts[::2], strict=True)
    }


def item(name: str, annotation: object, text: str, default: object = None) -> str:
    """Render a list item for a parameter or field."""
    details = types(annotation) if annotation is not None else ""
    if str(annotation).startswith("NotRequired"):
        details += ", optional"
    if default is not None and not re.match(r"None|field\(", str(default)):
        details += f", default `{quoted(default)}`"
    head = f"- `{name}`" + (f" ({details})" if details else "")
    return f"{head}: {textwrap.indent(text, '  ').strip()}" if text else head


def described(text: str) -> dict[str, str]:
    """Split the lines `name: description` of a docstring section."""
    parts = re.split(r"^(\w+): ", text, flags=re.MULTILINE)
    return {
        name: re.sub(r"\n +", "\n", value).strip()
        for name, value in zip(parts[1::2], parts[2::2], strict=True)
    }


def call(entry: Entry, function: griffe.Function, doc: dict[str, str]) -> None:
    """Add the signature, text, parameters, result and errors of a function."""
    params = {
        param.name: param
        for param in function.parameters
        if param.name not in {"self", "cls"}
    }
    entry.own |= set(params)
    arguments = described(doc.get("Args", ""))
    if unknown := arguments.keys() - params.keys():
        sys.exit(f"{entry.name}: no parameters {unknown}")
    prefix = f"{entry.module}." if entry.level == "###" else ""
    # The list of parameters has the types, if there is one.
    entry.lines += code(
        signature(
            prefix + entry.name, function, typed=arguments.keys() != params.keys()
        )
    )
    entry.lines += [doc[""], ""]
    if options := [
        re.sub(r"Unpack\[(.*)\]", r"\1", str(param.annotation))
        for param in params.values()
        if param.kind is griffe.ParameterKind.var_keyword
    ]:
        entry.lines += [f"`**options` are those of `{options[0]}`.", ""]
    if arguments:
        items = [
            item(name, params[name].annotation, arguments[name]) for name in arguments
        ]
        entry.lines += ["**Parameters**", "", *items, ""]
    returns = types(function.returns)
    if "Returns" in doc:
        entry.lines += [f"**Returns** {returns}: {doc['Returns']}", ""]
    elif re.search(r"\b(?!Any\b|None\b)[A-Z]", returns):  # Not a built-in type.
        entry.lines += [f"**Returns** {returns}", ""]
    if "Raises" in doc:
        errors = described(doc["Raises"]).items()
        entry.lines += ["**Raises**", ""]
        entry.lines += [item(name, None, text) for name, text in errors] + [""]
    if "Example" in doc:
        entry.lines += code(doc["Example"])


def format_table(cls: griffe.Class, groups: griffe.Object) -> list[str]:
    """Render the formats with the groups that contain them."""
    values = str(getattr(groups, "value", ""))
    members = dict(re.findall(r"'(\w+)': \((.*?)\)", values))
    rows = [("Member", "Name", "Groups"), ("", "", "")]
    for name, member in cls.members.items():
        if isinstance(member, griffe.Attribute) and not name.startswith("_"):
            inside = [
                f"`{group}`"
                for group, formats in members.items()
                if re.search(rf"\.{name}\b", formats)
            ]
            value = f"`{quoted(member.value)}`"
            rows.append((f"`{name}`", value, ", ".join(inside) or "only by name"))
    widths = [max(len(row[column]) for row in rows) for column in range(3)]
    lines = [
        "| "
        + " | ".join(cell.ljust(width) for cell, width in zip(row, widths, strict=True))
        + " |"
        for row in rows
    ]
    lines[1] = "| " + " | ".join("-" * width for width in widths) + " |"
    return [*lines, ""]


def class_entries(
    entry: Entry, cls: griffe.Class, module: griffe.Object
) -> list[Entry]:
    """Describe a class, its fields and its methods."""
    doc = documented(cls)
    init = cls.members.get("__init__")
    fields = {
        name: member
        for name, member in cls.members.items()
        if isinstance(member, griffe.Attribute) and not name.startswith("_")
    }
    entry.own |= set(fields)
    bases = ", ".join(str(base) for base in cls.bases)
    if (
        isinstance(init, griffe.Function)
        and "dataclass" not in cls.labels
        and not bases.endswith("Error")
    ):
        call(entry, init, doc)
    else:
        line = f"class {entry.module}.{entry.name}" + (f"({bases})" if bases else "")
        entry.lines += [f"`{line}`", "", doc[""], ""]
        if "Example" in doc:
            entry.lines += code(doc["Example"])
    if any("Enum" in str(base) for base in cls.bases):
        entry.lines += format_table(cls, target(module["FORMAT_GROUPS"]))
    elif fields:
        entry.lines += ["**Fields**", ""]
        for name, attribute in fields.items():
            default = attribute.value if entry.name in CREATED else None
            text = documented(attribute)[""]
            entry.lines.append(item(name, attribute.annotation, text, default))
        entry.lines.append("")
    entries = [entry]
    for name, member in cls.members.items():
        if isinstance(member, griffe.Function) and not name.startswith("_"):
            method = Entry(entry.module, f"{entry.name}.{name}", "####")
            call(method, member, documented(member))
            entries.append(method)
    return entries


def alias_lines(attribute: griffe.Attribute, exports: set[str]) -> list[str]:
    """Describe a type alias or a constant."""
    lines = [documented(attribute)[""], ""]
    value = quoted(attribute.value)
    annotation = str(attribute.annotation)
    if value.startswith("Literal["):
        names = value.removeprefix("Literal[").removesuffix("]").split(", ")
        text = "One of " + ", ".join(f"`{name}`" for name in names) + "."
        if attribute.name == "FormatName":
            text = "The names are in the table of `BarcodeFormat`."
        lines += [textwrap.fill(text, WIDTH, break_on_hyphens=False), ""]
    elif value.startswith('"'):
        lines = [f"`{attribute.name}: str`", "", *lines]
    elif value.startswith("TypedDict("):
        lines += code(f"{attribute.name} = {value}")
    elif annotation not in {"None", "TypeAlias"}:
        lines = [f"`{attribute.name}: {annotation}`", "", *lines]
    elif set(re.findall(r"\b[A-Z]\w+", value)) <= {*exports, "Iterable", "Literal"}:
        lines += [f"Type: {types(attribute.value)}.", ""]
    return lines


def module_entries(module: griffe.Object, path: str, name: str) -> list[Entry]:
    """Describe one exported name."""
    obj = target(module[name])
    entry = Entry(path, name, "###", documented(obj)[""])
    if isinstance(obj, griffe.Class):
        return class_entries(entry, obj, module)
    if isinstance(obj, griffe.Function):
        call(entry, obj, documented(obj))
    elif isinstance(obj, griffe.Attribute):
        entry.lines += alias_lines(obj, {str(name) for name in module.exports or ()})
    return [entry]


def linked(entry: Entry, links: dict[str, str]) -> str:
    """Link the names in the text of an entry to their sections."""
    owner = entry.name.split(".")[0]

    def link(match: re.Match[str]) -> str:
        span = match[1]
        names = re.findall(r"[A-Za-z_][\w.]*", span)
        for name in names if match.start() and "[" in span else names[:1]:
            if name in entry.own:
                continue
            short = re.sub(r"^tapirscan\.(write\.)?(payload\.)?", "", name)
            candidates = [f"{owner}.{name}", short, short.split(".")[0]]
            found = next((key for key in candidates if key in links), None)
            simple = re.fullmatch(r"[A-Za-z_][\w.]*(\(\))?|\w+\[.*\]", span)
            if found and found not in {entry.name, owner} and simple:
                return f"[`{span}`]({links[found]})"
        return match[0]

    parts = re.split(r"(?ms)(^```.*?^```$)", "\n".join(entry.lines))
    parts[::2] = [re.sub(r"(?<!\[)`([^`\n]+)`", link, part) for part in parts[::2]]
    return "\n".join(parts)


def summary(entry: Entry) -> str:
    """Render the line of an entry in the contents, with its first sentence."""
    first = " ".join(re.split(r"(?<=[.:])\s", entry.text, maxsplit=1)[0].split())
    line = f"- [`{entry.name}`]({entry.anchor})"
    return f"{line}: {first.rstrip(':')}" if first else line


def topics(package: griffe.Object, file: str) -> dict[str, list[Entry]]:
    """Describe the exports for one file, in the order of PAGES."""
    entries: dict[str, list[Entry]] = {}
    for path, names in PAGES[file][1].items():
        module = target(package[path.partition(".")[2]] if "." in path else package)
        listed = [name for topic in names.values() for name in topic.split()]
        exports = [
            str(name)
            for name in module.exports or ()
            if not isinstance(target(module[str(name)]), griffe.Module)
        ]
        if sorted(listed) != sorted(exports):
            sys.exit(f"PAGES and {path} differ: {set(listed) ^ set(exports)}")
        for topic, members in names.items():
            entries[topic] = [
                entry
                for name in members.split()
                for entry in module_entries(module, path, name)
            ]
    # GitHub and the website number equal anchors, such as those of scene and Scene.
    used: dict[str, int] = {}
    for topic, part in entries.items():
        used[slug(topic)] = 1
        for entry in part:
            name = slug(entry.name)
            count = used.get(name, 0)
            used[name] = count + 1
            entry.anchor = f"#{name}-{count}" if count else f"#{name}"
    return entries


def slug(heading: str) -> str:
    """Return the anchor of a heading, as GitHub makes it."""
    return heading.lower().replace(".", "").replace(" ", "-")


def render() -> dict[str, str]:
    """Render every page."""
    package = target(
        griffe.load("tapirscan", search_paths=[FOLDER / "src"], allow_inspection=False)
    )
    pages = {file: topics(package, file) for file in PAGES}
    links = {
        file: {entry.name: entry.anchor for part in page.values() for entry in part}
        for file, page in pages.items()
    }
    texts = {}
    for file, page in pages.items():
        known = {
            name: other + anchor
            for other, anchors in links.items()
            for name, anchor in anchors.items()
        } | links[file]
        lines = [PAGES[file][0]]
        for topic, entries in page.items():
            lines += [f"**[{topic}](#{slug(topic)})**", ""]
            lines += [summary(entry) for entry in entries if entry.level == "###"]
            lines.append("")
        for topic, entries in page.items():
            lines += [f"## {topic}", ""]
            for entry in entries:
                name = entry.name.replace("__", r"\_\_")
                lines += [f"{entry.level} {name}", "", linked(entry, known), ""]
        texts[file] = re.sub(r"\n{3,}", "\n\n", "\n".join(lines)).rstrip() + "\n"
    return texts


def main() -> int:
    """Write the pages, or with --check report whether they are current."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check", action="store_true", help="fail if a page is out of date"
    )
    check = parser.parse_args().check
    outdated = 0
    for name, text in render().items():
        path = FOLDER / name
        if not check:
            path.write_text(text, encoding="utf-8")
        elif not path.exists() or path.read_text(encoding="utf-8") != text:
            outdated = 1
            print(
                f"{path.relative_to(ROOT)} is out of date: "
                "run scripts/python_api_reference.py",
                file=sys.stderr,
            )
    return outdated


if __name__ == "__main__":
    sys.exit(main())
