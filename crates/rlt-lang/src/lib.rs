//! Per-language configuration — the single place a language is defined.
//!
//! Adding a language should be *data, not code*: a new [`LangConfig`] constant plus one arm in
//! [`config`]. Everything language-specific lives here — the LanguageTool module name, the POS-dict
//! Maven coordinates (which differ per language: English is `org.languagetool:english-pos-dict`,
//! German is `de.danielnaber:german-pos-dict`),
//! which optional sources apply (AGID/closed-class/L3/L4), and the compound-splitting rules.
//!
//! Built artifacts live under `resources/<code>/` (`tagger.rkyv`, `disambig.rkyv`, `grammar.rkyv`,
//! the fetched POS dict). `segment.srx` is shared (it is one multilingual file), selected per language
//! by [`LangConfig::code`].

#![forbid(unsafe_code)]

mod priority;
mod priority_tables;

pub use priority::{PICKY_OFFSET, priority_for_id, rule_priority};

/// Everything that distinguishes one language from another.
#[derive(Debug, Clone, Copy)]
pub struct LangConfig {
    /// ISO code — the SRX language selector and the `resources/<code>/` artifact directory.
    pub code: &'static str,
    /// The `languagetool-language-modules/<lt_module>` segment in the LT repo (usually == `code`).
    pub lt_module: &'static str,
    /// The language's English name, lower-cased (`english`, `german`, …). The human-readable label and
    /// the stem of the per-language fixtures keyed by name rather than code — e.g. the morfologik test
    /// `reads_real_languagetool_<name>_dict`. Drives the coherence checker's name-derived site lookups.
    pub name: &'static str,
    /// Where the morfologik POS dictionary is published (coordinates differ per language).
    pub pos_dict: PosDict,
    /// Whether LT gives this language's sentences the rules of its `disambiguation-global.xml` as well
    /// (`new XmlRuleDisambiguator(lang, true)`, v6.8).
    pub global_disambiguation: bool,
    /// The phrase lists LT marks before those rules (its `MultiWordChunker`s), in order.
    pub multiwords: &'static [Multiwords],
    /// Whether LT adds chunk tags outside the disambiguation rules (a chunker, or French's
    /// tokenizer). Without one a token has no chunk tags but those the rules add, so tests for others
    /// fail; with one we do not have, they are not made.
    pub lt_chunker: bool,
    /// Which optional dictionary sources / cascade layers apply.
    pub sources: Sources,
    /// L1 spell-checking parameters (the script's alphabet).
    pub spell: SpellConfig,
    /// How surface forms are normalized to their dictionary-lookup key (en/de/ru: `None`).
    pub normalization: Normalization,
    /// Elision clitics that split off a leading word when followed (no space) by another, keeping the
    /// apostrophe — French `l'homme` → `l'` + `homme`, Italian `dell'arte` → `dell'` + `arte`. Each
    /// entry is the lower-case clitic *including* its trailing apostrophe; the split only fires on an
    /// **internal** apostrophe, so terminal-apostrophe truncations (Italian `po'`, `va'`) are untouched.
    /// Empty for languages without apostrophe elision (en/de/ru/ar/es; English contractions are split by
    /// its [`WordTokenizer::English`]).
    pub elision: &'static [&'static str],
    /// LT's rule for compounds written as separate words (`DE_COMPOUNDS`, `EN_COMPOUNDS`), if the
    /// language has one ported.
    pub compound_rule: Option<CompoundRuleConfig>,
    /// How words are split into tokens.
    pub word_tokenizer: WordTokenizer,
    /// How a token is looked up in the POS dictionary.
    pub word_tagger: WordTagger,
    /// Word-form synthesis for suggestions (`<match postag=…>`), for languages whose synthesis
    /// dictionary is wired in; `None` leaves such suggestions as the matcher renders them without one.
    pub synth: Option<SynthConfig>,
}

/// A language's word tokenizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordTokenizer {
    /// Runs of letters, digits and apostrophes are words; every other non-space character is a
    /// token of its own.
    Generic,
    /// LT's `EnglishWordTokenizer` (v6.8): contractions split (`it` + `'s`, `do` + `n't`),
    /// hyphenated words whole, typographic apostrophes read as straight ones.
    English,
    /// LT's base `WordTokenizer` (v6.8): a token ends only at one of its listed characters, so
    /// hyphenated words and numbers stay whole and apostrophes split; e-mail addresses and URLs are
    /// joined back. `extra` holds a subclass's additional splitting characters (German `_‚`).
    LanguageTool {
        /// Characters split at on top of the base list.
        extra: &'static str,
    },
}

/// One `MultiWordChunker` of a language's LT disambiguator, or several that give no tags (v6.8,
/// `EnglishHybridDisambiguator.java`, `GermanRuleDisambiguator.java` and so on).
#[derive(Debug, Clone, Copy)]
pub struct Multiwords {
    /// The files of its phrases.
    pub files: &'static [MultiwordFile],
    /// `setIgnoreSpelling`: the spelling check passes over the phrases.
    pub ignore_spelling: bool,
    /// `setRemovePreviousTags`: the phrase's tag replaces its words' readings.
    pub replace_tags: bool,
}

/// A file of phrases, one per line.
#[derive(Debug, Clone, Copy)]
pub struct MultiwordFile {
    /// Its name in the language's resource directory.
    pub name: &'static str,
    /// It is in LT's core instead, for every language.
    pub shared: bool,
    /// `allowFirstCapitalized`: a phrase may start in upper case.
    pub first_uppercase: bool,
    /// `allowAllUppercase`: a phrase may be all upper case.
    pub all_uppercase: bool,
    /// Where a phrase's tag comes from.
    pub tag: MultiwordTag,
}

