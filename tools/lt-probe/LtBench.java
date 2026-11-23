// Time LanguageTool on a corpus, for `cargo xtask bench` (the benchmark against rusty-lang-tool).
//
// Usage (classes compiled by `cargo xtask bench`, runtime resolved as for LtProbe.java):
//   java -cp 'classes:tools/lt-runtime/<ver>/<lang>/*' LtBench <lang> <full|restricted> <corpus.jsonl>
//        <compiled-rules.txt> <warmup passes> <measured passes>
//
// The corpus has one JSON object {"id", "kind", "text"} per line. Prints a line {"ready": true} to
// stdout once LanguageTool is built (the caller times spawn-to-ready), then one JSON object with
// the results: per-text latency (median over the measured passes, ns), each pass's total time per
// kind (the warm-up passes too, the first of them cold), matches per kind, the active rule counts,
// the heap in use after a full GC, the resident memory at ready (VmRSS) and the peak (VmHWM). Each text is checked with one JLanguageTool.check call on this thread, as one request.
//
// `restricted` disables every active rule whose full id (ID[n]) is not in compiled-rules.txt, except
// the spelling rule, which our checker has too (JLanguageTool.ignoreRule checks both getFullId() and
// getId() against the disabled set, JLanguageTool.java:1640 at v6.8).

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.fasterxml.jackson.databind.node.ArrayNode;
import com.fasterxml.jackson.databind.node.ObjectNode;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.languagetool.JLanguageTool;
import org.languagetool.Language;
import org.languagetool.Languages;
import org.languagetool.rules.Rule;
import org.languagetool.rules.patterns.AbstractPatternRule;
import org.languagetool.rules.spelling.SpellingCheckRule;

