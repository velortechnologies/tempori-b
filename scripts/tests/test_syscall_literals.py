"""No SVC selector is a bare number in the kernel, the SDKs or EL0 binaries.

Every selector is a named entry in abi/syscalls.rs. This test scans the sources
and reports each literal as path:line. It also keeps a self-test, so the
scanner cannot go silently blind.
"""

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCAN_DIRS = [
    ("kernel/src", ("*.rs", "*.s")),
    ("userspace", ("*.rs",)),
    ("tempori-bare-sdk", ("*.rs",)),
    ("tempori-usb", ("*.rs",)),
]

# (file, function, selector expressions). Inside these functions an integer
# literal arm or comparison against the selector is a failure.
DISPATCHERS = [
    ("kernel/src/primary.rs", "mail_call", ["regs[8]"]),
    ("kernel/src/primary.rs", "job_call", ["regs[8]", "op"]),
    ("kernel/src/primary.rs", "cap_call", ["op"]),
    ("kernel/src/primary/interrupts.rs", "sync_dispatch_rust", ["(*frame).gpr[8]"]),
    ("kernel/src/primary/process.rs", "invoke", ["op"]),
    ("kernel/src/primary/process.rs", "cap", ["op"]),
    ("kernel/src/primary/dynamic.rs", "invoke", ["op"]),
    ("kernel/src/primary/dynamic.rs", "syscall", ["regs[8]"]),
    ("kernel/src/primary/dynamic/shm.rs", "call", ["op"]),
    ("kernel/src/primary/dynamic/usb.rs", "call", ["op"]),
    ("kernel/src/primary/dynamic/virtio.rs", "call", ["op"]),
    ("kernel/src/primary/dynamic/bpoll.rs", "call", ["op"]),
    ("kernel/src/primary/dynamic/threads.rs", "manage", ["op"]),
    ("kernel/src/primary/dynamic/inspect.rs", "call", ["op"]),
    ("kernel/src/primary/dynamic/inspect.rs", "query", ["op"]),
    ("kernel/src/primary/dynamic/console.rs", "service", ["op"]),
    ("kernel/src/primary/dynamic/driver.rs", "call", ["op"]),
    ("kernel/src/primary/dynamic/bare_client.rs", "call", ["op"]),
    ("kernel/src/primary/dynamic/header.rs", "call", ["op"]),
    ("kernel/src/el0.rs", "dispatch_init", ["regs[8]"]),
    ("kernel/src/el0.rs", "fs_call", ["regs[8]"]),
    ("kernel/src/el0.rs", "heap_call", ["op"]),
    ("kernel/src/el0/server.rs", "rpc", ["r[8]"]),
]

NUM = r"(?:0[xX][0-9a-fA-F_]+|\d[\d_]*)"
RAW_RULES = [
    (re.compile(r'in\("x8"\)\s*' + NUM), 'literal in("x8") operand'),
    (re.compile(r"\b(?:mov|movz|cmp)\s+[wx]8\s*,\s*#\s*" + NUM), "literal x8 in assembly"),
    (re.compile(r"\b(?:regs|gpr|r)\[8\]\s*(?:==|!=)\s*" + NUM), "literal compared with the x8 slot"),
]


def blank(text, strings=True):
    """Blank out comments and, by default, string literals. Keep length and line breaks."""
    out = []
    i, n = 0, len(text)

    def fill(chunk):
        return "".join(c if c == "\n" else " " for c in chunk)

    while i < n:
        two = text[i : i + 2]
        if two == "//":
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(fill(text[i:j]))
            i = j
        elif two == "/*":
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            out.append(fill(text[i:j]))
            i = j
        elif text[i] == '"' and not strings:
            out.append('"')
            i += 1
        elif text[i] == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            out.append('"' + fill(text[i + 1 : j]) + '"')
            i = j + 1
        else:
            m = re.compile(r"'(?:\\.[^']*|[^\\'])'").match(text, i)
            if m:
                out.append(fill(m.group()))
                i = m.end()
            else:
                out.append(text[i])
                i += 1
    return "".join(out)


def match_close(text, open_at):
    pairs = {"(": ")", "[": "]", "{": "}"}
    depth = 0
    for j in range(open_at, len(text)):
        c = text[j]
        if c in pairs:
            depth += 1
        elif c in pairs.values():
            depth -= 1
            if depth == 0:
                return j
    return len(text) - 1


def line_of(text, pos):
    return text.count("\n", 0, pos) + 1


def function_body(clean, name):
    """Yield (start, end) of every body of `fn name`."""
    for m in re.finditer(r"\bfn\s+" + re.escape(name) + r"\b", clean):
        depth = 0
        for k in range(m.end(), len(clean)):
            c = clean[k]
            if c in "([":
                depth += 1
            elif c in ")]":
                depth -= 1
            elif depth == 0 and c == "{":
                yield k, match_close(clean, k)
                break
            elif depth == 0 and c == ";":
                break


def arm_patterns(clean, block_open, block_close):
    """Yield (pos, pattern) for each arm of the match block."""
    i = block_open + 1
    while i < block_close:
        start = i
        depth = 0
        while i < block_close:
            c = clean[i]
            if c in "([{":
                depth += 1
            elif c in ")]}":
                depth -= 1
            elif depth == 0 and clean.startswith("=>", i):
                break
            i += 1
        if i >= block_close:
            return
        yield start, clean[start:i]
        i += 2
        while i < block_close and clean[i].isspace():
            i += 1
        if i < block_close and clean[i] == "{":
            i = match_close(clean, i) + 1
            while i < block_close and clean[i].isspace():
                i += 1
            if i < block_close and clean[i] == ",":
                i += 1
        else:
            depth = 0
            while i < block_close:
                c = clean[i]
                if c in "([{":
                    depth += 1
                elif c in ")]}":
                    depth -= 1
                elif c == "," and depth == 0:
                    i += 1
                    break
                i += 1