/// The tag of a file's phrases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiwordTag {
    /// Each line has one after its phrase.
    Listed,
    /// They all have this one.
    Every(&'static str),
    /// They have none (`tagForNotAddingTags`).
    None,
}

/// `multiwords.txt`, whose phrases have tags.
const TAGGED_PHRASES: MultiwordFile = MultiwordFile {
    name: "multiwords.txt",
    shared: false,
    first_uppercase: true,
    all_uppercase: true,
    tag: MultiwordTag::Listed,
};

/// `spelling_global.txt`: names every language's spelling check accepts.
const GLOBAL_NAMES: MultiwordFile = MultiwordFile {
    name: "spelling_global.txt",
    shared: true,
    first_uppercase: false,
    all_uppercase: true,
    tag: MultiwordTag::None,
};

/// How a word's surface form is looked up in the POS dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordTagger {
    /// The word itself, and its lower-case form only when the word itself is unknown.
    Lookup,
    /// LT's `EnglishTagger.tag` (v6.8): the word's readings plus, for a capitalised or all-upper-case
    /// word, its lower-case form's readings; failing both, an all-upper-case word's capitalised form,
    /// then the `ing` form of a word ending in `in'`.
    English,
    /// LT's `GermanTagger.tag` (v6.8): readings from the words around it, the parts of a compound and
    /// the spelling list, for which the tagger artifact has extra word lists.
    German,
}

/// Where a language's synthesis dictionary comes from and how its lookups are filtered.
///
/// The dictionary is a morfologik automaton keyed `lemma|POS-tag` (LT's `german_synth.dict`),
/// shipped next to the POS dictionary in the same Maven jar ([`PosDict::Maven`]), together with the
/// list of POS tags a tag regex is matched against. The supplements `added.txt`, `removed.txt` and
/// `do-not-synthesize.txt` come from the LT checkout's resource directory, when it has them.
#[derive(Debug, Clone, Copy)]
pub struct SynthConfig {
    /// Path of the synthesis `.dict` inside the POS-dict jar.
    pub jar_dict_path: &'static str,
    /// Path of its `.info` inside the jar.
    pub jar_info_path: &'static str,
    /// Path of the list of possible POS tags (one per line) inside the jar.
    pub jar_tags_path: &'static str,
    /// The language synthesizer's own filters on top of the dictionary.
    pub policy: SynthPolicy,
    /// The exception lists of the language's "a"/"an" choice, in
    /// [`LangConfig::lt_rules_dir`]: the words taking "a", then those taking "an". A language
    /// with them has the `+DT` and `+INDT` synthesis tags.
    pub article_lists: Option<[&'static str; 2]>,
}

/// Filters a language's `Synthesizer` subclass applies to dictionary lookups.
#[derive(Debug, Clone, Copy)]
pub struct SynthPolicy {
    /// Keep a form only if it starts in the same case as the lemma (German: "don't inflect a
    /// lowercase lemma to an uppercase word and vice versa").
    pub keep_case_class: bool,
    /// Lemmas exempt from `keep_case_class` (German `mein`, `ich`, because of `Ihr`/`Sie`).
    pub case_exempt_lemmas: &'static [&'static str],
    /// Forms never offered (old spellings and `unsre`-style contractions still in the dictionary).
    pub forbidden_forms: &'static [&'static str],
    /// Never offer a form starting with an apostrophe (English `'ve`, `'s`, `'re`:
    /// `EnglishSynthesizer.isException`, LT v6.8 lines 143-146).
    pub drop_apostrophe_initial: bool,
    /// When a lemma has no form with the tag, inflect its last compound part instead and rejoin it
    /// (`GermanSynthesizer.getCompoundForms`, LT v6.8 lines 92-122: "Bastelaktion" plural
    /// "Bastelaktionen" through "Aktion").
    pub compound_forms: bool,
}

/// Where a language's morfologik POS dictionary comes from. Most languages publish a standalone
/// `*-pos-dict` jar on Maven Central; some (e.g. Russian) ship the `.dict`/`.info` inside the
/// LanguageTool repo itself, so they need no separate download.
#[derive(Debug, Clone, Copy)]
pub enum PosDict {
    /// A `*-pos-dict` jar on Maven Central (English `org.languagetool:english-pos-dict`, German
    /// `de.danielnaber:german-pos-dict`).
    Maven {
        /// Maven groupId.
        group_id: &'static str,
        /// Maven artifactId.
        artifact_id: &'static str,
        /// Maven version.
        version: &'static str,
        /// Path of the `.dict` inside the jar.
        jar_dict_path: &'static str,
        /// Path of the `.info` inside the jar.
        jar_info_path: &'static str,
    },
    /// Dict + info ship inside the LT repo checkout, as filenames under [`LangConfig::lt_resource_dir`]
    /// (Russian `russian.dict`/`russian.info`) — already present after `fetch-lt`, no download.
    Repo {
        /// `.dict` filename under `lt_resource_dir()`.
        dict_file: &'static str,
        /// `.info` filename under `lt_resource_dir()`.
        info_file: &'static str,
    },
}

impl PosDict {
    /// The Maven Central jar URL, or `None` for a repo-shipped dict.
    #[must_use]
    pub fn jar_url(&self) -> Option<String> {
        match *self {
            PosDict::Maven {
                group_id,
                artifact_id,
                version,
                ..
            } => Some(format!(
                "https://repo1.maven.org/maven2/{group}/{artifact_id}/{version}/{artifact_id}-{version}.jar",
                group = group_id.replace('.', "/"),
            )),
            PosDict::Repo { .. } => None,
        }
    }
}