public class LtBench {
  public static void main(String[] args) throws Exception {
    long t0 = System.nanoTime();
    Language lang = Languages.getLanguageForShortCode(args[0]);
    if (lang.getDefaultLanguageVariant() != null) {
      lang = lang.getDefaultLanguageVariant();
    }
    boolean restricted = args[1].equals("restricted");
    ObjectMapper json = new ObjectMapper();
    List<JsonNode> corpus = new ArrayList<>();
    for (String line : Files.readAllLines(Path.of(args[2]), StandardCharsets.UTF_8)) {
      if (!line.isBlank()) corpus.add(json.readTree(line));
    }
    Set<String> compiled = new HashSet<>(Files.readAllLines(Path.of(args[3]), StandardCharsets.UTF_8));
    int warmup = Integer.parseInt(args[4]);
    int passes = Integer.parseInt(args[5]);

    JLanguageTool lt = new JLanguageTool(lang);
    int activeBefore = lt.getAllActiveRules().size();
    // Our compiled ids that are not active in LT by default (default-off or picky rules, or ids LT
    // names differently): we run them, LT does not.
    Set<String> activeIds = new HashSet<>();
    for (Rule r : lt.getAllActiveRules()) activeIds.add(r.getFullId());
    Set<String> allIds = new HashSet<>();
    for (Rule r : lt.getAllRules()) allIds.add(r.getFullId());
    List<String> inactive = new ArrayList<>();
    List<String> unknown = new ArrayList<>();
    for (String id : compiled) {
      if (!activeIds.contains(id)) (allIds.contains(id) ? inactive : unknown).add(id);
    }
    inactive.sort(null);
    unknown.sort(null);
    int keptPattern = 0;
    int keptSpelling = 0;
    if (restricted) {
      List<String> off = new ArrayList<>();
      for (Rule r : lt.getAllActiveRules()) {
        if (r instanceof SpellingCheckRule) {
          keptSpelling++;
        } else if (r instanceof AbstractPatternRule && compiled.contains(r.getFullId())) {
          keptPattern++;
        } else {
          off.add(r.getFullId());
        }
      }
      lt.disableRules(off);
    }
    int activeAfter = lt.getAllActiveRules().size();
    long loadNs = System.nanoTime() - t0;
    PrintStream out = new PrintStream(System.out, true, StandardCharsets.UTF_8);
    long readyRss = procStatusBytes("VmRSS:");
    out.println("{\"ready\": true}");

    String[] texts = corpus.stream().map(n -> n.get("text").asText()).toArray(String[]::new);
    String[] kinds = corpus.stream().map(n -> n.get("kind").asText()).toArray(String[]::new);
    long firstNs = time(lt, texts[0]);
    // Every pass, warm-up passes first (the first of them cold, JIT included); per text, the matches
    // of the last pass.
    long[][] all = new long[warmup + passes][texts.length];
    long[] matches = new long[texts.length];
    for (int p = 0; p < warmup + passes; p++) {
      for (int i = 0; i < texts.length; i++) {
        long s = System.nanoTime();
        matches[i] = lt.check(texts[i]).size();
        all[p][i] = System.nanoTime() - s;
      }
    }
    long[][] ns = Arrays.copyOfRange(all, warmup, warmup + passes);

    ObjectNode res = json.createObjectNode();
    res.put("checker", restricted ? "languagetool-restricted" : "languagetool");
    res.put("language", lang.getShortCodeWithCountryAndVariant());
    res.put("load_ns", loadNs);
    res.put("first_check_ns", firstNs);
    res.put("active_rules_before", activeBefore);
    res.put("active_rules_after", activeAfter);
    res.put("kept_pattern_rules", keptPattern);
    res.put("kept_spelling_rules", keptSpelling);
    res.put("compiled_ids_given", compiled.size());
    ArrayNode off = res.putArray("compiled_ids_default_off_in_lt");
    inactive.forEach(off::add);
    ArrayNode missing = res.putArray("compiled_ids_unknown_to_lt");
    unknown.forEach(missing::add);
    ArrayNode per = res.putArray("texts");
    for (int i = 0; i < texts.length; i++) {
      long[] col = new long[passes];
      for (int p = 0; p < passes; p++) col[p] = ns[p][i];
      Arrays.sort(col);
      ObjectNode t = per.addObject();
      t.put("id", corpus.get(i).get("id").asText());
      t.put("kind", kinds[i]);
      t.put("median_ns", col[passes / 2]);
      t.put("matches", matches[i]);
    }
    totals(res.putArray("pass_ns"), ns, kinds);
    totals(res.putArray("warmup_pass_ns"), Arrays.copyOfRange(all, 0, warmup), kinds);
    res.put("ready_rss_bytes", readyRss);
    System.gc();
    Runtime rt = Runtime.getRuntime();
    res.put("heap_used_after_gc_bytes", rt.totalMemory() - rt.freeMemory());
    res.put("heap_committed_bytes", rt.totalMemory());
    res.put("heap_max_bytes", rt.maxMemory());
    res.put("peak_rss_bytes", procStatusBytes("VmHWM:"));
    res.put("jvm", System.getProperty("java.vm.name") + " " + System.getProperty("java.version"));
    out.println(json.writeValueAsString(res));
  }

  private static long time(JLanguageTool lt, String text) throws Exception {
    long s = System.nanoTime();
    lt.check(text);
    return System.nanoTime() - s;
  }

  /** Each pass's total time per kind of text, appended to {@code into}. */
  private static void totals(ArrayNode into, long[][] rows, String[] kinds) {
    for (long[] row : rows) {
      ObjectNode o = into.addObject();
      for (int i = 0; i < kinds.length; i++) {
        o.put(kinds[i], (o.has(kinds[i]) ? o.get(kinds[i]).asLong() : 0) + row[i]);
      }
    }
  }

  /** A memory field of /proc/self/status ("VmRSS:", "VmHWM:", in kB) in bytes; -1 if unavailable. */
  private static long procStatusBytes(String field) throws Exception {
    for (String l : Files.readAllLines(Path.of("/proc/self/status"))) {
      if (l.startsWith(field)) {
        return Long.parseLong(l.replaceAll("[^0-9]", "")) * 1024;
      }
    }
    return -1;
  }
}
