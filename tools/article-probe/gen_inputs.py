"""Write the input lines for ArticleProbe.java.

The words are both of LanguageTool's article lists, every 25th AGID headword and a list of odd
shapes, each also capitalised, upper-cased, mixed-case, quoted and hyphenated in turn. Run from the
repository root; the lines go to stdout.
"""

import logging
import re
import sys
from pathlib import Path

LT_RULES = Path(
    "resources/lt/_repo/languagetool-language-modules/en/src/main/resources/org/languagetool/rules/en"
)
AGID = Path("resources/agid-infl.txt")
ODD = """a A an i I u U e eu f h x s 8 11 18 80 100 1984 8th 11th 18-year 1st 2nd A-levels a-b a- -a -
-- ' " 'tis 'n' o'clock ne'er n't informations one-way one once onerous eucalyptus euro ewe unit
unimportant uninformed unidentified unidentifiable unimaginable uninsured urea usual utter uber
urn user Ufa hour honest honour heir herb hotel historic historical FBI MRI NASA UFO SMS
iPad eBay McDonald xBox mRNA αβ α-particle über élan naïve Øre ß İstanbul Ölm ¼ 3D 4x4 MP3 e-mail
x-ray X-ray F-16 n-gram r/w e.g. i.e. U.S. U.S.A. Ph.D. $100 €5 %age (hour) [apple] “apple”
‘hour’ «egg» _egg egg_ .net ,egg :egg ;egg""".split()
TAGS = [
    ("+DT", 0),
    ("+INDT", 0),
    (r"NN|NN:.*\+INDT", 1),
    (r"NN\+DT", 1),
    (r"NNS?\+INDT", 1),
]
VERBS = [
    (r"VBZ\+INDT", "be"),
    (r"VBZ\+DT", "have"),
    (r"VB.*\+INDT", "will"),
    (r"MD\+INDT", "will"),
]


def listed() -> list[str]:
    """The words of both article lists, without comments and the case mark."""
    lines = []
    for name in ("det_a.txt", "det_an.txt"):
        lines += (LT_RULES / name).read_text(encoding="utf-8").splitlines()
    return [
        s.lstrip("*") for line in lines if (s := line.strip()) and not s.startswith("#")
    ]


def agid_sample() -> list[str]:
    """Every 25th AGID headword."""
    heads = [
        m[1]
        for line in AGID.read_text("utf-8").splitlines()
        if (m := re.match(r"(\S+) ", line))
    ]
    return heads[::25]


def shapes(word: str, turn: int) -> list[str]:
    """The word and one other spelling of it, chosen by `turn`."""
    other = (
        word.capitalize(),
        word.upper(),
        word[:1].lower() + word[1:2].upper() + word[2:],
        f'"{word}"',
        f"{word}-based",
        f"'{word}",
        f"8-{word}",
    )[turn % 7]
    return [word, other]


def main() -> None:
    words = dict.fromkeys(
        shaped
        for turn, word in enumerate([*listed(), *agid_sample(), *ODD])
        for shaped in shapes(word, turn)
    )
    words.update(
        dict.fromkeys(
            shaped for word in ODD for turn in range(7) for shaped in shapes(word, turn)
        )
    )
    for turn, word in enumerate(words):
        tag, regexp = TAGS[turn % len(TAGS)]
        for t, r in dict.fromkeys([("+DT", 0), (tag, regexp)]):
            sys.stdout.write(f"{word}\t{word}\t{t}\t{r}\n")
        if word in ODD:
            for t, r in TAGS:
                sys.stdout.write(f"{word}\t{word.lower()}\t{t}\t{r}\n")
    for tag, lemma in VERBS:
        sys.stdout.write(f"{lemma}\t{lemma}\t{tag}\t1\n")
    logging.info("%d words", len(words))


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO)
    main()