/// How a surface form is normalized to its dictionary-lookup key. Stripping is applied by the engine
/// before every tagger lookup; the token's own `text`/`span` are never altered (diagnostics stay on
/// the original bytes). en/de/ru use `None` (a no-op); Arabic strips tashkeel so vocalized input
/// matches the unvocalized dict keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Normalization {
    /// The lookup key is the surface form unchanged (byte-identical; the default).
    None,
    /// Strip Unicode nonspacing marks (`Mn`) before lookup — Arabic tashkeel, Hebrew niqqud, etc.
    StripCombiningMarks,
}

/// L1 spell-checking parameters that vary by script.
#[derive(Debug, Clone, Copy)]
pub struct SpellConfig {
    /// The script's lower-case alphabet: the membership set a token must fall within to be
    /// spell-checked, and the pool edit-distance-1 suggestions are drawn from. ASCII `a–z` for
    /// en/de; Cyrillic `а–я` + `ё` for ru.
    pub alphabet: &'static str,
    /// The L1 spelling-diagnostic message, in the language itself — LanguageTool's `spelling` string
    /// from `MessagesBundle_<code>.properties` (so a German hit reads German, not English).
    pub message: &'static str,
}

/// Which optional dictionary sources and cascade layers a language uses.
#[derive(Debug, Clone, Copy)]
pub struct Sources {
    /// Reconstruct the tagger from AGID when no morfologik dict is available (English fallback only).
    pub uses_agid: bool,
    /// A hand-authored closed-class supplement path (English AGID fallback only).
    pub closed_class: Option<&'static str>,
    /// L3 confusion-pair detection (needs a per-language n-gram corpus; English only for now).
    pub confusion: bool,
    /// L4 neural tagger (GECToR; English only for now).
    pub neural_l4: bool,
}

/// The settings of a port of LT's `AbstractCompoundRule` (v6.8,
/// `languagetool-core/src/main/java/org/languagetool/rules/AbstractCompoundRule.java`), which
/// reports compounds from a list written as separate words.
#[derive(Debug, Clone, Copy)]
pub struct CompoundRuleConfig {
    /// The rule id (`getId()`).
    pub id: &'static str,
    /// The rule's category id, for its priority.
    pub category: &'static str,
    /// The compound lists, in [`LangConfig::lt_resource_dir`], in the order LT loads them
    /// (`/de/compounds.txt` and so on, given to `CompoundRuleData`).
    pub files: &'static [&'static str],
    /// The message for a hyphenated suggestion.
    pub with_hyphen: &'static str,
    /// The message for a joined suggestion.
    pub without_hyphen: &'static str,
    /// The message when both, or neither, are suggested.
    pub with_or_without_hyphen: &'static str,
    /// `useSubRuleSpecificIds()`: each compound reports its own id, `<id>_<COMPOUND>`.
    pub sub_rule_specific_ids: bool,
    /// The rule's anti-patterns (`getAntiPatterns`): the tokens a match of one is immunized,
    /// so no compound ends on them.
    pub anti_patterns: &'static [&'static [AntiToken]],
}

/// One token of a compound rule's anti-pattern, as LT's `PatternRuleBuilderHelper` builds it:
/// case-insensitive, its text matched as a whole.
#[derive(Debug, Clone, Copy)]
pub struct AntiToken {
    /// A regex the token's text must match (`token`/`tokenRegex`), if any.
    pub text: Option<&'static str>,
    /// A regex one of the token's tags must match (`pos`/`posRegex`), if any.
    pub postag: Option<&'static str>,
    /// `setSkip(n)`: up to `n` tokens may come between this one and the next.
    pub skip: i32,
}

const fn word(text: &'static str) -> AntiToken {
    AntiToken {
        text: Some(text),
        postag: None,
        skip: 0,
    }
}

const fn tag(postag: &'static str) -> AntiToken {
    AntiToken {
        text: None,
        postag: Some(postag),
        skip: 0,
    }
}

/// `GermanCompoundRule` (`languagetool-language-modules/de/src/main/java/org/languagetool/rules/de/
/// GermanCompoundRule.java:47-87`, messages 92-95). Its category is `Categories.COMPOUNDING`
/// (line 97).
static GERMAN_COMPOUND_RULE: CompoundRuleConfig = CompoundRuleConfig {
    id: "DE_COMPOUNDS",
    category: "COMPOUNDING",
    files: &["compounds.txt", "compound-cities.txt"],
    with_hyphen: "Dieses Wort wird mit Bindestrich geschrieben.",
    without_hyphen: "Dieses Wort wird zusammengeschrieben.",
    with_or_without_hyphen: "Diese Wörter werden zusammengeschrieben oder mit Bindestrich getrennt.",
    sub_rule_specific_ids: false,
    anti_patterns: &[
        &[word("an|um"), word("die"), word(r"\d+")],
        &[
            AntiToken {
                text: Some("von|vom"),
                postag: None,
                skip: 5,
            },
            word("aus"),
            word("gedacht"),
        ],
        &[
            word("rund|etwa|zirka|cirka|ungefähr|annähernd|grob|wohl|gegen|schätzungsweise"),
            word(r"\d+"),
        ],
        &[word("ca"), word(r"\."), word(r"\d+")],
        &[word("Kung"), word("Fu"), word("Panda|Fighting")],
        &[word("Harlem"), word("Gospel"), word("Singers")],
        &[word("Always"), word("on"), word("my|your|the|an?|their")],
        &[
            word("sich|uns|ihm|ihr|mir|euch"),
            word("selbst"),
            word("gerecht.*"),
        ],
    ],
};