def strip_guard(pattern):
    depth = 0
    for k, c in enumerate(pattern):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif depth == 0 and re.match(r"\bif\b", pattern[k:]) and (k == 0 or not pattern[k - 1].isalnum()):
            return pattern[:k]
    return pattern


def scan_dispatcher(path, text, fn, selectors):
    clean = blank(text)
    found = []
    for lo, hi in function_body(clean, fn):
        body = clean[lo : hi + 1]
        for sel in selectors:
            s = re.escape(sel)
            lead = r"\b" if sel[0].isalnum() else ""
            cmp_rules = [
                re.compile(lead + s + r"\s*(?:==|!=|<=|>=|<|>)\s*" + NUM),
                re.compile(r"(?<![\w.])" + NUM + r"\s*(?:==|!=)\s*" + s),
            ]
            for rule in cmp_rules:
                for m in rule.finditer(body):
                    found.append((line_of(clean, lo + m.start()), f"{fn}: literal compared with {sel}"))
            for m in re.finditer(r"matches!\s*\(", body):
                inner = body[m.end() : match_close(body, m.end() - 1)]
                head, _, tail = inner.partition(",")
                if re.fullmatch(r"\s*" + s + r"\s*", head) and re.search(r"(?<![\w.:])" + NUM, tail):
                    found.append((line_of(clean, lo + m.start()), f"{fn}: literal in matches! on {sel}"))
            for m in re.finditer(r"\bmatch\b([^{;]*)\{", body):
                if not re.search(lead + s, m.group(1)):
                    continue
                open_at = m.end() - 1
                for pos, pat in arm_patterns(body, open_at, match_close(body, open_at)):
                    if re.search(r"(?<![\w.:])" + NUM, strip_guard(pat)):
                        found.append((line_of(clean, lo + pos + len(pat) - len(pat.lstrip())), f"{fn}: literal arm on {sel}"))
    return sorted(set(found))


def scan_text(path, text, dispatchers=()):
    found = []
    nocomment = blank(text, strings=False)
    for rule, why in RAW_RULES:
        for m in rule.finditer(nocomment):
            found.append((line_of(text, m.start()), why))
    for dpath, fn, selectors in dispatchers:
        if dpath == path:
            found += scan_dispatcher(path, text, fn, selectors)
    return [f"{path}:{line}: {why}" for line, why in sorted(set(found))]


def scan_repo():
    problems = []
    for base, patterns in SCAN_DIRS:
        for pattern in patterns:
            for file in sorted((ROOT / base).rglob(pattern)):
                rel = file.relative_to(ROOT).as_posix()
                problems += scan_text(rel, file.read_text(), DISPATCHERS)
    return problems


FIXTURE = '''
fn job(regs: &mut [u64; 20], op: u64) -> u64 {
    if regs[8] == 5 { return 1; }
    let sending = op == 12;
    let w = matches!(op, 18..=20 | 22);
    match regs[8] {
        6 => 0,
        sysno::WRITE => 1,
        40..=44 if regs[0] == 40 => 2,
        _ => 3,
    }
}
fn asm_users() {
    unsafe {
        asm!("svc #26", in("x8") 61u64);
        asm!("mov x8, #7", "cmp w8,#0x10");
    }
}
'''
CLEAN = '''
fn job(regs: &mut [u64; 20], op: u64) -> u64 {
    // regs[8] == 5 is only a comment
    let n = regs[0] == 5;
    match regs[8] {
        sysno::WRITE | sysno::EXIT => 0,
        sysno::FD_CREATE..=sysno::FILE_READ => 1,
        _ => 3,
    }
}
fn asm_users() {
    unsafe { asm!("svc #26", in("x8") sysno::Selector::WRITE as u64); }
}
'''
FIXTURE_DISPATCH = [("fixture.rs", "job", ["regs[8]", "op"])]


class ScannerSelfTest(unittest.TestCase):
    def test_fixture_is_flagged(self):
        found = scan_text("fixture.rs", FIXTURE, FIXTURE_DISPATCH)
        lines = {int(f.split(":")[1]) for f in found}
        # regs[8] == 5, op == 12, matches!, arm 6, arm 40..=44, in("x8"), mov x8, cmp w8
        self.assertEqual(lines, {3, 4, 5, 7, 9, 15, 16}, found)

    def test_clean_fixture_passes(self):
        self.assertEqual(scan_text("fixture.rs", CLEAN, FIXTURE_DISPATCH), [])

    def test_dispatchers_exist(self):
        for path, fn, _ in DISPATCHERS:
            clean = blank((ROOT / path).read_text())
            self.assertTrue(list(function_body(clean, fn)), f"{path}: fn {fn} not found")


class SyscallLiteralTest(unittest.TestCase):
    def test_no_literal_selectors(self):
        problems = scan_repo()
        self.assertEqual(problems, [], f"{len(problems)} literal selectors:\n" + "\n".join(problems))


if __name__ == "__main__":
    unittest.main()
