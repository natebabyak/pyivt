"""Run the README's Python examples and compare their documented output."""

import contextlib
import io
import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# The README downloads this file; tests/corpus/zip.json pins its URL and hash.
FIXTURE = ROOT / "tests" / "fixtures" / "zip" / "98100001.zip"
BLOCK = re.compile(r"^```(\w+)\n(.*?)^```$", re.MULTILINE | re.DOTALL)


def test_readme_examples_run_and_print_the_documented_output(tmp_path, monkeypatch):
    shutil.copy(FIXTURE, tmp_path)
    monkeypatch.chdir(tmp_path)
    blocks = BLOCK.findall((ROOT / "README.md").read_text(encoding="utf-8"))
    assert {language for language, _ in blocks} == {"python", "sh", "text"}

    namespace: dict[str, object] = {}
    for index, (language, source) in enumerate(blocks):
        if language != "python":
            continue
        # A text block directly after an example is its expected output.
        following = blocks[index + 1 : index + 2]
        expected = following[0][1] if following and following[0][0] == "text" else ""
        with contextlib.redirect_stdout(io.StringIO()) as output:
            exec(compile(source, f"README example {index}", "exec"), namespace)  # noqa: S102
        assert output.getvalue() == expected, source