/// English's `CompoundRule` (`languagetool-language-modules/en/src/main/java/org/languagetool/rules/
/// en/CompoundRule.java`): anti-patterns lines 48-128, messages 133-135, sub-rule ids line 138. Its
/// category is `AbstractCompoundRule`'s `Categories.MISC` (`AbstractCompoundRule.java:91`).
static ENGLISH_COMPOUND_RULE: CompoundRuleConfig = CompoundRuleConfig {
    id: "EN_COMPOUNDS",
    category: "MISC",
    files: &["compounds.txt"],
    with_hyphen: "This word is normally spelled with a hyphen.",
    without_hyphen: "This word is normally spelled as one.",
    with_or_without_hyphen: "This expression is normally spelled as one or with a hyphen.",
    sub_rule_specific_ids: true,
    anti_patterns: &[
        &[word("['’`´‘]"), word("re")],
        &[
            tag("SENT_START|CC|PCT"),
            word("we|you|they|I|s?he|it"),
            word("well"),
            tag("VB.*"),
        ],
        &[word("how"), word("well"), tag("VB.*")],
        &[word("and|&"), word("co")],
        &[word("power"), word("off"), word("key")],
        &[word("see"), word("saw"), word("seen")],
        &[word("forward"), word("looking"), tag("IN|TO")],
        &[word("store"), word("front"), word("doors?")],
        &[word("from"), word("surface"), word("to"), word("surface")],
        &[word("senior|junior"), word("year"), word("end")],
        &[word("under"), word("investment"), word("banking")],
        &[
            word("spring"),
            word("cleans?|cleaned|cleaning"),
            word("up|the|my|our|his|her"),
        ],
        &[word("series?"), word("a")],
        &[word("hard"), word("time"), tag("VBG")],
        &[word("first"), word("ever"), word("green")],
        &[
            word(".+"),
            word(r"\."),
            word("(com|io|de|nl|co|net|org|es)"),
        ],
    ],
};

/// LT repo `…/resource/<module>` path, as a compile-time `&'static str`.
///
/// The macro exists because the [`lt_resource_dir`] function cannot serve every caller: clap's
/// `default_value` and the `DEFAULT_*` consts in `rlt-convert` need a `const`, and a `String`
/// returned at runtime is not one. `concat!` over literals gives the same string in const position,
/// so the LT checkout layout still appears exactly once in this crate rather than being re-spelled
/// at each const.
///
/// ```
/// const DISAMBIG: &str = rlt_lang::lt_resource_path!("en", "disambiguation.xml");
/// assert!(DISAMBIG.ends_with("/resource/en/disambiguation.xml"));
/// ```
#[macro_export]
macro_rules! lt_resource_path {
    ($module:literal) => {
        concat!(
            "resources/lt/_repo/languagetool-language-modules/",
            $module,
            "/src/main/resources/org/languagetool/resource/",
            $module
        )
    };
    ($module:literal, $file:literal) => {
        concat!(
            "resources/lt/_repo/languagetool-language-modules/",
            $module,
            "/src/main/resources/org/languagetool/resource/",
            $module,
            "/",
            $file
        )
    };
}

/// LT repo `…/rules/<module>` path, as a compile-time `&'static str`.
/// The const-position counterpart of [`lt_rules_dir`]; see [`lt_resource_path`] for why.
///
/// ```
/// const GRAMMAR: &str = rlt_lang::lt_rules_path!("en", "grammar.xml");
/// assert!(GRAMMAR.ends_with("/rules/en/grammar.xml"));
/// ```
#[macro_export]
macro_rules! lt_rules_path {
    ($module:literal) => {
        concat!(
            "resources/lt/_repo/languagetool-language-modules/",
            $module,
            "/src/main/resources/org/languagetool/rules/",
            $module
        )
    };
    ($module:literal, $file:literal) => {
        concat!(
            "resources/lt/_repo/languagetool-language-modules/",
            $module,
            "/src/main/resources/org/languagetool/rules/",
            $module,
            "/",
            $file
        )
    };
}

/// A built artifact under `resources/<code>/`, as a compile-time `&'static str` — the const-position
/// counterpart of [`LangConfig::tagger_path`] and friends.
///
/// ```
/// const BLOB: &str = rlt_lang::artifact_path!("en", "grammar.rkyv");
/// assert_eq!(BLOB, "resources/en/grammar.rkyv");
/// ```
#[macro_export]
macro_rules! artifact_path {
    ($code:literal, $file:literal) => {
        concat!("resources/", $code, "/", $file)
    };
}

/// LT repo `…/resource/<module>` directory, keyed by the raw `lt_module` segment.
///
/// Free-standing rather than only a [`LangConfig`] method because `cargo xtask lang-inspect` needs
/// this path *before* the language has a `LangConfig` — deriving the config is what it is for. Both
/// this and [`lt_rules_dir`] point into the vendored LT checkout, whose layout moves between
/// releases, so the string lives here once and every caller follows it.
#[must_use]
pub fn lt_resource_dir(lt_module: &str) -> String {
    format!(
        "resources/lt/_repo/languagetool-language-modules/{lt_module}/src/main/resources/org/languagetool/resource/{lt_module}"
    )
}

/// LT repo `…/rules/<module>` directory (grammar.xml), keyed by the raw `lt_module` segment.
/// See [`lt_resource_dir`] for why this is free-standing.
#[must_use]
pub fn lt_rules_dir(lt_module: &str) -> String {
    format!(
        "resources/lt/_repo/languagetool-language-modules/{lt_module}/src/main/resources/org/languagetool/rules/{lt_module}"
    )
}

