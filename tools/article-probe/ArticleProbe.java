// Print what LanguageTool's English synthesizer answers for the article tags, to compare the Rust
// port (crates/rlt-native/src/article.rs and crates/rlt-core/src/synth.rs) with it.
//
// Reads lines `word <TAB> lemma <TAB> tag <TAB> regexp(0|1)` on stdin and prints, per line, the same
// four fields and then every form, tab-separated: the set MatchState.toFinalString makes of
// EnglishSynthesizer.synthesize(new AnalyzedToken(word, "NN", lemma), tag[, true]), sorted and
// without duplicates, or "(word)" when a tag regex gives nothing.
//
// Run from the repository root:
//   java -cp 'tools/lt-runtime/6.8/en/*' tools/article-probe/ArticleProbe.java < in.tsv > out.tsv

import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.TreeSet;
import org.languagetool.AnalyzedToken;
import org.languagetool.synthesis.en.EnglishSynthesizer;

public class ArticleProbe {
  public static void main(String[] args) throws Exception {
    BufferedReader in =
        new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
    PrintStream out = new PrintStream(System.out, false, "UTF-8");
    String line;
    while ((line = in.readLine()) != null) {
      String[] f = line.split("\t", -1);
      AnalyzedToken token = new AnalyzedToken(f[0], "NN", f[1]);
      boolean regexp = f[3].equals("1");
      String[] forms =
          regexp
              ? EnglishSynthesizer.INSTANCE.synthesize(token, f[2], true)
              : EnglishSynthesizer.INSTANCE.synthesize(token, f[2]);
      TreeSet<String> sorted = new TreeSet<>(Arrays.asList(forms));
      if (regexp && sorted.isEmpty()) {
        sorted.add("(" + f[0] + ")");
      }
      out.println(line + "\t" + String.join("\t", sorted));
    }
    out.flush();
  }
}
