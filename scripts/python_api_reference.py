#!/usr/bin/env python3
"""Write the Python API reference, bindings/python/API.md, from the package source.

Reads docstrings and annotations statically, so the native libraries are not needed.
Needs ``pip install griffe==2.4.1``; ``--check`` fails if the file is out of date.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

import griffe

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "bindings/python/src"
OUTPUT = ROOT / "bindings/python/API.md"
MODULES = {
    "tapirscan": "Scanning, results and formats.",
    "tapirscan.write": "Barcode generation, verification and test scenes.",
    "tapirscan.write.payload": "Builders for structured QR code payloads.",
}
WIDTH = 88


def target(obj: griffe.Object | griffe.Alias) -> griffe.Object:
    """Resolve a re-exported name to its definition."""
    return obj.final_target if isinstance(obj, griffe.Alias) else obj


def docstring(obj: griffe.Object) -> list[str]:
    """Return an object's docstring as Markdown lines, if it has one."""
    return [obj.docstring.value, ""] if obj.docstring else []


def parameters(function: griffe.Function, *, skip_self: bool) -> list[str]:
    """Render parameters with `/` and `*` markers, as in source."""
    parts: list[str] = []
    kinds = griffe.ParameterKind
    marked_keyword = False
    params = list(function.parameters)
    if skip_self and params and params[0].name in {"self", "cls"}:
        params = params[1:]
    for index, param in enumerate(params):
        if param.kind is kinds.keyword_only and not marked_keyword:
            parts.append("*")
            marked_keyword = True
        if param.kind is kinds.var_positional:
            marked_keyword = True
        prefix = {kinds.var_positional: "*", kinds.var_keyword: "**"}.get(
            param.kind, ""
        )
        text = prefix + param.name
        if param.annotation is not None:
            text += f": {param.annotation}"
        if param.default is not None:
            text += (
                f" = {param.default}"
                if param.annotation is not None
                else f"={param.default}"
            )
        parts.append(text)
        following = params[index + 1] if index + 1 < len(params) else None
        if param.kind is kinds.positional_only and (
            following is None or following.kind is not kinds.positional_only
        ):
            parts.append("/")
    return parts


def signature(
    name: str, function: griffe.Function, *, prefix: str = "def ", method: bool = False
) -> str:
    """Render a signature, one parameter per line when it is long."""
    params = parameters(function, skip_self=method)
    returns = f" -> {function.returns}" if function.returns is not None else ""
    line = f"{prefix}{name}({', '.join(params)}){returns}"
    if len(line) <= WIDTH or not params:
        return line
    body = "".join(f"    {param},\n" for param in params)
    return f"{prefix}{name}(\n{body}){returns}"


def code(text: str) -> list[str]:
    """Wrap text in a fenced Python code block."""
    return ["```python", text, "```", ""]


def function_section(
    name: str, function: griffe.Function, level: str, *, method: bool = False
) -> list[str]:
    """Render a function or method with its signatures and docstring."""
    lines = [f"{level} {name}", ""]
    overloads = function.overloads or []
    short = name.rsplit(".", 1)[-1]
    if overloads:
        lines += code(
            "\n".join(signature(short, item, method=method) for item in overloads)
        )
    else:
        lines += code(signature(short, function, method=method))
    return lines + docstring(function)


def attribute_line(name: str, attribute: griffe.Attribute) -> str:
    """Render a list item for a field or property."""
    text = f"- `{name}"
    if attribute.annotation is not None:
        text += f": {attribute.annotation}"
    if attribute.value is not None and "class-attribute" in attribute.labels:
        text += f" = {attribute.value}"
    text += "`"
    if "property" in attribute.labels:
        text += " (read-only property)"
    if attribute.docstring:
        text += ": " + attribute.docstring.value.replace("\n", "\n  ")
    return text


def is_public(name: str) -> bool:
    """Whether a member name is public."""
    return not name.startswith("_")


