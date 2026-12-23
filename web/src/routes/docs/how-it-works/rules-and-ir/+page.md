<script lang="ts">
  import Steps from "#lib/diagrams/Steps.svelte";
  import Step from "#lib/diagrams/Step.svelte";
  import Src from "#lib/site/Src.svelte";
  import LtSrc from "#lib/site/LtSrc.svelte";
</script>

LanguageTool's rules are XML. A converter lowers each rule to an intermediate representation (IR) once, at build time, and the engine loads the result as a binary file; it never reads the XML.

## From grammar.xml to grammar.rkyv

<Steps label="Converting a language's grammar rules">
<Step title="Fetch" tag="xtask">

Check out LanguageTool's rules at the pinned release into `resources/lt/`. <Src path="xtask/src/main.rs" item="fetch_lt" />

</Step>
<Step title="Expand entities" tag="rlt-convert">

Substitute the file's `<!ENTITY>` definitions, including the external entity files some languages use. <Src path="crates/rlt-convert/src/lib.rs" item="expand_entities" />

</Step>
<Step title="Parse" tag="rlt-convert">

Deserialize into Rust types generated from LanguageTool's <LtSrc path="languagetool-core/src/main/resources/org/languagetool/rules/rules.xsd" tag="v6.8">rules.xsd</LtSrc> (`cargo xtask gen-schema`), so the types follow the schema rather than a hand-written copy of it. <Src path="crates/rlt-convert/src/lib.rs" item="parse_grammar" />

</Step>
<Step title="Lower" tag="rlt-convert">

Walk categories, rule groups and rules; drop rules that are off by default; inline phrases; turn each `<pattern>`, `<antipattern>`, `<message>` and `<suggestion>` into IR. <Src path="crates/rlt-convert/src/lib.rs" item="lower_document" />

</Step>
<Step title="Serialize" tag="rlt-ir">

Write the rules with rkyv, so they load without parsing. <Src path="crates/rlt-ir/src/lib.rs" item="serialize_rules" />

</Step>
</Steps>

Run it for one language with `cargo xtask build-blob --lang de`, or `cargo xtask build-lang --lang de` for every file of that language. The entry point is <Src path="crates/rlt-convert/src/lib.rs" item="convert" />.

## What lowering keeps

