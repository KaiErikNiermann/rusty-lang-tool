// Prints what morfologik-speller 2.1.9's Speller answers for a list of words, so the Rust port in
// crates/rlt-morfologik/src/speller.rs can be compared with it (the `speller_matches_java` test).
//
// Run from the repository root (JDK 21 or later; the jars are LanguageTool 6.8's runtime):
//
//   J=tools/lt-runtime/6.8/en
//   java -cp "$J/morfologik-fsa-2.1.9.jar:$J/morfologik-stemming-2.1.9.jar:$J/morfologik-speller-2.1.9.jar" \
//     -Duser.language=en -Duser.country=US \
//     tools/morfologik-probe/Probe.java tools/morfologik-probe/words.txt \
//     pos resources/en/pos.dict resources/en/pos.info 1 \
//     en-US resources/en/speller-en-US.dict resources/en/speller-en-US.info 1 \
//     en-US resources/en/speller-en-US.dict resources/en/speller-en-US.info 2 \
//     > tools/morfologik-probe/expected.txt
//
// speller-en-US.info is not in the repository's resources: it ships inside the English POS
// dictionary jar as org/languagetool/resource/en/hunspell/en_US.info:
//
//   unzip -p resources/en/pos-dict.jar org/languagetool/resource/en/hunspell/en_US.info \
//     > resources/en/speller-en-US.info
//
// Each dictionary gets one `# dict` header, then for every word, in list order, on one Speller
// that is reused for the whole list (as LanguageTool's MorfologikSpeller reuses it):
//   W  word, isInDictionary, isMisspelled, getFrequency
//   S  findSimilarWords
//   R  findReplacementCandidates, as word/getDistance
//   O  replaceRunOnWords
// and then, on a new Speller per word (as MorfologikSpeller.getSuggestions makes one):
//   F  findReplacementCandidates, as word/getDistance
// Fields are tab-separated. Characters outside printable ASCII, and the backslash, are written as
// a backslash, "u" and four hex places per UTF-16 code unit, so the file is ASCII and lone surrogates stay visible.

import java.io.FileInputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import morfologik.speller.Speller;
import morfologik.stemming.Dictionary;

public class Probe {
  static String esc(String s) {
    StringBuilder sb = new StringBuilder();
    for (int i = 0; i < s.length(); i++) {
      char c = s.charAt(i);
      if (c < 0x20 || c > 0x7e || c == '\\') {
        sb.append(String.format("\\u%04x", (int) c));
      } else {
        sb.append(c);
      }
    }
    return sb.toString();
  }

  static String candidates(List<Speller.CandidateData> list) {
    StringBuilder sb = new StringBuilder();
    for (Speller.CandidateData cd : list) {
      sb.append('\t').append(esc(cd.getWord())).append('/').append(cd.getDistance());
    }
    return sb.toString();
  }

  static String words(List<String> list) {
    StringBuilder sb = new StringBuilder();
    for (String w : list) {
      sb.append('\t').append(esc(w));
    }
    return sb.toString();
  }

  public static void main(String[] args) throws Exception {
    List<String> words = Files.readAllLines(Path.of(args[0]), StandardCharsets.UTF_8);
    StringBuilder out = new StringBuilder();
    for (int a = 1; a + 3 < args.length; a += 4) {
      Dictionary dict;
      try (InputStream fsa = new FileInputStream(args[a + 1]);
          InputStream info = new FileInputStream(args[a + 2])) {
        dict = Dictionary.read(fsa, info);
      }
      int ed = Integer.parseInt(args[a + 3]);
      out.append("# dict ").append(args[a]).append(" ed ").append(ed).append('\n');
      Speller shared = new Speller(dict, ed);
      for (String w : words) {
        if (w.isEmpty()) {
          continue;
        }
        out.append("W\t").append(esc(w))
            .append('\t').append(shared.isInDictionary(w) ? 1 : 0)
            .append('\t').append(shared.isMisspelled(w) ? 1 : 0)
            .append('\t').append(shared.getFrequency(w)).append('\n');
        out.append('S').append(words(shared.findSimilarWords(w))).append('\n');
        out.append('R').append(candidates(shared.findReplacementCandidates(w))).append('\n');
        out.append('O').append(words(shared.replaceRunOnWords(w))).append('\n');
      }
      for (String w : words) {
        if (w.isEmpty()) {
          continue;
        }
        Speller fresh = new Speller(dict, ed);
        out.append('F').append(candidates(fresh.findReplacementCandidates(w))).append('\n');
      }
    }
    System.out.print(out);
  }
}