impl LangConfig {
    /// `resources/<code>/` — the built-artifact directory for this language.
    #[must_use]
    pub fn resource_dir(&self) -> String {
        format!("resources/{}", self.code)
    }
    /// The FST POS-tagger artifact.
    #[must_use]
    pub fn tagger_path(&self) -> String {
        format!("resources/{}/tagger.rkyv", self.code)
    }
    /// The disambiguation tag-action artifact.
    #[must_use]
    pub fn disambig_path(&self) -> String {
        format!("resources/{}/disambig.rkyv", self.code)
    }
    /// The spelling artifact of `rlt-spell` (`cargo xtask build-spell`; en and de).
    #[must_use]
    pub fn spell_path(&self) -> String {
        format!("resources/{}/spell.rkyv", self.code)
    }
    /// The word-form synthesis artifact (languages with a [`SynthConfig`]).
    #[must_use]
    pub fn synth_path(&self) -> String {
        format!("resources/{}/synth.rkyv", self.code)
    }
    /// Local path of the synthesis `.dict` extracted from the POS-dict jar.
    #[must_use]
    pub fn synth_dict_local(&self) -> String {
        format!("resources/{}/synth.dict", self.code)
    }
    /// Local path of the synthesis `.info` extracted from the POS-dict jar.
    #[must_use]
    pub fn synth_info_local(&self) -> String {
        format!("resources/{}/synth.info", self.code)
    }
    /// Local path of the possible-POS-tag list extracted from the POS-dict jar.
    #[must_use]
    pub fn synth_tags_local(&self) -> String {
        format!("resources/{}/synth-tags.txt", self.code)
    }
    /// The compound lists of the language's [`CompoundRuleConfig`], joined in order.
    #[must_use]
    pub fn compound_rule_path(&self) -> String {
        format!("resources/{}/compound-rule.txt", self.code)
    }
    /// The compiled grammar-rules (IR) artifact.
    #[must_use]
    pub fn grammar_blob_path(&self) -> String {
        format!("resources/{}/grammar.rkyv", self.code)
    }
    /// The L3 confusion-model artifact (English only).
    #[must_use]
    pub fn confusion_path(&self) -> String {
        format!("resources/{}/confusion.rkyv", self.code)
    }
    /// The L4 neural-tagger artifact directory (English only).
    #[must_use]
    pub fn l4_dir(&self) -> String {
        format!("resources/{}/l4", self.code)
    }
    /// The shared multilingual SRX segmentation file (one file for all languages).
    #[must_use]
    pub fn segment_srx_path(&self) -> &'static str {
        "resources/segment.srx"
    }
    /// The POS `.dict`: under the language dir for a Maven dict (where `fetch_pos_dict` extracts it),
    /// or directly in the LT repo checkout for a [`PosDict::Repo`] dict.
    #[must_use]
    pub fn pos_dict_local(&self) -> String {
        match self.pos_dict {
            PosDict::Maven { .. } => format!("resources/{}/pos.dict", self.code),
            PosDict::Repo { dict_file, .. } => format!("{}/{dict_file}", self.lt_resource_dir()),
        }
    }
    #[must_use]
    /// Local path of the POS `.info` (alongside the `.dict`).
    pub fn pos_info_local(&self) -> String {
        match self.pos_dict {
            PosDict::Maven { .. } => format!("resources/{}/pos.info", self.code),
            PosDict::Repo { info_file, .. } => format!("{}/{info_file}", self.lt_resource_dir()),
        }
    }
    #[must_use]
    /// Local path of the downloaded POS-dict jar.
    pub fn pos_jar_local(&self) -> String {
        format!("resources/{}/pos-dict.jar", self.code)
    }

    /// LT repo `…/resource/<lt_module>` directory (added/removed/multiwords/tagset/disambiguation).
    #[must_use]
    pub fn lt_resource_dir(&self) -> String {
        lt_resource_dir(self.lt_module)
    }
    /// LT repo `…/rules/<lt_module>` directory (grammar.xml).
    #[must_use]
    pub fn lt_rules_dir(&self) -> String {
        lt_rules_dir(self.lt_module)
    }
    /// Path of this language's `grammar.xml` in the LT checkout.
    #[must_use]
    pub fn grammar_xml_path(&self) -> String {
        format!("{}/grammar.xml", self.lt_rules_dir())
    }
    /// Path of this language's `disambiguation.xml` in the LT checkout.
    #[must_use]
    pub fn disambiguation_xml_path(&self) -> String {
        format!("{}/disambiguation.xml", self.lt_resource_dir())
    }
    /// Local path of LT's `disambiguation-global.xml`, if this language's sentences get its rules.
    #[must_use]
    pub fn global_disambiguation_xml_path(&self) -> Option<&'static str> {
        self.global_disambiguation
            .then_some("resources/disambiguation-global.xml")
    }
    /// Local path of a phrase file.
    #[must_use]
    pub fn multiword_path(&self, file: &MultiwordFile) -> String {
        if file.shared {
            format!("resources/{}", file.name)
        } else {
            format!("{}/{}", self.lt_resource_dir(), file.name)
        }
    }
    /// The `languagetool-language-modules/<lt_module>/…/org/languagetool` sparse-checkout path.
    #[must_use]
    pub fn lt_sparse_path(&self) -> String {
        format!(
            "languagetool-language-modules/{}/src/main/resources/org/languagetool",
            self.lt_module,
        )
    }
}