| XML | IR | Where |
| --- | --- | --- |
| `<token>` and its attributes ([what each one tests](/docs/how-it-works/matcher#what-one-token-test-checks)) | `Construct::Token` holding a `TokenPat` | <Src path="crates/rlt-convert/src/lib.rs" item="lower_token" /> |
| `<exception>` with its `scope` | `ExceptionPat` on the token | <Src path="crates/rlt-convert/src/lib.rs" item="lower_exception" /> |
| `<marker>` | `MarkerStart` … `MarkerEnd` | <Src path="crates/rlt-convert/src/lib.rs" item="lower_marker" /> |
| `<and>`, `<or>` | `Construct::And`, `Construct::Or` | <Src path="crates/rlt-convert/src/lib.rs" item="push_or" /> |
| `<phraseref>` | the phrase's tokens, inlined | <Src path="crates/rlt-convert/src/lib.rs" item="push_phraseref" /> |
| a token holding `<match no="…">` | `Construct::RefToken` | <Src path="crates/rlt-convert/src/lib.rs" item="token_back_ref" /> |
| `<regexp>` rule | `Construct::Regexp` | <Src path="crates/rlt-convert/src/lib.rs" item="lower_rule" /> |
| `<filter>` | `Construct::Opaque`, run by a ported filter or skipped | <Src path="crates/rlt-convert/src/lib.rs" item="lower_rule" /> |
| `<suggestion>`, with `<match>` and `postag` | `Suggestion` of text, token and synthesis parts | <Src path="crates/rlt-convert/src/lib.rs" item="lower_suggestion" /> |
| `<message>` | the message, with inline suggestions marked | <Src path="crates/rlt-convert/src/lib.rs" item="lower_message" /> |
| category, group, rule tags and `picky` | `Rule::priority` | <Src path="crates/rlt-lang/src/priority.rs" item="rule_priority" /> |
| `tags="picky"` | `Rule::picky`, which keeps the rule to the picky level | <Src path="crates/rlt-ir/src/lib.rs" item="Rule" /> |
| `<message suppress_misspelled="yes">` | `Rule::needs_suggestion`, which drops a match left without one | <Src path="crates/rlt-ir/src/lib.rs" item="Rule" /> |

Case sensitivity follows LanguageTool's rules for each token and exception, including its reading of `\p{Lu}` in a regex. <Src path="crates/rlt-convert/src/lib.rs" item="resolve_case" />

## What it does not lower

A construct it cannot express becomes `Construct::Unsupported`, and the matcher skips the rule:

- `<unify>` and `<unify-ignore>` (agreement checks across tokens) in a grammar rule; disambiguation rules have them
- a `<phraseref>` to a phrase that is not defined
- a token with `setpos`, or more than one `<match>`
- an `<or>` holding a `<match>`, and an empty `<and>` or `<or>`
- `<includephrases>`

Ignored without a trace: `<url>`, `<short>`, `prio` attributes, and the text of any second `<message>`.

The coverage report counts the rules each language loses this way (`cargo xtask coverage de`; [Oracle and coverage](/docs/fidelity/coverage)), and `cargo xtask audit-rules` checks that every literal word of an enabled rule survives lowering (<Src path="crates/rlt-convert/src/lib.rs" item="token_literal_fidelity" />).

## The IR

All in <Src path="crates/rlt-ir/src/lib.rs" />.

| Type | Is |
| --- | --- |
| <Src path="crates/rlt-ir/src/lib.rs" item="Rule" /> | id, pattern, antipatterns, message, suggestions, priority |
| <Src path="crates/rlt-ir/src/lib.rs" item="Construct" /> | one element of a pattern: a token, an and/or group, a marker edge, a regexp, a filter or an unsupported construct |
| <Src path="crates/rlt-ir/src/lib.rs" item="TokenPat" /> | what one token must be: text, tags, lemma, negations, repetition, skip, exceptions, chunk |
| <Src path="crates/rlt-ir/src/lib.rs" item="ExceptionPat" /> | a token that cancels the match, on the current, next or previous token |
| <Src path="crates/rlt-ir/src/lib.rs" item="BackRef" /> | a reference to an earlier matched token, with case and transform |
| <Src path="crates/rlt-ir/src/lib.rs" item="Suggestion" /> | a list of parts: text, a matched token, a synthesized form, skipped tokens |
| <Src path="crates/rlt-ir/src/lib.rs" item="Case" /> | LanguageTool's `case_conversion` values |
| <Src path="crates/rlt-ir/src/lib.rs" item="DisambigRule" /> | a disambiguation rule: pattern, antipatterns and a tag action |
| <Src path="crates/rlt-ir/src/lib.rs" item="TagAction" /> | LanguageTool's disambiguation actions: replace, add, remove or filter readings, unify, immunize, ignore for spelling |

## Disambiguation rules

`disambiguation.xml` goes the same way into `disambig.rkyv`, through a hand-written reader since the file has no schema (<Src path="crates/rlt-convert/src/disambig.rs" item="lower_disambiguation" />). Languages for which LanguageTool also runs `disambiguation-global.xml` get its rules after their own. A rule it cannot express is kept but marked unsupported, and the engine skips it; as of LanguageTool 6.8 none of the seven languages has one (<Src path="crates/rlt-convert/src/disambig.rs" item="lower_action" />).

The artifact also holds the phrase lists LanguageTool marks before these rules run (`multiwords.txt`, `spelling_global.txt` and, for German, two lists of names), each as an automaton from phrase to tag (<Src path="crates/rlt-convert/src/multiword.rs" item="multiword_list" />). A listed phrase found in a sentence gives its words the phrase's tag, exempts them from the spelling check, or both (<Src path="crates/rlt-core/src/matcher/multiword.rs" item="Multiwords" />). Which lists a language has, and what each does, is in its `LangConfig`.
