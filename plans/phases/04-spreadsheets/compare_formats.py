"""P4-01 research only. Compare equivalent text layouts for synthetic cells."""
import csv
import json
from io import StringIO
from pathlib import Path

import tiktoken
import yaml


ENC = tiktoken.get_encoding("o200k_base")
BUDGET = Path(__file__).with_name("fixtures") / "budget.sheet.json"


def literal(value):
    return json.dumps(value, ensure_ascii=False)


def sparse(cells, compact=False):
    lines = []
    for key, value in cells.items():
        if compact:
            field = json.dumps(value, ensure_ascii=False, separators=(",", ":"))
            lines.append(f'"{key}":{field}')
            continue
        field = literal(value)
        if isinstance(value, dict):
            field = '{ "formula": ' + literal(value["formula"]) + ' }'
        lines.append(f'    "{key}": {field}')
    if compact:
        return '{"version":1,"cells":{\n' + ",\n".join(lines) + '\n}}\n'
    return '{\n  "version": 1,\n  "cells": {\n' + ",\n".join(lines) + '\n  }\n}\n'


def rows_of(cells):
    rows = {}
    for address, value in cells.items():
        column = address.rstrip("0123456789")
        row = address[len(column):]
        rows.setdefault(row, {})[column] = value
    return rows


def column_name(n):
    name = ""
    while n:
        n, digit = divmod(n - 1, 26)
        name = chr(65 + digit) + name
    return name


def column_index(name):
    n = 0
    for ch in name:
        n = n * 26 + ord(ch) - ord("A") + 1
    return n


def typed_csv(rows):
    # A single rectangular CSV region. An empty field is blank, s: is empty text.
    manifest = 'version: 1\ndata: values.csv\nencoding: tagged-v1\n'
    buf = StringIO(newline="")
    writer = csv.writer(buf, lineterminator="\n")
    width = max(column_index(c) for row in rows.values() for c in row)
    for r in range(1, max(map(int, rows)) + 1):
        row = rows.get(str(r), {})
        fields = []
        for n in range(1, width + 1):
            v = row.get(column_name(n))
            if isinstance(v, str):
                v = "s:" + v
            elif isinstance(v, dict):
                v = "f:" + v["formula"]
            fields.append(v)
        writer.writerow(fields)
    data = buf.getvalue()
    assert yaml.safe_load(manifest)["encoding"] == "tagged-v1"
    result = {}
    for r, row in enumerate(csv.reader(StringIO(data, newline="")), 1):
        for n, field in enumerate(row, 1):
            if field:
                result[column_name(n) + str(r)] = (
                    field[2:] if field.startswith("s:") else
                    {"formula": field[2:]} if field.startswith("f:") else json.loads(field)
                )
    return (manifest, data), result


def layouts(cells):
    source = sparse(cells)
    yield "JSON cells", (source,), json.loads(source)["cells"]
    source = sparse(cells, compact=True)
    yield "JSON compact", (source,), json.loads(source)["cells"]
    source = "version: 1\ncells:\n" + "".join(f"  {k}: {literal(v)}\n" for k, v in cells.items())
    yield "YAML cells", (source,), yaml.load(source, Loader=yaml.CSafeLoader)["cells"]
    rows = rows_of(cells)
    for kind in ("objects", "arrays"):
        parts = []
        for r, row in rows.items():
            if kind == "arrays":
                width = max(map(column_index, row))
                row = [row.get(column_name(i)) for i in range(1, width + 1)]
            parts.append(f'    "{r}": {literal(row)}')
        source = '{\n  "version": 1,\n  "rows": {\n' + ",\n".join(parts) + '\n  }\n}\n'
        decoded = {}
        for r, row in json.loads(source)["rows"].items():
            if kind == "arrays":
                row = {column_name(i): v for i, v in enumerate(row, 1) if v is not None}
            decoded.update({c + r: v for c, v in row.items()})
        yield "JSON row " + kind, (source,), decoded
    if "XFD1000000" not in cells:
        yield "YAML + CSV", *typed_csv(rows)


def compare(label, cells, key, new):
    edited = {**cells, key: new}
    before = layouts(cells)
    after = layouts(edited)
    for (name, files, decoded), (name2, changed, decoded2) in zip(before, after, strict=True):
        assert name == name2 and decoded == cells and decoded2 == edited
        if label == "budget" and name == "JSON cells":
            assert files[0] == BUDGET.read_text()
        lines = [(a, b) for f, g in zip(files, changed, strict=True)
                 for a, b in zip(f.splitlines(), g.splitlines(), strict=True) if a != b]
        assert len(lines) == 1
        size = sum(len(f.encode()) for f in files)
        tokens = sum(len(ENC.encode_ordinary(f)) for f in files)
        print(f"{label:8} {name:18} {size:9} bytes {tokens:9} tokens {len(lines[0][0].encode()):4} B/old line")


if __name__ == "__main__":
    budget = json.loads(BUDGET.read_text())["cells"]
    compare("budget", budget, "B2", 3)
    dense = {c + str(i + 1): v for i in range(10_000)
             for c, v in zip("ABC", [i, f"item-{i}", i * 11])}
    compare("dense", dense, "C5000", 12)
    compare("far", {**budget, "XFD1000000": 42}, "B2", 3)
    compare("types", {"A1": "002", "B1": "=A1", "C1": "", "A2": -1.5,
                      "C2": {"formula": "=A2*2"}, "A3": 'É, "x"\nline'}, "A2", 4)
