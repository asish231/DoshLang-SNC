#!/usr/bin/env python3
"""Cross-language differential test suite: SNlang stdlib + packages vs Python 3.11 stdlib."""

import base64
import configparser
import csv
import datetime as dt
import fnmatch
import hashlib
import hmac
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib
import urllib.parse
import uuid
import zlib

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
SNC_BIN = os.path.join(REPO_ROOT, "snc")


def sn_escape(s: str) -> str:
    return (
        s.replace("\\", "\\\\")
        .replace('"', '\\"')
        .replace("\n", "\\n")
        .replace("\r", "\\r")
        .replace("\t", "\\t").replace("{", "\\{").replace("}", "\\}")
    )


def build_cases():
    """Return list of (suite, label, sn_expr_producing_str, expected_python_str)."""
    cases = []

    # 1. std.crypto vs hashlib / hmac / zlib.crc32
    crypto_inputs = [
        "",
        "a",
        "abc",
        "hello world",
        "The quick brown fox jumps over the lazy dog",
        "x" * 55,
        "x" * 56,
        "x" * 63,
        "x" * 64,
        "x" * 65,
        "x" * 119,
        "x" * 120,
        "x" * 128,
        "0123456789abcdef" * 32,
        "line1\nline2\t\"quoted\"\\slash",
    ]
    for idx, s in enumerate(crypto_inputs):
        b = s.encode("utf-8")
        esc = sn_escape(s)
        cases.append((
            "crypto.sha256",
            f"len={len(b)} #{idx}",
            f'std.crypto.sha256_hex("{esc}")',
            hashlib.sha256(b).hexdigest(),
        ))
        cases.append((
            "crypto.sha512",
            f"len={len(b)} #{idx}",
            f'std.crypto.sha512_hex("{esc}")',
            hashlib.sha512(b).hexdigest(),
        ))
        cases.append((
            "crypto.md5",
            f"len={len(b)} #{idx}",
            f'std.crypto.md5_hex("{esc}")',
            hashlib.md5(b).hexdigest(),
        ))
        cases.append((
            "crypto.crc32",
            f"len={len(b)} #{idx}",
            f'int_to_str(std.crypto.crc32("{esc}"))',
            str(zlib.crc32(b) & 0xFFFFFFFF),
        ))
    for k, m in [
        ("key", "The quick brown fox jumps over the lazy dog"),
        ("", ""),
        ("k" * 100, "long key hmac test"),
        ("secret-key-123", "payload\nwith\tcontrols"),
    ]:
        cases.append((
            "crypto.hmac_sha256",
            f"key_len={len(k)} msg_len={len(m)}",
            f'std.crypto.hmac_sha256_hex("{sn_escape(k)}", "{sn_escape(m)}")',
            hmac.new(k.encode(), m.encode(), hashlib.sha256).hexdigest(),
        ))

    # 2. std.encoding vs base64 / hex / urllib.parse
    enc_inputs = [
        "",
        "f",
        "fo",
        "foo",
        "foob",
        "fooba",
        "foobar",
        "hello world! 1234567890",
        "a+b/c=d?e&f#g%h",
        "line1\nline2\r\n\ttab",
    ]
    for s in enc_inputs:
        esc = sn_escape(s)
        b = s.encode("utf-8")
        cases.append((
            "encoding.base64",
            repr(s),
            f'std.encoding.base64_encode("{esc}")',
            base64.b64encode(b).decode("ascii"),
        ))
        cases.append((
            "encoding.base64url",
            repr(s),
            f'std.encoding.base64url_encode("{esc}")',
            base64.urlsafe_b64encode(b).decode("ascii").rstrip("="),
        ))
        cases.append((
            "encoding.hex",
            repr(s),
            f'std.encoding.hex_encode("{esc}")',
            b.hex(),
        ))
        cases.append((
            "encoding.url_encode",
            repr(s),
            f'std.encoding.url_encode("{esc}")',
            urllib.parse.quote(s, safe="-_.~"),
        ))

    # 3. packages/uuid vs Python uuid.uuid5
    ns_map = {
        "dns": (uuid.NAMESPACE_DNS, "6ba7b810-9dad-11d1-80b4-00c04fd430c8"),
        "url": (uuid.NAMESPACE_URL, "6ba7b811-9dad-11d1-80b4-00c04fd430c8"),
        "oid": (uuid.NAMESPACE_OID, "6ba7b812-9dad-11d1-80b4-00c04fd430c8"),
    }
    for ns_name, (py_ns, sn_ns) in ns_map.items():
        for name in ["", "python.org", "https://example.com/a?b=1", "a" * 100, "hello world"]:
            cases.append((
                "uuid.v5",
                f"{ns_name}:{name[:20]}",
                f'uuid.uuid.uuid_v5("{sn_ns}", "{sn_escape(name)}")',
                str(uuid.uuid5(py_ns, name)),
            ))

    # 4. packages/datetime vs Python datetime (ISO-8601, epoch, weekday, yday, tz)
    iso_inputs = [
        "1970-01-01T00:00:00Z",
        "1969-12-31T23:59:59Z",
        "1900-01-01T00:00:00Z",
        "1999-12-31T23:59:59Z",
        "2000-02-29T12:34:56Z",
        "2024-02-29T00:00:00Z",
        "2026-12-31T23:59:59Z",
        "2026-06-15T14:30:45+05:30",
        "2026-06-15T14:30:45-08:00",
        "2026-06-15T14:30:45.123456Z",
        "2026-06-15 08:05:09Z",
        "2038-01-19T03:14:07Z",
        "2100-03-01T00:00:00Z",
    ]
    for s in iso_inputs:
        py_dt = dt.datetime.fromisoformat(s.replace("Z", "+00:00"))
        py_unix = int(py_dt.timestamp())
        # Python weekday(): Mon=0..Sun=6 -> convert to Sun=0..Sat=6
        py_sun0 = (py_dt.weekday() + 1) % 7
        py_yday = py_dt.timetuple().tm_yday
        expected = f"{py_unix}|{py_sun0}|{py_yday}"
        cases.append((
            "datetime.iso",
            s,
            f'dt_probe("{sn_escape(s)}")',
            expected,
        ))

    # 5. packages/url vs Python urllib.parse (urlsplit + urljoin + parse_qsl)
    url_inputs = [
        "https://example.com/a/b?x=1&y=2#frag",
        "http://user:pass@example.com:8080/path/to/res",
        "https://[::1]:8443/api/v1?q=hello+world",
        "ftp://files.example.org/pub/readme.txt",
        "/relative/path?k=v#sec",
        "https://EXAMPLE.COM/test",
        "http://localhost:80/",
    ]
    for u in url_inputs:
        sp = urllib.parse.urlsplit(u)
        # Normalize port: -1 if omitted
        port = sp.port if sp.port is not None else -1
        host = sp.hostname or ""
        # Python urlsplit lowercases hostname; compare scheme, host (lower), port, path, query, fragment
        expected = f"{sp.scheme}|{host}|{port}|{sp.path}|{sp.query}|{sp.fragment}"
        cases.append((
            "url.parse",
            u,
            f'url_probe("{sn_escape(u)}")',
            expected,
        ))

    join_pairs = [
        ("https://example.com/a/b/c", "d"),
        ("https://example.com/a/b/c", "../d"),
        ("https://example.com/a/b/c", "../../d"),
        ("https://example.com/a/b/c", "/root/path"),
        ("https://example.com/a/b/c?x=1", "?y=2"),
        ("https://example.com/a/b/c?x=1", "#frag"),
        ("https://example.com/a/b/", "./e/../f"),
    ]
    for base, rel in join_pairs:
        cases.append((
            "url.join",
            f"{base} + {rel}",
            f'url_join_probe("{sn_escape(base)}", "{sn_escape(rel)}")',
            urllib.parse.urljoin(base, rel),
        ))

    # 6. packages/regex vs Python re (search, findall, sub, split)
    regex_tests = [
        # (pattern, text)
        ("abc", "xxabcyy"),
        ("abc", "xxabyy"),
        ("^abc", "abcdef"),
        ("^abc", "xabcdef"),
        ("def$", "abcdef"),
        ("def$", "abcdefx"),
        ("^exact$", "exact"),
        ("^exact$", "exact!"),
        ("a.c", "abc"),
        ("a.c", "a\nc"),
        ("a*b", "aaab"),
        ("a*b", "b"),
        ("a+b", "b"),
        ("a+b", "aaab"),
        ("colou?r", "color"),
        ("colou?r", "colour"),
        ("colou?r", "colouur"),
        ("[aeiou]+", "rhythm"),
        ("[aeiou]+", "beautiful"),
        ("[^0-9]+", "123abc456"),
        ("[a-z0-9_]+", "foo_bar_42!"),
        (r"\d+", "order 98765 confirmed"),
        (r"\D+", "12345"),
        (r"\w+", "---hello_123---"),
        (r"\s+", "a\t  b"),
        ("cat|dog", "I have a dog"),
        ("cat|dog", "I have a bird"),
                ("ab|a", "ab"),
        ("(ab)+", "xxabababzz"),
        ("(foo|bar)+", "foobarfoo"),
        (r"a\.b", "a.b"),
        (r"a\.b", "axb"),
        (r"^[a-zA-Z0-9._-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]+$", "user.name+1@sub.example.com"),
        (r"^[a-zA-Z0-9._-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]+$", "user.name@sub.example.com"),
        (r"\d+-\d+-\d+", "date: 2026-12-31 end"),
        ("(a|b)*c", "abbaabac"),
        ("a(b|c)*d", "ad"),
        ("a(b|c)*d", "abcbcd"),
    ]
    for pat, txt in regex_tests:
        m = re.search(pat, txt)
        py_search = f"1|{m.start()}|{m.end()}|{m.group(0)}" if m else "0|-1|-1|"
        cases.append((
            "regex.find",
            f"/{pat}/ on {txt!r}",
            f'regex_find_probe("{sn_escape(pat)}", "{sn_escape(txt)}")',
            py_search,
        ))
        py_all = ",".join(x.group(0) for x in re.finditer(pat, txt))
        cases.append((
            "regex.find_all",
            f"/{pat}/ on {txt!r}",
            f'regex_findall_probe("{sn_escape(pat)}", "{sn_escape(txt)}")',
            py_all,
        ))
        py_sub = re.sub(pat, "X", txt)
        cases.append((
            "regex.replace_all",
            f"/{pat}/ on {txt!r}",
            f'regex_sub_probe("{sn_escape(pat)}", "{sn_escape(txt)}", "X")',
            py_sub,
        ))

    # 7. std.csv vs Python csv.reader
    csv_lines = [
        "a,b,c",
        'a,"b,c",d',
        '"hello ""world""",42,',
        ',,',
        '"quoted",plain,"with spaces"',
    ]
    for line in csv_lines:
        row = next(csv.reader([line]))
        cases.append((
            "csv.parse_line",
            repr(line),
            f'csv_line_probe("{sn_escape(line)}")',
            "|".join(row),
        ))

    # 8. packages/glob vs Python fnmatch.fnmatchcase
    glob_tests = [
        ("*.sn", "main.sn"),
        ("*.sn", "main.rs"),
        ("test_?.sn", "test_1.sn"),
        ("test_?.sn", "test_12.sn"),
        ("a*b*c", "axxxbyyyc"),
        ("a*b*c", "axxxbyyy"),
        ("[abc].txt", "b.txt"),
        ("[abc].txt", "d.txt"),
        ("[!0-9].txt", "a.txt"),
        ("[!0-9].txt", "5.txt"),
        ("exact", "exact"),
        ("", ""),
    ]
    for pat, txt in glob_tests:
        cases.append((
            "glob.match",
            f"{pat!r} vs {txt!r}",
            f'bool_str(glob.glob.glob_match("{sn_escape(pat)}", "{sn_escape(txt)}"))',
            "true" if fnmatch.fnmatchcase(txt, pat) else "false",
        ))

    # 9. packages/toml vs Python tomllib
    toml_doc = """# sample config
title = "SNlang"
port = 8080
debug = true

[database]
host = "localhost"
max_conn = 32
"""
    py_toml = tomllib.loads(toml_doc)
    expected_toml = f'{py_toml["title"]}|{py_toml["port"]}|{str(py_toml["debug"]).lower()}|{py_toml["database"]["host"]}|{py_toml["database"]["max_conn"]}'
    cases.append((
        "toml.parse",
        "nested config",
        f'toml_probe("{sn_escape(toml_doc)}")',
        expected_toml,
    ))

    # 10. packages/ini vs Python configparser
    ini_doc = """; comment
[server]
host = 127.0.0.1
port = 9000

[auth]
enabled = yes
"""
    cp = configparser.ConfigParser()
    cp.read_string(ini_doc)
    expected_ini = f'{cp["server"]["host"]}|{cp["server"]["port"]}|{cp["auth"]["enabled"]}'
    cases.append((
        "ini.parse",
        "sections & keys",
        f'ini_probe("{sn_escape(ini_doc)}")',
        expected_ini,
    ))

    # 11. std.json vs Python json.loads
    json_inputs = [
        '{"a":1,"b":"hello","c":true,"d":null}',
        '{"nested":{"x":-42,"arr":[1,2,3]}}',
        '{"escaped":"line1\\nline2\\t\\"q\\"\\\\s"}',
    ]
    for j in json_inputs:
        obj = json.loads(j)
        if "a" in obj:
            exp = f'{obj["a"]}|{obj["b"]}|{str(obj["c"]).lower()}'
            cases.append(("json.parse", "flat", f'json_probe_flat("{sn_escape(j)}")', exp))
        elif "nested" in obj:
            exp = f'{obj["nested"]["x"]}'
            cases.append(("json.parse", "nested", f'json_probe_nested("{sn_escape(j)}")', exp))
        else:
            exp = obj["escaped"]
            cases.append(("json.parse", "escaped", f'json_probe_esc("{sn_escape(j)}")', exp))

    return cases