/// The canonical, ordered list of configured languages — the single source of truth every other site
/// must agree with. Adding a language is appending its `LangConfig` here (plus its `static` above);
/// [`config`], [`known`], the CLI/xtask error strings, the fuzz `CODES`, and the `lang-coherence`
/// checker all derive from this, so there is no second place to update and nothing to drift out of sync.
pub static LANGUAGES: &[&LangConfig] = &[&EN, &DE, &RU, &AR, &FR, &ES, &IT];

/// Look up a language by ISO code.
#[must_use]
pub fn config(code: &str) -> Option<&'static LangConfig> {
    LANGUAGES.iter().copied().find(|c| c.code == code)
}

/// The configured ISO codes as a comma-separated list (`"en, de, ru, …"`) for "unknown language" error
/// messages — derived from [`LANGUAGES`] so the help text can never list a stale set.
#[must_use]
pub fn known() -> String {
    LANGUAGES
        .iter()
        .map(|c| c.code)
        .collect::<Vec<_>>()
        .join(", ")
}

/// English — the reference language.
pub static EN: LangConfig = LangConfig {
    code: "en",
    lt_module: "en",
    name: "english",
    pos_dict: PosDict::Maven {
        group_id: "org.languagetool",
        artifact_id: "english-pos-dict",
        version: "0.6",
        jar_dict_path: "org/languagetool/resource/en/english.dict",
        jar_info_path: "org/languagetool/resource/en/english.info",
    },
    global_disambiguation: true,
    multiwords: &[
        Multiwords {
            files: &[MultiwordFile {
                first_uppercase: true,
                ..GLOBAL_NAMES
            }],
            ignore_spelling: true,
            replace_tags: false,
        },
        Multiwords {
            files: &[TAGGED_PHRASES],
            ignore_spelling: true,
            replace_tags: true,
        },
    ],
    lt_chunker: true,
    sources: Sources {
        uses_agid: true,
        closed_class: Some("data/en-closed-class.tsv"),
        confusion: true,
        neural_l4: true,
    },
    spell: SpellConfig {
        alphabet: "abcdefghijklmnopqrstuvwxyz",
        message: "Possible spelling mistake found.",
    },
    normalization: Normalization::None,
    elision: &[],
    compound_rule: Some(ENGLISH_COMPOUND_RULE),
    word_tokenizer: WordTokenizer::English,
    word_tagger: WordTagger::English,
    // `EnglishSynthesizer` (LT v6.8, `languagetool-language-modules/en/.../synthesis/en/
    // EnglishSynthesizer.java`): `BaseSynthesizer` over `english_synth.dict` and `english_tags.txt`
    // from the POS-dict jar, minus the forms its `isException` drops (lines 53 and 143-146). No case
    // guard: it does not override `lookup`. Its `+DT`/`+INDT` article tags choose "a" or "an" as
    // `AvsAnRule` does, from `det_a.txt` and `det_an.txt`.
    synth: Some(SynthConfig {
        jar_dict_path: "org/languagetool/resource/en/english_synth.dict",
        jar_info_path: "org/languagetool/resource/en/english_synth.info",
        jar_tags_path: "org/languagetool/resource/en/english_tags.txt",
        policy: SynthPolicy {
            keep_case_class: false,
            case_exempt_lemmas: &[],
            forbidden_forms: &[
                "ne'er",
                "e'er",
                "o'er",
                "ol'",
                "ma'am",
                "n't",
                "informations",
            ],
            drop_apostrophe_initial: true,
            compound_forms: false,
        },
        article_lists: Some(["det_a.txt", "det_an.txt"]),
    }),
};

/// German. The morfologik dict is complete (no AGID/closed-class); STTS-style tagset; compounds split.
pub static DE: LangConfig = LangConfig {
    code: "de",
    lt_module: "de",
    name: "german",
    pos_dict: PosDict::Maven {
        group_id: "de.danielnaber",
        artifact_id: "german-pos-dict",
        version: "1.2.4",
        jar_dict_path: "org/languagetool/resource/de/german.dict",
        jar_info_path: "org/languagetool/resource/de/german.info",
    },
    global_disambiguation: true,
    multiwords: &[Multiwords {
        files: &[
            MultiwordFile {
                name: "multitoken-ignore.txt",
                tag: MultiwordTag::None,
                ..TAGGED_PHRASES
            },
            GLOBAL_NAMES,
            MultiwordFile {
                name: "multitoken-suggest.txt",
                tag: MultiwordTag::None,
                ..TAGGED_PHRASES
            },
        ],
        ignore_spelling: true,
        replace_tags: false,
    }],
    lt_chunker: true,
    sources: Sources {
        uses_agid: false,
        closed_class: None,
        confusion: true,
        neural_l4: false,
    },
    spell: SpellConfig {
        alphabet: "abcdefghijklmnopqrstuvwxyz",
        message: "Möglicher Tippfehler gefunden.",
    },
    normalization: Normalization::None,
    elision: &[],
    compound_rule: Some(GERMAN_COMPOUND_RULE),
    // `GermanWordTokenizer` (v6.8): the base tokenizer plus `_` and the single low quotation mark.
    word_tokenizer: WordTokenizer::LanguageTool { extra: "_‚" },
    word_tagger: WordTagger::German,
    // `GermanSynthesizer` (LT v6.8): its `REMOVE` list and `lookup` case guard, reading
    // `german_synth.dict` and `german_tags.txt` from the same jar as the POS dictionary.
    synth: Some(SynthConfig {
        jar_dict_path: "org/languagetool/resource/de/german_synth.dict",
        jar_info_path: "org/languagetool/resource/de/german_synth.info",
        jar_tags_path: "org/languagetool/resource/de/german_tags.txt",
        policy: SynthPolicy {
            keep_case_class: true,
            case_exempt_lemmas: &["mein", "ich"],
            forbidden_forms: &[
                "unsren",
                "unsrem",
                "unsres",
                "unsre",
                "unsern",
                "unserm",
                "unsrer",
                "angepaßt",
                "beschloß",
                "biß",
                "entschloß",
                "ergoß",
                "faßt",
                "genoß",
                "paßt",
                "paßte",
                "preßt",
                "preßte",
                "riß",
                "schloß",
                "streßtest",
                "vergißt",
                "verlaß",
                "verläßt",
                "vermiß",
                "vermißt",
                "wißt",
                "wußtest",
                "wüßtest",
            ],
            drop_apostrophe_initial: false,
            compound_forms: true,
        },
        article_lists: None,
    }),
};

