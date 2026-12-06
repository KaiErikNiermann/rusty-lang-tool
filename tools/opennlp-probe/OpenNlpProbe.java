// Print every stage of LanguageTool's English chunker (OpenNLP 1.9.4 tokens, POS tags, raw chunk
// tags, EnglishChunkFilter output, and the chunk tags LT assigns to its own tokens), so the Rust
// port in crates/rlt-chunk can be compared stage by stage.
//
// Modes (first argument):
//   sentences  Reads one JSON object {"id", "text"} per line on stdin ("idx" may stand for "id",
//              so coverage's outcomes.jsonl can be fed as is). For each sentence LT splits
//              the text into, prints one JSON line:
//                {"id", "sent", "lt_tokens": [...], "nns": [...], "onlp_tokens": [...],
//                 "pos": [...], "raw_chunks": [...], "filtered": [[...]], "lt_chunks": [[...]]}
//              lt_tokens are the token texts LT's tagger returns for the sentence (whitespace
//              tokens included, no sentence-start token), nns says whether a token has a reading
//              tagged NNS at chunking time (before disambiguation), filtered holds the chunk tags
//              per OpenNLP token after EnglishChunkFilter, and lt_chunks the chunk tags each LT
//              token ends up with. The stages are reached through LT's own EnglishChunker by
//              reflection, so they are exactly what LT computes.
//   chars      Prints, for each Java Character predicate the port needs, the ranges of UTF-16
//              code units (0..=0xFFFF) for which it holds, as JSON.
//   math       Reads one double per line (as the hex of its raw bits) on stdin and prints
//              "<x bits> <StrictMath.exp bits> <StrictMath.log bits>" per line.
//
// Run with the LanguageTool runtime `cargo xtask coverage` resolves (`just chunk-probe` does this
// for the coverage corpus):
//   java -cp 'tools/lt-runtime/6.8/en/*' tools/opennlp-probe/OpenNlpProbe.java sentences \
//     < target/coverage/en/outcomes.jsonl > target/coverage/en/opennlp-probe.jsonl

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.fasterxml.jackson.databind.node.ArrayNode;
import com.fasterxml.jackson.databind.node.ObjectNode;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.function.IntPredicate;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.languagetool.AnalyzedToken;
import org.languagetool.AnalyzedTokenReadings;
import org.languagetool.JLanguageTool;
import org.languagetool.Language;
import org.languagetool.Languages;
import org.languagetool.chunking.ChunkTag;
import org.languagetool.chunking.ChunkTaggedToken;
import org.languagetool.chunking.EnglishChunker;

public class OpenNlpProbe {
  public static void main(String[] args) throws Exception {
    PrintStream out = new PrintStream(System.out, true, StandardCharsets.UTF_8);
    switch (args.length > 0 ? args[0] : "") {
      case "sentences" -> sentences(out);
      case "chars" -> chars(out);
      case "math" -> math(out);
      default -> throw new IllegalArgumentException("mode must be sentences, chars or math");
    }
  }

  static Method method(Class<?> c, String name, Class<?>... params) throws Exception {
    Method m = c.getDeclaredMethod(name, params);
    m.setAccessible(true);
    return m;
  }