def class_section(name: str, cls: griffe.Class) -> list[str]:
    """Render a class with its constructor, fields and public methods."""
    lines = [f"### {name}", ""]
    short = name.rsplit(".", 1)[-1]
    bases = [str(base) for base in cls.bases if str(base) not in {"object", "Generic"}]
    init = cls.members.get("__init__")
    if isinstance(init, griffe.Function) and "dataclass" not in cls.labels:
        lines += code(signature(short, init, prefix="class ", method=True))
    else:
        lines += code(f"class {short}" + (f"({', '.join(bases)})" if bases else ""))
    lines += docstring(cls)

    members = [
        (key, target(value)) for key, value in cls.members.items() if not value.is_alias
    ]
    fields = [
        (key, value)
        for key, value in members
        if isinstance(value, griffe.Attribute) and is_public(key)
    ]
    if fields:
        lines += ["Members:" if "enum" in str(bases).lower() else "Fields:", ""]
        lines += [attribute_line(key, value) for key, value in fields]
        lines.append("")
    for key, value in members:
        if isinstance(value, griffe.Function) and is_public(key):
            lines += function_section(f"{short}.{key}", value, "####", method=True)
    return lines


def alias_section(name: str, attribute: griffe.Attribute) -> list[str]:
    """Render a type alias or constant with its value."""
    value = f" = {attribute.value}" if attribute.value is not None else ""
    annotation = f": {attribute.annotation}" if attribute.annotation is not None else ""
    return [
        f"### {name}",
        "",
        *code(f"{name.rsplit('.', 1)[-1]}{annotation}{value}"),
        *docstring(attribute),
    ]


def is_exception(cls: griffe.Class) -> bool:
    """Whether a class derives from an exception, judged by its base names."""
    return any("Error" in str(base) or "Exception" in str(base) for base in cls.bases)


def module_section(package: griffe.Object, path: str, summary: str) -> list[str]:
    """Render a module's exports, grouped by kind and sorted by name."""
    module = target(
        package[path.removeprefix("tapirscan.")] if path != "tapirscan" else package
    )
    exports = sorted(
        (str(name) for name in module.exports or []),
        key=str.lower,
    )
    groups: dict[str, list[str]] = {
        "Functions": [],
        "Classes": [],
        "Exceptions": [],
        "Types and constants": [],
    }
    body: dict[str, list[str]] = {key: [] for key in groups}
    for name in exports:
        obj = target(module[name])
        qualified = f"{path}.{name}"
        if isinstance(obj, griffe.Module):
            continue
        if isinstance(obj, griffe.Function):
            group, text = "Functions", function_section(qualified, obj, "###")
        elif isinstance(obj, griffe.Class):
            group = "Exceptions" if is_exception(obj) else "Classes"
            text = class_section(qualified, obj)
        elif isinstance(obj, griffe.Attribute):
            group, text = "Types and constants", alias_section(qualified, obj)
        else:
            continue
        groups[group].append(name)
        body[group] += text
    lines: list[str] = [f"## {path}", "", summary, ""]
    for group, names in groups.items():
        if names:
            lines += [f"**{group}:** " + ", ".join(f"`{name}`" for name in names), ""]
    for text in body.values():
        lines += text
    return lines


def render() -> str:
    """Render the whole reference as Markdown."""
    package = target(
        griffe.load("tapirscan", search_paths=[SOURCE], allow_inspection=False)
    )
    lines = [
        "# Python API reference",
        "",
        "Every public name of the `tapirscan` package, generated from its docstrings",
        "and type annotations by `scripts/python_api_reference.py`. The",
        "[Python guide](README.md) explains how to use them.",
        "",
    ]
    for path, summary in MODULES.items():
        lines += module_section(package, path, summary)
    while lines[-1] == "":
        lines.pop()
    # Docstrings use reST ``literals``; Markdown needs single backticks.
    return re.sub(r"``([^`\n]+)``", r"`\1`", "\n".join(lines) + "\n")


def main() -> int:
    """Write API.md, or with --check report whether it is current."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check", action="store_true", help="fail if API.md is out of date"
    )
    args = parser.parse_args()
    text = render()
    current = OUTPUT.read_text(encoding="utf-8") if OUTPUT.exists() else None
    if args.check:
        if current != text:
            print(
                f"{OUTPUT.relative_to(ROOT)} is out of date: "
                "run scripts/python_api_reference.py",
                file=sys.stderr,
            )
            return 1
        return 0
    OUTPUT.write_text(text, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