/// Russian — the first far-from-Latin language. The morfologik dict ships inside the LT repo as
/// `russian.dict`/`russian.info` (KOI8-R encoded — handled by the morfologik reader's `encoding`
/// support), so it needs no Maven download. Cyrillic alphabet for L1; no compounding; L3 confusion
/// uses the repo's `confusion_sets.txt` (n-grams come from a Leipzig corpus, no prebuilt set exists).
pub static RU: LangConfig = LangConfig {
    code: "ru",
    lt_module: "ru",
    name: "russian",
    pos_dict: PosDict::Repo {
        dict_file: "russian.dict",
        info_file: "russian.info",
    },
    global_disambiguation: false,
    multiwords: &[Multiwords {
        files: &[MultiwordFile {
            first_uppercase: false,
            all_uppercase: false,
            ..TAGGED_PHRASES
        }],
        ignore_spelling: false,
        replace_tags: false,
    }],
    lt_chunker: true,
    sources: Sources {
        uses_agid: false,
        closed_class: None,
        confusion: true,
        neural_l4: false,
    },
    spell: SpellConfig {
        alphabet: "абвгдеёжзийклмнопрстуфхцчшщъыьэюя",
        message: "Возможно найдена орфографическая ошибка.",
    },
    normalization: Normalization::None,
    elision: &[],
    compound_rule: None,
    word_tokenizer: WordTokenizer::Generic,
    word_tagger: WordTagger::Lookup,
    synth: None,
};

/// Arabic — the first RTL / combining-mark language. Dict ships in the LT repo (`arabic.dict`, CFSA2,
/// UTF-8); input is vocalized but the dict keys are not, so `StripCombiningMarks` removes tashkeel
/// before lookup. L3 skipped (upstream `confusion_sets.txt` is empty). Alphabet derived via
/// `cargo xtask lang-inspect --code ar`.
pub static AR: LangConfig = LangConfig {
    code: "ar",
    lt_module: "ar",
    name: "arabic",
    pos_dict: PosDict::Repo {
        dict_file: "arabic.dict",
        info_file: "arabic.info",
    },
    global_disambiguation: false,
    multiwords: &[Multiwords {
        files: &[MultiwordFile {
            first_uppercase: false,
            all_uppercase: false,
            ..TAGGED_PHRASES
        }],
        ignore_spelling: false,
        replace_tags: false,
    }],
    lt_chunker: false,
    sources: Sources {
        uses_agid: false,
        closed_class: None,
        confusion: false,
        neural_l4: false,
    },
    // 37 base letters (incl. hamza/alef variants, ta marbuta, alef maqsura, tatweel) — tashkeel is
    // handled generically by the spell layer, so marks are not in the alphabet. Derived by lang-inspect.
    spell: SpellConfig {
        alphabet: "ءآأؤإئابةتثجحخدذرزسشصضطظعغـفقكلمنهوىي",
        message: "وُجد خطأ إملائي محتمل",
    },
    normalization: Normalization::StripCombiningMarks,
    elision: &[],
    compound_rule: None,
    word_tokenizer: WordTokenizer::Generic,
    word_tagger: WordTagger::Lookup,
    synth: None,
};

/// French — Romance. Maven dict (`org.languagetool:french-pos-dict`, CFSA2/UTF-8/SUFFIX, `_` sep).
/// Latin + accented base letters `àâçéèêëîïôûùüÿœæ` (ligatures œ/æ are single dict letters); accents
/// are precomposed (NFC), so `Normalization::None`.
pub static FR: LangConfig = LangConfig {
    code: "fr",
    lt_module: "fr",
    name: "french",
    pos_dict: PosDict::Maven {
        group_id: "org.languagetool",
        artifact_id: "french-pos-dict",
        version: "0.7",
        jar_dict_path: "org/languagetool/resource/fr/french.dict",
        jar_info_path: "org/languagetool/resource/fr/french.info",
    },
    global_disambiguation: true,
    multiwords: &[
        Multiwords {
            files: &[GLOBAL_NAMES],
            ignore_spelling: true,
            replace_tags: false,
        },
        Multiwords {
            files: &[TAGGED_PHRASES],
            ignore_spelling: false,
            replace_tags: true,
        },
    ],
    lt_chunker: true,
    sources: Sources {
        uses_agid: false,
        closed_class: None,
        confusion: true,
        neural_l4: false,
    },
    spell: SpellConfig {
        alphabet: "abcdefghijklmnopqrstuvwxyzàâçéèêëîïôûùüÿœæ",
        message: "Faute de frappe possible trouvée.",
    },
    normalization: Normalization::None,
    // French elision clitics (the apostrophe-final dict keys): articles/pronouns/conjunctions that
    // elide before a vowel — `l'eau`, `qu'il`, `jusqu'à`.
    elision: &[
        "l'", "d'", "j'", "m'", "t'", "s'", "n'", "c'", "ç'", "qu'", "jusqu'", "lorsqu'",
        "puisqu'", "quoiqu'", "quelqu'",
    ],
    compound_rule: None,
    word_tokenizer: WordTokenizer::Generic,
    word_tagger: WordTagger::Lookup,
    synth: None,
};

