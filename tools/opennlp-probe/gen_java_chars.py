"""Write crates/rlt-chunk/src/java_chars.rs from the output of `OpenNlpProbe.java chars`.

Usage:
  java -cp 'tools/lt-runtime/6.8/en/*' tools/opennlp-probe/OpenNlpProbe.java chars > chars.json
  python3 tools/opennlp-probe/gen_java_chars.py chars.json > crates/rlt-chunk/src/java_chars.rs
"""

import json
import sys

PREDICATES = {
    "is_letter": "`Character.isLetter(char)`",
    "is_upper_case": "`Character.isUpperCase(char)`",
    "is_digit": "`Character.isDigit(char)`",
    "is_whitespace": "`Character.isWhitespace(char)`",
    "is_space_separator": "`Character.getType(char) == Character.SPACE_SEPARATOR`",
    "is_space_char": "`Character.isSpaceChar(char)`",
}


def main() -> None:
    with open(sys.argv[1], encoding="utf-8") as f:
        data = json.load(f)
    out = [
        "//! Java `Character` predicates over UTF-16 code units, as tables of inclusive ranges.",
        "//!",
        f"//! Generated from Java {data['java']} by `tools/opennlp-probe/gen_java_chars.py`; do not edit.",
        "",
    ]
    for name, doc in PREDICATES.items():
        ranges = data[name]
        out.append(f"/// Code units for which {doc} holds.")
        out.append("#[rustfmt::skip]")
        out.append(f"pub(crate) const {name.upper()}: &[(u16, u16)] = &[")
        row = []
        for lo, hi in ranges:
            row.append(f"(0x{lo:04X}, 0x{hi:04X})")
            if len(row) == 6:
                out.append("    " + ", ".join(row) + ",")
                row = []
        if row:
            out.append("    " + ", ".join(row) + ",")
        out.append("];")
        out.append("")
    sys.stdout.write("\n".join(out))


if __name__ == "__main__":
    main()