  @SuppressWarnings("unchecked")
  static void sentences(PrintStream out) throws Exception {
    Language lang = Languages.getLanguageForShortCode("en").getDefaultLanguageVariant();
    JLanguageTool lt = new JLanguageTool(lang);
    EnglishChunker chunker = new EnglishChunker();
    Method tokenize = method(EnglishChunker.class, "tokenize", String.class);
    Method clean = method(EnglishChunker.class, "cleanZeroWidthWhitespaces", String[].class);
    Method posTag = method(EnglishChunker.class, "posTag", String[].class);
    Method chunk = method(EnglishChunker.class, "chunk", String[].class, String[].class);
    Method withReadings = method(EnglishChunker.class, "getTokensWithTokenReadings",
        List.class, String[].class, String[].class);
    Field filterField = EnglishChunker.class.getDeclaredField("chunkFilter");
    filterField.setAccessible(true);
    Object filter = filterField.get(chunker);
    Method filterMethod = method(filter.getClass(), "filter", List.class);
    Pattern ignored = lang.getIgnoredCharactersRegex();

    ObjectMapper json = new ObjectMapper();
    BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
    for (String line; (line = in.readLine()) != null; ) {
      JsonNode req = json.readTree(line);
      String id = (req.has("id") ? req.get("id") : req.get("idx")).asText();
      int sentNo = 0;
      for (String sentence : lt.sentenceTokenize(req.get("text").asText())) {
        // JLanguageTool.getRawAnalyzedSentence: word-tokenize, drop ignored characters, tag.
        List<String> tokens = lang.getWordTokenizer().tokenize(sentence);
        if (ignored != null) {
          for (int i = 0; i < tokens.size(); i++) {
            Matcher m = ignored.matcher(tokens.get(i));
            if (m.find()) {
              tokens.set(i, m.replaceAll(""));
            }
          }
        }
        List<AnalyzedTokenReadings> readings = lang.getTagger().tag(tokens);
        ObjectNode row = json.createObjectNode();
        row.put("id", id);
        row.put("sent", sentNo++);
        ArrayNode ltTokens = row.putArray("lt_tokens");
        ArrayNode nns = row.putArray("nns");
        for (AnalyzedTokenReadings r : readings) {
          ltTokens.add(r.getToken());
          boolean plural = false;
          for (AnalyzedToken a : r.getReadings()) {
            plural |= "NNS".equals(a.getPOSTag());
          }
          nns.add(plural);
        }
        // EnglishChunker.getChunkTagsForReadings, stage by stage.
        StringBuilder sb = new StringBuilder();
        readings.forEach(r -> sb.append(r.getToken()));
        String[] onlp = ((List<String>) clean.invoke(chunker,
            (Object) (String[]) tokenize.invoke(chunker, sb.toString()))).toArray(new String[0]);
        String[] pos = (String[]) posTag.invoke(chunker, (Object) onlp);
        String[] raw = (String[]) chunk.invoke(chunker, onlp, pos);
        List<ChunkTaggedToken> tagged =
            (List<ChunkTaggedToken>) withReadings.invoke(chunker, readings, onlp, raw);
        List<ChunkTaggedToken> filtered = (List<ChunkTaggedToken>) filterMethod.invoke(filter, tagged);
        addAll(row.putArray("onlp_tokens"), onlp);
        addAll(row.putArray("pos"), pos);
        addAll(row.putArray("raw_chunks"), raw);
        ArrayNode filteredNode = row.putArray("filtered");
        for (ChunkTaggedToken t : filtered) {
          ArrayNode tags = filteredNode.addArray();
          t.getChunkTags().forEach(c -> tags.add(c.getChunkTag()));
        }
        // The real entry point, on a fresh tagging of the same tokens.
        List<AnalyzedTokenReadings> fresh = lang.getTagger().tag(tokens);
        chunker.addChunkTags(fresh);
        ArrayNode ltChunks = row.putArray("lt_chunks");
        for (AnalyzedTokenReadings r : fresh) {
          ArrayNode tags = ltChunks.addArray();
          for (ChunkTag c : r.getChunkTags()) {
            tags.add(c.getChunkTag());
          }
        }
        out.println(json.writeValueAsString(row));
      }
    }
  }

  static void addAll(ArrayNode node, String[] values) {
    for (String v : values) {
      node.add(v);
    }
  }

  static void chars(PrintStream out) throws Exception {
    ObjectMapper json = new ObjectMapper();
    ObjectNode root = json.createObjectNode();
    root.put("java", System.getProperty("java.version"));
    ranges(root.putArray("is_letter"), c -> Character.isLetter((char) c));
    ranges(root.putArray("is_upper_case"), c -> Character.isUpperCase((char) c));
    ranges(root.putArray("is_digit"), c -> Character.isDigit((char) c));
    ranges(root.putArray("is_whitespace"), c -> Character.isWhitespace((char) c));
    ranges(root.putArray("is_space_separator"),
        c -> Character.getType((char) c) == Character.SPACE_SEPARATOR);
    ranges(root.putArray("is_space_char"), c -> Character.isSpaceChar((char) c));
    out.println(json.writeValueAsString(root));
  }

  static void ranges(ArrayNode node, IntPredicate p) {
    int start = -1;
    for (int c = 0; c <= 0x10000; c++) {
      boolean in = c <= 0xFFFF && p.test(c);
      if (in && start < 0) {
        start = c;
      } else if (!in && start >= 0) {
        ArrayNode r = node.addArray();
        r.add(start);
        r.add(c - 1);
        start = -1;
      }
    }
  }

  static void math(PrintStream out) throws Exception {
    BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
    for (String line; (line = in.readLine()) != null; ) {
      long bits = Long.parseUnsignedLong(line.trim(), 16);
      double x = Double.longBitsToDouble(bits);
      out.println(Long.toHexString(bits) + " "
          + Long.toHexString(Double.doubleToRawLongBits(StrictMath.exp(x))) + " "
          + Long.toHexString(Double.doubleToRawLongBits(StrictMath.log(x))));
    }
  }
}