def generate_sn_source(cases):
    lines = [
        "use std.crypto",
        "use std.encoding",
        "use std.csv",
        "use std.json",
        "use uuid.uuid",
        "use datetime.datetime",
        "use url.url",
        "use regex.regex",
        "use glob.glob",
        "use toml.toml",
        "use ini.ini",
        "",
        'fn int_to_str(int x) -> str { return "{x}" }',
        "fn bool_str(bool b) -> str {",
        '    if (b) { return "true" }',
        '    return "false"',
        "}",
        "",
        "fn dt_probe(str s) -> str {",
        "    DateTime d",
        "    error err",
        "    d, err = datetime.parse_iso8601(s)",
        '    if (err != none) { return "ERR:" + err.message() }',
        '    return int_to_str(d.to_unix()) + "|" + int_to_str(d.weekday()) + "|" + int_to_str(d.day_of_year())',
        "}",
        "",
        "fn url_probe(str s) -> str {",
        "    Url u",
        "    error err",
        "    u, err = url.parse_url(s)",
        '    if (err != none) { return "ERR:" + err.message() }',
        '    return u.scheme + "|" + u.hostname() + "|" + int_to_str(u.port) + "|" + u.path + "|" + u.raw_query + "|" + u.fragment',
        "}",
        "",
        "fn url_join_probe(str base, str rel) -> str {",
        "    str out",
        "    error err",
        "    out, err = url.url_join(base, rel)",
        '    if (err != none) { return "ERR:" + err.message() }',
        "    return out",
        "}",
        "",
        "fn regex_find_probe(str pat, str txt) -> str {",
        "    Regex re",
        "    error err",
        "    re, err = regex.compile_regex(pat)",
        '    if (err != none) { return "ERR:" + err.message() }',
        "    RegexMatch m = regex.regex_find(re, txt)",
        '    if (!m.matched) { return "0|-1|-1|" }',
        '    return "1|" + int_to_str(m.start) + "|" + int_to_str(m.end) + "|" + m.text',
        "}",
        "",
        "fn regex_findall_probe(str pat, str txt) -> str {",
        "    Regex re",
        "    error err",
        "    re, err = regex.compile_regex(pat)",
        '    if (err != none) { return "ERR:" + err.message() }',
        "    list<RegexMatch> ms = regex.regex_find_all(re, txt)",
        "    ptr sb = sb_new()",
        "    int i = 0",
        "    while (i < ms.length()) {",
        '        if (i > 0) { sb_append(sb, ",") }',
        "        sb_append(sb, ms[i].text)",
        "        i = i + 1",
        "    }",
        "    return sb_to_str(sb)",
        "}",
        "",
        "fn regex_sub_probe(str pat, str txt, str rep) -> str {",
        "    Regex re",
        "    error err",
        "    re, err = regex.compile_regex(pat)",
        '    if (err != none) { return "ERR:" + err.message() }',
        "    return regex.regex_replace_all(re, txt, rep)",
        "}",
        "",
        "fn csv_line_probe(str line) -> str {",
        "    list<str> fields = std.csv.parse_line(line)",
        "    ptr sb = sb_new()",
        "    int i = 0",
        "    while (i < fields.length()) {",
        '        if (i > 0) { sb_append(sb, "|") }',
        "        sb_append(sb, fields[i])",
        "        i = i + 1",
        "    }",
        "    return sb_to_str(sb)",
        "}",
        "",
        "fn toml_probe(str src) -> str {",
        "    TomlDoc doc",
        "    error err",
        "    doc, err = toml.parse_toml(src)",
        '    if (err != none) { return "ERR:" + err.message() }',
        '    return doc.get_str("title", "") + "|" + int_to_str(doc.get_int("port", -1)) + "|" + bool_str(doc.get_bool("debug", false)) + "|" + doc.get_str("database.host", "") + "|" + int_to_str(doc.get_int("database.max_conn", -1))',
        "}",
        "",
        "fn ini_probe(str src) -> str {",
        "    IniDoc doc",
        "    error err",
        "    doc, err = ini.parse_ini(src)",
        '    if (err != none) { return "ERR:" + err.message() }',
        '    return doc.get("server", "host", "") + "|" + doc.get("server", "port", "") + "|" + doc.get("auth", "enabled", "")',
        "}",
        "",
        "fn json_probe_flat(str s) -> str {",
        "    json j",
        "    error err",
        "    j, err = std.json.parse(s)",
        '    if (err != none) { return "ERR:" + err.message() }',
        '    return int_to_str(std.json.get_int_or(j, "a", -1)) + "|" + std.json.get_str_or(j, "b", "") + "|" + bool_str(std.json.get_bool_or(j, "c", false))',
        "}",
        "",
        "fn json_probe_nested(str s) -> str {",
        "    json j",
        "    error err",
        "    j, err = std.json.parse(s)",
        '    if (err != none) { return "ERR:" + err.message() }',
        '    json n = j.get("nested")',
        '    return int_to_str(std.json.get_int_or(n, "x", 0))',
        "}",
        "",
        "fn json_probe_esc(str s) -> str {",
        "    json j",
        "    error err",
        "    j, err = std.json.parse(s)",
        '    if (err != none) { return "ERR:" + err.message() }',
        '    return std.json.get_str_or(j, "escaped", "")',
        "}",
        "",
        "fn main() {",
    ]
    for idx, (_suite, _label, expr, _exp) in enumerate(cases):
        # Emit hex-encoded UTF-8 of each result so newlines/tabs never break line framing!
        lines.append(f'    print("{idx}:" + std.encoding.hex_encode({expr}))')
    lines.append("}")
    return "\n".join(lines) + "\n"