/// Spanish — Romance. Maven dict shipped by Softcatalà (`org.softcatala:spanish-pos-dict`, jar entries
/// `…/resource/es/es-ES.dict`+`es-ES.info`, CFSA2/UTF-8/SUFFIX). EAGLES/Freeling
/// tagset. Accents `áéíóúüñ` are full dict letters → `Normalization::None`.
pub static ES: LangConfig = LangConfig {
    code: "es",
    lt_module: "es",
    name: "spanish",
    pos_dict: PosDict::Maven {
        group_id: "org.softcatala",
        artifact_id: "spanish-pos-dict",
        version: "2.5",
        jar_dict_path: "org/languagetool/resource/es/es-ES.dict",
        jar_info_path: "org/languagetool/resource/es/es-ES.info",
    },
    global_disambiguation: true,
    multiwords: &[
        Multiwords {
            files: &[MultiwordFile {
                tag: MultiwordTag::Every("NPCN000"),
                ..GLOBAL_NAMES
            }],
            ignore_spelling: false,
            replace_tags: false,
        },
        Multiwords {
            files: &[TAGGED_PHRASES],
            ignore_spelling: false,
            replace_tags: true,
        },
    ],
    lt_chunker: false,
    sources: Sources {
        uses_agid: false,
        closed_class: None,
        confusion: true,
        neural_l4: false,
    },
    spell: SpellConfig {
        alphabet: "abcdefghijklmnopqrstuvwxyzáéíóúüñ",
        message: "Se ha encontrado un posible error ortográfico.",
    },
    normalization: Normalization::None,
    elision: &[],
    compound_rule: None,
    word_tokenizer: WordTokenizer::Generic,
    word_tagger: WordTagger::Lookup,
    synth: None,
};

/// Italian — Romance, but the **first FSA5** language: `italian.dict` ships in the LT repo in the older
/// uncompressed morfologik FSA5 format (version `0x05`, read by the FSA5 sibling reader) rather than
/// CFSA2, and is **ISO-8859-15** encoded (handled by the `encoding_rs` seam, like Russian's KOI8-R).
/// Tagset via `lang-inspect --code it`: `PON` = punctuation, `NPR` = proper noun, `DET-NUM-CARD` =
/// cardinal. Accents `àèéìíîïòóùú` are precomposed dict letters → `Normalization::None`. L3 deferred.
pub static IT: LangConfig = LangConfig {
    code: "it",
    lt_module: "it",
    name: "italian",
    pos_dict: PosDict::Repo {
        dict_file: "italian.dict",
        info_file: "italian.info",
    },
    global_disambiguation: false,
    multiwords: &[],
    lt_chunker: false,
    sources: Sources {
        uses_agid: false,
        closed_class: None,
        confusion: false,
        neural_l4: false,
    },
    spell: SpellConfig {
        alphabet: "abcdefghijklmnopqrstuvwxyzàèéìîïòóùú",
        message: "Trovato un probabile errore di battitura.",
    },
    normalization: Normalization::None,
    // Italian elision clitics: articles, articulated prepositions, and a few pronouns/adjectives that
    // elide before a vowel — `l'arte`, `dell'uomo`, `quest'anno`. Only internal apostrophes split, so
    // truncations (`po'`, `va'`, `fa'`) and accent-substitutes (`città'`) are left whole.
    elision: &[
        "l'", "un'", "dell'", "all'", "nell'", "sull'", "dall'", "coll'", "quest'", "quell'", "c'",
        "d'", "n'", "v'", "m'", "t'", "s'", "anch'", "gliel'", "sant'", "bell'", "grand'",
    ],
    compound_rule: None,
    word_tokenizer: WordTokenizer::Generic,
    word_tagger: WordTagger::Lookup,
    synth: None,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_lookup_and_paths() {
        assert!(config("xx").is_none());
        let fr = config("fr").unwrap();
        assert!(
            fr.pos_dict
                .jar_url()
                .as_deref()
                .is_some_and(|u| u.ends_with("french-pos-dict-0.7.jar"))
        );
        let en = config("en").unwrap();
        assert_eq!(en.tagger_path(), "resources/en/tagger.rkyv");
        assert_eq!(en.grammar_blob_path(), "resources/en/grammar.rkyv");
        assert_eq!(en.segment_srx_path(), "resources/segment.srx");
        assert_eq!(
            en.pos_dict.jar_url().as_deref(),
            Some(
                "https://repo1.maven.org/maven2/org/languagetool/english-pos-dict/0.6/english-pos-dict-0.6.jar"
            )
        );
        let de = config("de").unwrap();
        assert_eq!(
            de.pos_dict.jar_url().as_deref(),
            Some(
                "https://repo1.maven.org/maven2/de/danielnaber/german-pos-dict/1.2.4/german-pos-dict-1.2.4.jar"
            )
        );

        // Russian: repo-shipped dict (no Maven URL); the .dict/.info resolve into the LT checkout.
        let ru = config("ru").unwrap();
        assert!(ru.pos_dict.jar_url().is_none());
        assert!(ru.pos_dict_local().ends_with("/resource/ru/russian.dict"));
        assert!(ru.pos_info_local().ends_with("/resource/ru/russian.info"));
        assert_eq!(ru.spell.alphabet.chars().count(), 33);
    }
}
