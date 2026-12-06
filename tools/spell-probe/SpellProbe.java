// Print LanguageTool's spelling verdicts, for comparing the Rust port in crates/rlt-spell.
//
// Reads JSON lines on stdin, each {"w": word}, {"h": word} or {"p": phrase, "a": accepted}, and
// prints one JSON line per input line, in order:
//   {"w": word, "m": misspelled}       getDefaultSpellingRule().isMisspelled(word)
//   {"w": word, "ok": correct}         the bare Hunspell dictionary's spell(word), with no word
//                                       lists (de only: de/hunspell/de_DE.{dic,aff})
//   {"p": phrase, "a": accepted, "s": [suggestion, ...]}
//                                       getMultitokenSpeller().getSuggestions(phrase, accepted)
// The language is LT's default variant of the short code given as the only argument (de -> de-DE,
// en -> en-US). One rule instance answers every word, in input order, as LanguageTool reuses it.
//
// MultitokenSpeller caches its answers by phrase alone, not by the `accepted` flag, so a phrase asked
// twice with different flags would get the first answer again. The probe empties that cache before
// every phrase, so each answer is computed from the arguments given.
//
// Hunspell: LT loads libhunspell through JNA (hunspell-2.1.2.jar), and JNA takes a libhunspell on
// the system library path before the copy bundled in the jar. A system Hunspell 1.7.5 answers 163 of
// the 135,107 German probe words differently, so the probe extracts the bundled library and puts
// its directory on `jna.library.path` before LT loads Hunspell: the verdicts are those of the
// library LT ships, on any machine.
//
// Run from the repository root with the runtime `cargo xtask coverage` resolves:
//   java -cp 'tools/lt-runtime/6.8/<lang>/*' tools/spell-probe/SpellProbe.java <lang> < in.jsonl > out.jsonl
// (`just spell-probe <lang>` generates the inputs and runs this.)

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.fasterxml.jackson.databind.node.ArrayNode;
import com.fasterxml.jackson.databind.node.ObjectNode;
import com.google.common.cache.Cache;
import com.sun.jna.Platform;
import java.io.BufferedReader;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import org.languagetool.Language;
import org.languagetool.Languages;
import org.languagetool.rules.spelling.SpellingCheckRule;
import org.languagetool.rules.spelling.hunspell.Hunspell;
import org.languagetool.rules.spelling.hunspell.HunspellDictionary;
import org.languagetool.rules.spelling.multitoken.MultitokenSpeller;

public class SpellProbe {
  public static void main(String[] args) throws Exception {
    pinBundledHunspell();
    Language lang = Languages.getLanguageForShortCode(args[0]);
    if (lang.getDefaultLanguageVariant() != null) {
      lang = lang.getDefaultLanguageVariant();
    }
    SpellingCheckRule rule = lang.getDefaultSpellingRule();
    MultitokenSpeller multitoken = lang.getMultitokenSpeller();
    Field cacheField = MultitokenSpeller.class.getDeclaredField("suggestionsCache");
    cacheField.setAccessible(true);
    Cache<?, ?> cache = (Cache<?, ?>) cacheField.get(multitoken);
    HunspellDictionary bare = null;
    ObjectMapper json = new ObjectMapper();
    PrintStream out = new PrintStream(System.out, true, StandardCharsets.UTF_8);
    BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
    for (String line; (line = in.readLine()) != null; ) {
      JsonNode req = json.readTree(line);
      ObjectNode row = json.createObjectNode();
      if (req.has("w")) {
        String word = req.get("w").asText();
        row.put("w", word);
        row.put("m", rule.isMisspelled(word));
      } else if (req.has("h")) {
        if (bare == null) {
          String base = "/" + args[0] + "/hunspell/" + args[0] + "_DE";
          bare = Hunspell.forDictionaryInResources(args[0], base + ".dic", base + ".aff");
        }
        String word = req.get("h").asText();
        row.put("w", word);
        row.put("ok", bare.spell(word));
      } else {
        String phrase = req.get("p").asText();
        boolean accepted = req.get("a").asBoolean();
        cache.invalidateAll();
        row.put("p", phrase);
        row.put("a", accepted);
        ArrayNode s = row.putArray("s");
        multitoken.getSuggestions(phrase, accepted).forEach(s::add);
      }
      out.println(json.writeValueAsString(row));
    }
  }

  /** Make JNA load the libhunspell in hunspell-2.1.2.jar rather than a system one. */
  private static void pinBundledHunspell() throws Exception {
    String name = System.mapLibraryName("hunspell");
    String resource = Platform.RESOURCE_PREFIX + "/" + name;
    try (InputStream lib = SpellProbe.class.getClassLoader().getResourceAsStream(resource)) {
      if (lib == null) {
        throw new IllegalStateException("no " + resource + " on the class path (hunspell-2.1.2.jar)");
      }
      Path dir = Files.createTempDirectory("spell-probe-hunspell");
      dir.toFile().deleteOnExit();
      Path file = dir.resolve(name);
      Files.copy(lib, file);
      file.toFile().deleteOnExit();
      System.setProperty("jna.library.path", dir.toString());
    }
  }
}
