"""Generate or check embedded source examples in README and the user guides."""

import argparse
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[2]
BEGIN = re.compile(r"<!-- BEGIN EXAMPLE: (examples/(?:[\w-]+/)*[\w.-]+\.(?:repor|kdl)) -->")
END = "<!-- END EXAMPLE -->"
SOURCE_FENCE = re.compile(r"^\s*(?:`{3,}|~{3,})\s*(?:repor|reportage|kdl)\b")


def render(document: Path) -> str:
    lines = document.read_text(encoding="utf-8").splitlines(keepends=True)
    output = []
    index = 0
    while index < len(lines):
        line = lines[index]
        marker = BEGIN.fullmatch(line.rstrip("\n"))
        if marker is None:
            if SOURCE_FENCE.match(line):
                raise ValueError(f"{document.relative_to(ROOT)}:{index + 1}: unmarked source example")
            if "BEGIN EXAMPLE:" in line or END in line:
                raise ValueError(f"{document.relative_to(ROOT)}:{index + 1}: malformed example marker")
            output.append(line)
            index += 1
            continue

        source = ROOT / marker.group(1)
        text = source.read_text(encoding="utf-8")
        if not text.endswith("\n"):
            raise ValueError(f"{source.relative_to(ROOT)}: source must end with a newline")
        # A source can itself contain a triple-backtick Reportage heredoc.
        fence = "`" * max(3, max((len(run) for run in re.findall(r"`+", text)), default=0) + 1)
        language = "reportage" if source.suffix == ".repor" else "kdl"
        output.extend([line, f"{fence}{language}\n", text, f"{fence}\n"])
        index += 1
        while index < len(lines) and lines[index].rstrip("\n") != END:
            if "BEGIN EXAMPLE:" in lines[index]:
                raise ValueError(f"{document.relative_to(ROOT)}:{index + 1}: nested example marker")
            index += 1
        if index == len(lines):
            raise ValueError(f"{document.relative_to(ROOT)}: missing {END}")
        output.append(lines[index])
        index += 1
    return "".join(output)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--write", action="store_true")
    mode.add_argument("--check", action="store_true")
    args = parser.parse_args()

    documents = [ROOT / "README.md", *sorted((ROOT / "docs/guide").rglob("*.md"))]
    try:
        # Validate every marker and source before changing any document.
        generated = {doc: render(doc) for doc in documents}
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 1

    stale = []
    for doc, content in generated.items():
        if doc.read_text(encoding="utf-8") != content:
            stale.append(doc)
            if args.write:
                doc.write_text(content, encoding="utf-8")
    if stale and args.check:
        for doc in stale:
            print(f"{doc.relative_to(ROOT)}: example is stale; run 'just guide-docs-gen'", file=sys.stderr)
        return 1
    print("Guide examples are up to date.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
