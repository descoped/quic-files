#!/usr/bin/env python3
"""Turns an Xcode result bundle's line coverage into SonarCloud's generic coverage XML.

    sonar-coverage.py Tests.xcresult macos-app/ coverage.xml

Only the files under the given folder are kept, with their paths relative to it.
"""

import json
import os
import subprocess
import sys
from xml.sax.saxutils import quoteattr


def main(result: str, base: str, out: str) -> None:
    report = subprocess.run(
        ["xcrun", "xccov", "view", "--archive", "--json", result],
        check=True,
        capture_output=True,
    ).stdout
    base = os.path.realpath(base) + os.sep
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    files = 0
    with open(out, "w", encoding="utf-8") as xml:
        xml.write('<coverage version="1">\n')
        for path, lines in sorted(json.loads(report).items()):
            real = os.path.realpath(path)
            if not real.startswith(base):
                continue
            files += 1
            xml.write(f"  <file path={quoteattr(real[len(base):])}>\n")
            for line in lines:
                if line.get("isExecutable"):
                    covered = "true" if line.get("executionCount", 0) > 0 else "false"
                    xml.write(f'    <lineToCover lineNumber="{line["line"]}" covered="{covered}"/>\n')
            xml.write("  </file>\n")
        xml.write("</coverage>\n")
    if files == 0:
        sys.exit(f"no coverage for any file under {base}")
    print(f"coverage of {files} files written to {out}")


if __name__ == "__main__":
    main(*sys.argv[1:4])
