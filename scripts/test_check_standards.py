#!/usr/bin/env python3
"""Tests of check_standards.py. Run with: python3 scripts/test_check_standards.py"""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True  # no __pycache__ in the repository
import check_standards


class Approvals(unittest.TestCase):
    def problems(self, files):
        """The problems of a project where only the crate `good` is approved."""
        with tempfile.TemporaryDirectory() as folder:
            project = Path(folder).resolve()
            subprocess.run(["git", "init", "-q", str(project)], check=True)
            files = {
                "Cargo.toml": "",
                "standards.toml": '[dependencies]\napproved = ["good"]\n',
                **files,
            }
            for name, text in files.items():
                path = project / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
            return check_standards.approvals(project)

    def test_accepted(self):
        self.assertEqual(self.problems({
            "Cargo.toml": '[dependencies]\ngood = "1"\nother = { path = "other" }\n',
            "other/Cargo.toml": '[dependencies]\nalias = { package = "good", version = "1" }\n',
            "src/lib.rs": """#![forbid(unsafe_code)]
// unsafe {}
/* outer /* inner */ unsafe {} */
fn text<'a>(_: &'a str) -> &'a str { "unsafe {}" }
const RAW: &str = r#"" unsafe {}"#;
""",
        }), [])

    def test_unapproved_dependencies(self):
        for name, text in [
            ("Cargo.toml", '[dependencies]\nbad = "1"'),
            ("Cargo.toml", '[dependencies]\ngood = { package = "bad", version = "1" }'),
            ("Cargo.toml", '[dev_dependencies]\nbad = "1"'),
            ("Cargo.toml", '[target."cfg(unix)".build_dependencies]\nbad = "1"'),
            ("Cargo.toml", '[dependencies]\ngood = { git = "https://example.com/fork" }'),
            ("Cargo.toml", '[dependencies]\ngood = { version = "1", registry = "other" }'),
            ("Cargo.toml", '[dependencies]\ngood = { path = "vendor/good" }'),
            ("Cargo.toml", '[dependencies]\ngood = { path = "../good" }'),
            ("Cargo.toml", '[patch.crates-io]\ngood = { path = "good" }'),
            ("Cargo.toml", '[replace]\n"good:1.0.0" = { path = "good" }'),
            (".cargo/config.toml", '[patch.crates-io]\ngood = { path = "good" }'),
            (".cargo/config.toml", '[source.crates-io]\nreplace-with = "other"'),
            (".cargo/config", 'paths = ["good"]'),
        ]:
            with self.subTest(text):
                self.assertEqual(len(self.problems({name: text})), 1)

    def test_unapproved_unsafe(self):
        for name, text in [
            ("src/lib.rs", "fn f() { unsafe { g() } }"),
            ("src/lib.rs", "fn f() { unsafe\n{ g() } }"),
            ("src/lib.rs", "fn f() { unsafe /* why */ { g() } }"),
            ("src/lib.rs", 'fn f() { h("https://example.com"); unsafe { g() } }'),
            ("src/lib.rs", "fn f() { h('\"'); unsafe { g() } h('\"'); }"),
            ("src/lib.rs", "run!(unsafe);"),
            ("src/lib.rs", "#![allow(\n    unsafe_code\n)]"),
            ("src/vendor/mod.rs", "fn f() { unsafe { g() } }"),
        ]:
            with self.subTest(text):
                self.assertEqual(len(self.problems({name: text})), 1)


if __name__ == "__main__":
    unittest.main()