def main():
    cases = build_cases()
    sn_src = generate_sn_source(cases)
    with tempfile.TemporaryDirectory() as td:
        sn_path = os.path.join(td, "diff_runner.sn")
        bin_path = os.path.join(td, "diff_runner")
        with open(sn_path, "w") as f:
            f.write(sn_src)
        env = os.environ.copy()
        env["PATH"] = f"{os.path.expanduser('~')}/.local/bin:/usr/local/cargo/bin:" + env.get("PATH", "")
        comp = subprocess.run([SNC_BIN, "-O", "2", sn_path, "-o", bin_path], cwd=REPO_ROOT, env=env, capture_output=True, text=True)
        if comp.returncode != 0:
            print("SNlang compile failed:\n", comp.stderr)
            sys.exit(2)
        run = subprocess.run([bin_path], cwd=REPO_ROOT, env=env, capture_output=True, text=True)
        if run.returncode != 0:
            print("SNlang run failed:\n", run.stderr)
            sys.exit(2)

    got = {}
    for line in run.stdout.splitlines():
        if ":" in line:
            k, v = line.split(":", 1)
            got[int(k)] = bytes.fromhex(v).decode("utf-8", errors="replace")

    passed = 0
    failed = 0
    by_suite = {}
    mismatches = []
    for idx, (suite, label, _expr, exp) in enumerate(cases):
        by_suite.setdefault(suite, [0, 0])
        actual = got.get(idx, "<MISSING>")
        if actual == exp:
            passed += 1
            by_suite[suite][0] += 1
        else:
            failed += 1
            by_suite[suite][1] += 1
            mismatches.append((suite, label, exp, actual))

    print(f"=== Differential Test Results: SNlang vs Python 3.11 ({passed}/{passed + failed} passed) ===")
    for suite, (p, f_cnt) in by_suite.items():
        status = "PASS" if f_cnt == 0 else "FAIL"
        print(f"  [{status}] {suite:20s}: {p}/{p + f_cnt}")

    if mismatches:
        print("\n--- Mismatches ---")
        for suite, label, exp, actual in mismatches:
            print(f"  {suite} ({label}):\n    expected (Python): {exp!r}\n    actual   (SNlang): {actual!r}")
        sys.exit(1)


if __name__ == "__main__":
    main()
