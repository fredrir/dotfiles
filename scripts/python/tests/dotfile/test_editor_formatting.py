import os
import shutil
import subprocess
import tomllib

import pytest
from native import ROOT

REPO = str(ROOT)
TAPLO = os.path.join(REPO, "shared/tools/.taplo.toml")
SETTINGS = os.path.join(REPO, "shared/vscode/settings.json")

PREFIX = "evenBetterToml.formatter."


PINNED = ("indentString",)

needs_taplo = pytest.mark.skipif(not shutil.which("taplo"), reason="taplo is not installed")


def camel(key):
    head, *rest = key.split("_")
    return head + "".join(word.capitalize() for word in rest)


def formatting():
    with open(TAPLO, "rb") as handle:
        return tomllib.load(handle).get("formatting", {})


def literal(value):
    return ("true" if value else "false") if isinstance(value, bool) else str(value)


def complaint(text):
    lines = [line for line in text.splitlines() if "error" in line.lower()]
    return (lines[-1] if lines else text).strip()


def probe(tmp_path, option):
    target = tmp_path / "probe.toml"
    target.write_text("a = 1\n")
    return subprocess.run(
        ["taplo", "fmt", "--no-auto-config", "-o", option, str(target)],
        capture_output=True,
        text=True,
        check=False,
    )


@needs_taplo
def test_every_taplo_setting_is_an_option_taplo_knows(tmp_path):
    for key, value in formatting().items():
        result = probe(tmp_path, f"{key}={literal(value)}")
        assert result.returncode == 0, (
            f"shared/tools/.taplo.toml sets {key}, which taplo does not accept: "
            f"{complaint(result.stderr)}"
        )


@needs_taplo
def test_taplo_still_refuses_an_option_it_does_not_know(tmp_path):
    assert probe(tmp_path, "not_a_real_option=true").returncode != 0
