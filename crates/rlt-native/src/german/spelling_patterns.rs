//! `GermanSpellerRule`'s regexes and word lists, copied from LT 6.8's Java sources.
//!
//! The strings are Java's own, read through `rlt_core::java_regex` where they are compiled.

/// `adjSuffix` (`GermanSpellerRule.java` line 64).
pub(super) const ADJ_SUFFIX: &str = r"(affin|basiert|konform|widrig|fähig|haltig|bedingt|gerecht|würdig|relevant|übergreifend|tauglich|untauglich|artig|bezogen|orientiert|fremd|liebend|hassend|bildend|hemmend|abhängig|zentriert|förmig|mäßig|pflichtig|ähnlich|spezifisch|verträglich|technisch|typisch|frei|arm|freundlich|feindlich|gemäß|neutral|seitig|begeistert|geeignet|ungeeignet|berechtigt|sicher|süchtig|resistent|verachtend|schädigend)";
/// `missingAdjPattern` (`GermanSpellerRule.java` line 67).
pub(super) const MISSING_ADJ_PATTERN: &str = r"[a-zöäüß]{3,25}(affin|basiert|konform|widrig|fähig|haltig|bedingt|gerecht|würdig|relevant|übergreifend|tauglich|untauglich|artig|bezogen|orientiert|fremd|liebend|hassend|bildend|hemmend|abhängig|zentriert|förmig|mäßig|pflichtig|ähnlich|spezifisch|verträglich|technisch|typisch|frei|arm|freundlich|feindlich|gemäß|neutral|seitig|begeistert|geeignet|ungeeignet|berechtigt|sicher|süchtig|resistent|verachtend|schädigend)(er|es|en|em|e)?";
/// `GENDER_STAR_PATTERN` (`GermanSpellerRule.java` line 90).
pub(super) const GENDER_STAR_PATTERN: &str =
    r"([A-ZÖÄÜ][a-zöäüß]{1,25}|[A-ZÖÄÜ]{1,10}-[A-ZÖÄÜ][a-zöäüß]{1,25})[*:_][a-zöäüß]{1,25}";
/// `FILE_UNDERLINE_PATTERN` (`GermanSpellerRule.java` line 91).
pub(super) const FILE_UNDERLINE_PATTERN: &str =
    r"[a-zA-Z0-9-]{1,25}_[a-zA-Z0-9-]{1,25}\.[a-zA-Z]{1,5}";
/// `MENTION_UNDERLINE_PATTERN` (`GermanSpellerRule.java` line 92).
pub(super) const MENTION_UNDERLINE_PATTERN: &str = r"@[a-zA-Z0-9-]{1,25}_[a-zA-Z0-9_-]{1,25}";
/// `LOWER_CASE_WORD` (`GermanSpellerRule.java` line 101).
pub(super) const LOWER_CASE_WORD: &str = r"[a-zöäü]-.+";
/// `SPECIAL_CASE` (`GermanSpellerRule.java` line 102).
pub(super) const SPECIAL_CASE: &str = r".{3,25}(tum|ing|ling|heit|keit|schaft|ung|ion|tät|at|um)";
/// `SPECIAL_CASE_WITH_S` (`GermanSpellerRule.java` line 103).
pub(super) const SPECIAL_CASE_WITH_S: &str =
    r".{3,25}(tum|ing|ling|heit|keit|schaft|ung|ion|tät|at|um)s";
/// `SPECIAL_CASE_THIRD` (`GermanSpellerRule.java` line 130).
pub(super) const SPECIAL_CASE_THIRD: &str = r"[A-ZÖÄÜ][a-zöäüß]{2,}(ei|öl)$";
/// `DIRECTION` (`GermanSpellerRule.java` line 133).
pub(super) const DIRECTION: &str = r"nord|ost|süd|west";
/// `WOCHENTAGE` (`GermanSpellerRule.java` line 134).
pub(super) const WOCHENTAGE: &str = r"Montag|Dienstag|Mittwoch|Donnerstag|Freitag|Samstag|Sonntag";
/// `WOCHENTAGE_S` (`GermanSpellerRule.java` line 135).
pub(super) const WOCHENTAGE_S: &str =
    r"(Montag|Dienstag|Mittwoch|Donnerstag|Freitag|Samstag|Sonntag)s";
/// `CAMEL_CASE` (`GermanSpellerRule.java` line 136).
pub(super) const CAMEL_CASE: &str = r".*(\p{Ll}\p{Lu}|\p{Lu}{2,}\p{Ll}).*";
/// `COMPOUND_TYPOS` (`GermanSpellerRule.java` line 137).
pub(super) const COMPOUND_TYPOS: &str =
    r"([Ee]mail|[Ii]reland|[Kk]reissaal|[Mm]akeup|[Ss]tandart).*";
/// `COMPOUND_END_TYPOS` (`GermanSpellerRule.java` line 138).
pub(super) const COMPOUND_END_TYPOS: &str = r".*(gruße|schaf(s|en)?)$";
/// `INFIX_S_SUFFIXES` (`GermanSpellerRule.java` line 139).
pub(super) const INFIX_S_SUFFIXES: &str = r".*(heit|(s|[^c]t|x)ion|ität|keit|ling|ung|schaft|tum)$";
/// `WECHSELINFIX` (`GermanSpellerRule.java` line 140).
pub(super) const WECHSELINFIX: &str =
    r"(arbeit|dienstag|donnerstag|freitag|montag|mittwoch|link|recht|samstag|sonntag|verband)s?";
/// `CONFUSED_PREFIXES` (`GermanSpellerRule.java` line 141).
pub(super) const CONFUSED_PREFIXES: &str = r"bach|bade?|wi(e)?der";
/// `NEEDS_TO_BE_PLURAL` (`GermanSpellerRule.java` line 142).
pub(super) const NEEDS_TO_BE_PLURAL: &str = r"absolvent(in)?|adressat|aktie|antenne|apache|arbeitnehmer(in)?|ärztin|assistent(in)?|astronom(in)?|asylant(in)?|autor(in)?|azteke|bakterie|ballade|bauer|billion|bisexuelle|blume|bonze|börse|bot(e|in)|buche|bürg(e|in)|bürokrat(in)?|chrysantheme|dän(e|in)?|debatte|debitor(in)?|decke|diakon(in)?|diktator(in)?|direktor(in)?|doktorand(in)?|domäne|dozent(in)?|drohne|druid(e|in)?|düne|ehre|eibe|elefant|elektron|ellipse|emittent(in)?|elfe|elle|enge|erbse|eremit|erde|erste|esche|exot(e|in)?|expert(e|in)?|extremist(in)?|fabrikant(in)?|falke|fassade|farbe|fasan|favorit(in)?|felge|ferien|figur|fluor|frage|franz(ose|ösin)|frau|frisur|förde|galle|gatt(e|in)?|gerät|gepard|gezeit|gigant|gilde|göttin|griech(e|in)?|halt|heid(e|in)?|herde|historie|hölle|höhle|hose|hugenott(e|in)?|hund|hündin|immigrant(in)?|investor(in)?|irokes(e|in)|islamist(in)?|jesuit(in)?|jungfer|jungfrau|junggesell(e|in)|juror(in)?|kadett|kante|kaskade|kathode|katholik(in)?|katze|kette|kid|klasse|kirche|klaue|klient(in)?|klinge|knappe|koeffizient|kojote|komet|kommentator(in)?|komödie|kompliz(e|in)|konkurrent(in)?|konfirmand(in)?|konsonant|kontrahent(in)?|krake|kralle|kranke|krähe|kraut|krippe|kurd(e|in)|kuriosität|kurve|kusine|küste|laie|laterne|laute|legende|lehne|leise|lektor(in)?|leopard|lerche|leserin|lieferant(in)?|lippe|loge|lotse|länge|läuse|löwe|lücke|luke|made|mädel|maske|maßnahme|matriarchin|menge|mensch|metapher|methode|metropole|miene|miete|migrant(in)?|million|mitte|maus|moderator(in)?|monarch(in)?|mongol(e|in)|mormone|mücke|mühle|musikant(in)?|mysterium|nerv|niederlage|nixe|nonne|note|obdachlose|ode|organist|panne|papagei|parzelle|pastor(in)?|pate|patient|patriarch(in)?|petze|pfadfinderin|pfanne|pfaffe|pfau|pfeife|platte|polle|pomade|pomeranze|posse|praktikant(in)?|prinz(essin)?|prise|produzent(in)?|prominente|prophet(in)?|prototyp|prälat|psychopath(in)?|puppe|pädophile|pygmäe|rabe|radikale|rakete|rampe|ranke|rassist(in)?|rate|raupe|rendite|repressalie|rest|riese|rinde|rind|robbe|robe|romanist|rose|ross|route|nummer|runde|russ(e|in)?|röhre|rübe|salbe|schabe|schale|scheide|schelle|schenke|schere|sphäre|dicke|kröte|schauspielerin|schimpans(e|in)|schlampe|schlange|schluchte|schmiere|schnake|schnalle|schneide|schnelle|schokolade|schotte|schurke|schwabe|schwalbe|schwede|schwule|seele|seide|seite|senator(in)?|serb(e|in)?|serie|silbe|skulptur|sonne|sorge|sorte|spanne|sparte|spatz|sperre|spitze|sproße|spule|stalaktit|steppe|straße|streife|studie|stunde|stütze|tabelle|therapeut(in)?|tinte|tote|toilette|torte|traube|treffe|treppe|truhe|träne|tunte|tüte|tyrann|urne|utensil|vandal(e|in)|vasall(in)?|vene|versicherte|verwandte|veteran(in)?|virtuose|vorname|waffe|wanne|ware|watte|wehe|welle|welpe|wiese|wirtin|zar(in)?|zentrum|zutat";
/// `SUBNOMPLUFEM_EXCEPTIONS` (`GermanSpellerRule.java` line 143).
pub(super) const SUBNOMPLUFEM_EXCEPTIONS: &str = r".+(atie|lyse|metrie|sophie|omie)|absage|accessoire|allergie|analogie|anästhesie|anatomie|anomalie|archäologie|aufnahme|balance|barriere|batterie|creme|deponie|dürre|einlage|energie|folklore|franchise|gemeinde|glu[ck]ose|gülle|hanse|hefe|hirse|infanterie|kolonie|kontrolle|lounge|massage|mathe|melodie|nässe|parfümerie|pharmazie|pflege|pipeline|poesie|psychotherapie|regie|renaissance|säure|single|sprache|spree|stärke|suche|teilnahme|theorie|therapie|vanille|wiederaufnahme|wende";
/// `CITIES_EXCEPTIONS` (`GermanSpellerRule.java` line 144).
pub(super) const CITIES_EXCEPTIONS: &str = r"bahnhof|flughafen|haupt";
/// `INVALID_COMP_PART_1` (`GermanSpellerRule.java` line 145).
pub(super) const INVALID_COMP_PART_1: &str = r"adresse|ahmen|kamp|kontrolle|leuchte|norden|osten|perspektive|schule|sprache|stelle|suche|süden|westen";
/// `INVALID_COMP_PART_2` (`GermanSpellerRule.java` line 146).
pub(super) const INVALID_COMP_PART_2: &str = r"kamp";
/// `SUBINF_SINGULAR_OBJECT` (`GermanSpellerRule.java` line 147).
pub(super) const SUBINF_SINGULAR_OBJECT: &str = r"putzen|rauchen|sein|spielen";
/// `ARBEIT_COMP` (`GermanSpellerRule.java` line 148).
pub(super) const ARBEIT_COMP: &str = r"(gebe|nehme)(r(s|n|innen|in)?|nde[mnr]?)";
/// `BACH_COMP` (`GermanSpellerRule.java` line 149).
pub(super) const BACH_COMP: &str =
    r"aue|bett|biograph(ie|in)?|chor|forelle|gesellschaft|kantate|lauf|niederung|stelze|tal|verein";
/// `BAD_COMP` (`GermanSpellerRule.java` line 150).
pub(super) const BAD_COMP: &str = r"accessoire|architektur|besitzer(in)?|design|eintritt|fenster|größe|grund|kollektion|konzept|lösung|maß|möbel|nutzer(in)?|regal|spezialist(in)?|spiegel|straße|tür|utensil";
/// `LINK_COMP` (`GermanSpellerRule.java` line 151).
pub(super) const LINK_COMP: &str = r"element|inhalt|liste|portal|text|titel|tracking|verzeichnis";
/// `LINKS_COMP` (`GermanSpellerRule.java` line 152).
pub(super) const LINKS_COMP: &str = r"abbieger(in)?|abweichler(in)?|anwalt|anwältin|anwaltschaft|ausfall|auslage|ausleger(in)?|au(ss|ß)en|bündnis|drall|drehung|extremer?|extremis(t|tin|mus)|faschis(t|tin|mus)|fraktion|galopp|gewinde|händ(er|erin|igkeit)|hörnchen|innen|intellektueller?|katholizis(t|tin|mus)|koalition|konter|kurs|kurve|lastigkeit|lenker|nationalis(t|tin|mus)|opposition|orientierung|partei|populis(t|tin|mus)|radikal(e|er|ismus|ist|istin)|regierung|ruck|rutsch|schnitt|schuss|schwenk(ung)?|sektierer(in)?|steuerung|terror(t|tin|ismus)|verbinder(in)?|verkehr|wendung|wichser";
/// `PERSON_SUFFIXES` (`GermanSpellerRule.java` line 153).
pub(super) const PERSON_SUFFIXES: &str = r".+([dlt]ant(in)?|arch(in)?|graf(in)?|gog(e|in)|([bdfghnoptuvxyz]|he|([inrt]a|o)(l)|(for|ga|i)m|[^f]r)(ist)(in)?|krat(in)?|man(e|in)|naut(in)?|olog(e|in)|(d|[pt]i|r)ent(in)?|seur(in)?|soph(in)?|tit(in)?|.+[^b]urg(in)?)$";
/// `RECHT_COMP` (`GermanSpellerRule.java` line 154).
pub(super) const RECHT_COMP: &str = r"bank|eck|fertigung|gläubigkeit|haber|haberei|leitung|losigkeit|mäßigkeit|winkligkeit|zeitigkeit";
/// `RECHTS_COMP` (`GermanSpellerRule.java` line 155).
pub(super) const RECHTS_COMP: &str = r"abbieger(in)?|abteilung|akt|akte|angelegenheit|ansicht|anspruch|anwalt|anwalts|anwaltschaft|anwendung|anwältin|auffassung|aufsicht|auskunft|ausleger(in)?|ausschuss|au(ss|ß)en|begehren|begriff|behelf|beistand|berater|beratung|bereich|beschwerde|beugung|beziehung|brecher|bruch|dienst|drall|durchsetzung|empfinden|entwicklung|setzung|experte|experten|extremer?|extremis(t|tin|mus)|fall|fehler|folge|form|fortbildung|frage|fähigkeit|gebiet|gebieten|gelehrte|gelehrter|geschichte|geschäft|gewinde|gleichheit|grund|grundlage|grundsatz|gründen|gut|gutachten|gültigkeit|güter|handlung|hilfe|händ(er|erin|igkeit)|hängigkeit|inhaber|institut|katholizis(t|tin|mus)|klick|konformität|kraft|kreis|kurve|lage|lastigkeit|lehre|lenker|medizin|mediziner|meinung|missbrauch|mittel|mitteln|mängel|nachfolge|nachfolger|nachfolgerin|nationalis(t|tin|mus)|natur|norm|ordnung|persönlichkeit|pflege|pfleger|pflicht|philosophie|politik|populis(t|tin|mus)|position|praxis|problem|quelle|radikal(e|er|ismus|ist|istin)|rahmen|rat|ratgeber(in)?|ruck|rutsch|sache|sachen|satz|schutz|sicherheit|sinn|sprache|soziologie|sprechung|staat|staatlichkeit|stand|status|stellung|streit|streitigkeit|system|terroris(t|tin|ismus)|texte|texter|thema|theorie|tipp|titel|träger|unsicherheit|verfolgung|vergleichung|verhältnis|verkehr|verletzung|verletzungen|verordnung|verstoß|verständnis|verteidiger|verteidigung|vertreter|vertretung|vorschrift|wahl|weg|wesen|widrigkeit|wirksamkeit|wirkung|wissenschaft|wissenschaften|wissenschaftler|zug|änderung";
/// `VERBAND_COMP` (`GermanSpellerRule.java` line 156).
pub(super) const VERBAND_COMP: &str =
    r"klammer|kasten|kiste|mull|material|päckchen|platz|raum|schere|zeug|zimmer";
/// `VERBANDS_COMP` (`GermanSpellerRule.java` line 157).
pub(super) const VERBANDS_COMP: &str = r"chef(in)?|flug|funktionär(in)?|kasse|klage|leben|leitung|leiter(in)?|ligist(in)|material|päckchen|präsident(in)?|presse|spiel|vertreter(in)|vorsitzender?|vorstand|wechsel|zeichen|zeit(schrift|ung)";
/// `WIDER_COMP` (`GermanSpellerRule.java` line 158).
pub(super) const WIDER_COMP: &str =
    r"glanz|hall|haken|klage|klang|lager|rechtliche|ruf|spiel|spruch|sehen|stand|streit|wille";
/// `WOCHENTAG_COMP` (`GermanSpellerRule.java` line 159).
pub(super) const WOCHENTAG_COMP: &str = r"abend|mittag|morgen|nachmittag|vormittag";
/// `POTENTIAL_BINNEN_I` (`GermanSpellerRule.java` line 161).
pub(super) const POTENTIAL_BINNEN_I: &str = r".*((?<=(\w))In).*";
/// `GENDER_NEUTRAL_SPECIAL_CHRS_SIN` (`GermanSpellerRule.java` line 162).
pub(super) const GENDER_NEUTRAL_SPECIAL_CHRS_SIN: &str = r".*[\*:_/]in$";
/// `GENDER_NEUTRAL_SPECIAL_CHRS_PLU` (`GermanSpellerRule.java` line 163).
pub(super) const GENDER_NEUTRAL_SPECIAL_CHRS_PLU: &str = r".*[\*:_/]in.+";
/// `GENDER_NEUTRAL_SLASH_HYPHEN` (`GermanSpellerRule.java` line 164).
pub(super) const GENDER_NEUTRAL_SLASH_HYPHEN: &str = r".*/-in.+";
/// `GENDER_STAR` (`GermanSpellerRule.java` line 165).
pub(super) const GENDER_STAR: &str = r"((?<=(\w))In|[\*:_]in|/-in)";
/// `GENDER2_STAR2` (`GermanSpellerRule.java` line 166).
pub(super) const GENDER2_STAR2: &str = r".*((?<=(\w))In|[\*:_]in|/-in).*";
/// `WECHSELNUMERUS` (`GermanSpellerRule.java` line 168).
pub(super) const WECHSELNUMERUS: &str = r"wort|welt";
/// `WELTEN_COMP` (`GermanSpellerRule.java` line 169).
pub(super) const WELTEN_COMP: &str = r"Brand|Bummler(in)?|Drama|Wende";
/// `WOERTER_COMP` (`GermanSpellerRule.java` line 170).
pub(super) const WOERTER_COMP: &str = r"Buch|Liste|Verzeichnis";

/// `PREVENT_SUGGESTION_PATTERNS` (`GermanSpellerRule.java` lines 1675-1698).
pub(super) const PREVENT_SUGGESTIONS: [&str; 21] = [
    r".*(Majonäse|Bravur|Anschovis|Belkanto|Campagne|Frotté|Grisli|Jockei|Joga|Kalvinismus|Kanossa|Kargo|Ketschup|Kollier|Kommunikee|Masurka|Negligee|Nessessär|Poulard|Varietee|Wandalismus|kalvinist|[Ff]ick).*",
    r".+[*_:]in",
    r".+[*_:]innen",
    r".+\szigste[srnm]?",
    r"[\wöäüÖÄÜß]+ [a-zöäüß]-[\wöäüÖÄÜß]+",
    r"[\wöäüÖÄÜß]+- [\wöäüÖÄÜß]+",
    r"[A-ZÄÖÜ][a-zäöüß]+-[a-zäöüß]+-[a-zäöüß]+",
    r"[A-ZÄÖÜ][a-zäöüß]+- [a-zäöüßA-ZÄÖÜ\-]+",
    r"[A-ZÄÖÜa-zäöüß\-]+ [a-zäöüßA-ZÄÖÜ]-[a-zäöüßA-ZÄÖÜ\-]+",
    r"[A-ZÄÖÜa-zäöüß\-]+ [a-zäöüß\-]+-[A-ZÄÖÜ][a-zäöüß\-]+",
    r"[\wöäüÖÄÜß]+ -[\wöäüÖÄÜß]+",
    r"[A-ZÄÖÜa-zäöüß\-]+\.[A-ZÄÖÜa-zäöüß][A-ZÄÖÜa-zäöüß\-]+",
    r"[A-ZÄÖÜa-zäöüß\-]+\.\-[a-zäöüß\-]+",
    r"[a-zöäüß]{3,20} [A-ZÄÖÜ][a-zäöüß]{2,20}liche[rnsm]",
    r"[A-ZÄÖÜ][a-zäöüß]{2,20}-[a-zäöüß]{2,20}-",
    r"[a-zäöüß]{3,20}-[A-ZÄÖÜ][a-zäöüß\-]{2,20}",
    r"[a-zäöüß]{3,20}-[A-ZÄÖÜ\-]{2,20}",
    r"([skdm]?ein|viel|sitz|sing|web|hör|woh[nl]|kehr|adel|elektiv|wert|wein|wund|wurm|wand|weg|wett|gen|hei[lm]|kenn|vo[rnm]|fein|zu[rm]?|fehl|bei|peil|eckt?|mit|die|das|ehe|für|nur|eure[rn]?|unse?re?|e[sr]|fahr|bar|fern|warn|filz|oft|fort|bot|vote|käse|we[rnm]|was|gie(ss|ß)|haut|band|heiz|merk|mehr|z[äa]hl|knie|zie[lr]|braut|brat|park|reiz|wa[rs]|wo|ma(ß|ss)|kleb|gabel|brat|rast|rang|lesen?|arm|de[rnms]|sämig|sucht?|sägen?|steh|bahn|off|uff|auf|aß|also|anno|dank|back(en?)?|bl[oi]ck|fang|klär|macht?|haken?|[lw]agen?|messe?|bad(en?)?|pack|km|ecken?|bis|tauche?|tr?age?|segeln?|stei[lg]|stahl|da(nn)?|häng(en?)?[bt]oten?|plus|tat|lade?|tasten?|druck|fach|fragen?|lern|mag|facto|magre|bald|bau(en?)?|ich|sei[dtln]|gang|angeln?|[wl]ach|bist|[ge]ilt|warten?|turn|härten?|hold|[hg]alt|holt|angle|angab|ankam|anale?)-[A-ZÄÖÜa-zäöüß\-]+",
    r".+-(gen|tu[etn]|l?ehrt?(en?)?|[fv]iele?n?|gärt?en?|igeln?|nein|ja|d?rum|erb(en?)?|vo[rnm]|vors|hat|gab(en)?|gabs?|gibt|km|geb(en?)?|nu[nr]|gay|kalt(e[snr]?)?|la[gd](en?)?|man|rängen?|nässen?|angle|angeln?|angst|stur(en?)?|oft|wo|wann|was|wer|mengen?|spie(ß|ss)en?|adeln?|näht?en?|ob|beide[rn]?|gärten|zweiten?|hütt?en?|kehrt?en?|h?orten?|messen?|tr[ea]u|trüb|trüben?|senden?|gr[uo]b|feinden?|wie|käsen?|ih[rmn](e[srnm]?)?|grau|trug(en?)?|weil|dass|sein?|zucken?|kanten?|s?ich|getan|hält|bald|ärgern?|fächern?|wart?(en?)?|leid|weit(e[snr]?)?|weiden?|ruf(en?)?|min|im|bin|zicken?|jo|siegeln?|[ao]ha|ganz|zäh|jäh|gehen?|ga[br]|kam|sah|[sr]itzen|kann|mit|ohne|ist|so|war|da[rh]in|über|unter|doof|bis|sie|er|aalen?|[lb]aden?|raten?|die|mit|bis|d[ea]s|eifern?|acker[tn]?|z[iu]cken?|j[oe]|jäh|haha|gerät|[wrbfk]etten?|tja|je|kau|nach|haben?|hab|gaga|kicken?|kick|heil|heilen?|altern?|wänden?|wert(e[rsnm]?)?|werben?|zoom|genug|gehen?|ums?|und|oder|[sn]ah|ha|de[mnsr]|sü(ß|ss)|ringen?|dingen?|seil|au[fs]|gurten?|munden?|eigen|wenden?|regen?|b?rechen?|legen?|fächern?|leger|g[ia]lt|heim|heimen?|[mksdw]?ein|[mksdw]?einen?|erden?|ändern?|ernten?|bänden?|ästen?|arten?|kanten?|eichen?|unken?|wunden?|kunden?|runden?|regeln?|kegeln?|krähen?|zechen?|mähen?|ehren?|ehen?|enden?|eng(e[srn]?)?|gut(e[srn]?)?|zielt?(en?)?|spielt?(en?)?|ätzt?(en?)?|riegeln?|segeln?|engt?|engen?|angeln?|kochen?|[lk]ehren?|festen?|essen?|steuern?|ekeln?|irren?|cum|de|da|du|raus|rein|dort|knien?|hin|zu[rm]?|ritten?|riss|rissen?|[tr]ast(en?)?|rasseln?|hieb|wässern?|putz|hängen?|zinken?|a[bnm]|bisher|schöne?|solo|haken?|dr[üu]ck(en?|tot)?|huren?|pries|hupen?|hüllen?|lang|joa|sei[dt]|weist|üben?|ufern?|iss|steck(en?)?|fort|mal|aal|darf|halt(en?)?|eifern?|van|guck(en?|t)?|ganze?|acht(en?)?|auch|solo|[zs]og|lagern?|baggern?|au|haut?|als|uns|bei[m]?|[dm]ir|dich|uni|ergo|eich(en?)?|spick(en?)?|e[rs]|spielt?|we[hg]|wart|wi[rl]d|neue[rns]?|mithin|tags?|eine[snmr]?|wiesen?|rei[sz]en?|wei[sh]en?|siegen?|sag(en?)?|sitzen?|tagen?|all(en?)?|zahlen?|rügen?|ruhen?|bar|hüben?|hick|arm|armen?|plan(en?)?|[fpl]assen?|per|reg|rinnen?|bringen?|öl(en?)?|alt(en?)?|elf(en?)?|kp|ward|apart|wer[dkt](en?)?|weis(en?)?|sind|mm|wand|wir|licht(en)?|lügen?|loch(en?)?|übel|peu|[wtm]isch(en?)?|fein(e[rns]?)?|a(ß|ss)|mol|neu(en?)?|[dm]ich|rang|obe[nr]|übe[nl]?|maxi?|hart(en?)?|hexen?|ab|zück(en?)?|zurück|köpf(en?)?|band(en?)?|schafft?en?|schalt?en?|giften?|sieben?|seil(en?)?|wehen?|sehen?|s[it]?eht?|stocken?|red|rät|ma(ß|ss)|schämen?|innen?|karren?|wer[tf]en?|werft|loch(en?)?|logen?|gossen?|steil(en?)?|fr?isch(en?)?|d[ea]nn|zelt(en?)?|luv|kauf(en?)?|lasch(en?)?|bei(ß|ss)(en?)?|leihen?|leid(en?)?|[drsl]icht(en?)?|opfern?|[wz]äh[mln]en?|wär(en?)?|À|à|fugen?|la[xs]|zahl(en?)?|[rf]all(en?)?|wichs(en?)?|sog(en?)?|alias|glich(en?)?|würd(en?)?|wärm(en?)?|[rhg]eiz(en?)?|stieren?|teils?|trotz|fahr(en?)?|b[oa]u?[dt](en?)?|kl[öo]n(en?)?|paar|park(en?)?|last|landen?|alle[rnms]?|ad|l[äa]u[ft](en?)?|[ws]äg(en?)?|pasch(en?)?|kehl(en?)?|wohl(en?)?|flucht?(en?)?|zeit|rasa|selben?|mehr(en?)?|gabeln?|ordern?|[cw]ach(en?)?|arg(en?)?|brauch(en?)?|hauch(en?)?|[ms]a(ß|ss)(en?)?|mm?h|zart(e[snmr]?)?|ehrt?(en?)?|de[rn]en|ähm?|hui|hmm?|al|für|[bl]au(en?)?|[lr]ahm(en?)?|[bs]uch(en?)?|[wv]ag(en?)?|[tl]os(en?)?|les(en?)?|str?ahl(en?)?|zäh[mn]t?(en?)?|fest(e[rsnm]?)?|folgt?(en?)?|f[aä]llt?(en?)?|[tr]oll(en?)?|[mf]üllt?(en?)?|[rl]eit(en?)?|ras(en?)?|hall(en?)?|well(en?)?|fra(ß|ss)(en)?|tat(en)?|pah|buh(en?)?|bäh|hör(en?)?|holz(en?)?|reif(e[rsmn]?)?|litt|fort(an)?|härten?|welche[rnsm]?|wegen|fach(en?)?|bog(en?)?|foul(en?)?|löst?(en?)?|lots(en?)?|falls|[bwh][ua]ldige[rsn]?|(st)?reift?(en?)?|t?rei[bh](en?)?|[rb]ück(en?)?|wett(en?)?|t[oü]t(en?)?|[ft]est(en?)?|h[aä]ut(en?)?|knall(en?)?|[dk]ämpft?(en?)?|hört?(en?)?|patt(en?)?|[tw]ollt?en?|[km]g|[bkps]ack(en?)?|[lf]an?d(en?)?|seifen?|tabu|heft(en?)?|forma?|knall(en?)?|[lm]?acht?(en)?|boot(en?)?|lach(en?)?|[hb]i?eb(en?)?|tut(en?)?|tr?öt(e[tn]?)?|[sp]ackt?(en?)?|[klnrd]?eckt?(en?)?|beut(en?)?|top|st?att(en?)?|dien(en?)?|[hl]ieb(en?)?|sät|satt(en?)?|droh(en?)?|[sr]äum(en?)?|zeugt?(en?)?|reu(en?)?|nies(en?)?|[gzf]eigt?(en?)?|gie(ß|ss)(en?)?|sichern?|zog(en?)?|schert?(en?)?|s[tp]r?ickt?(en?)?|seicht(e[srn]?)?|(be)?sorgt?(en?)?|ehelich(en?)?|link(en?)?|wein(en?)?|r?echt|orangen?|blick(en?)?|kling(en?)?|übrig(en?)?|klick(en?)?)",
    r"[A-ZÖÄÜa-zöäüß] .+",
    r".+ [a-zöäüßA-ZÖÄÜ]",
];

/// The endings `acceptSuggestion` refuses (`GermanSpellerRule.java` line 1960 on).
pub(super) const REFUSED_ENDS: [&str; 21] = [
    "roulett",
    "-s",
    " de",
    " en",
    " Artigen",
    " Artige",
    " artigen",
    " artiges",
    " artiger",
    " artige",
    " artig",
    " gen",
    " ehe",
    " ende",
    " enden",
    " enge",
    " förmig",
    " förmige",
    " förmigen",
    " förmiger",
    " förmiges",
];

/// The starts `acceptSuggestion` refuses (`GermanSpellerRule.java` line 1960 on).
pub(super) const REFUSED_STARTS: [&str; 2] = ["Doppel ", "Kombi "];

/// `HunspellRule.commonGermanWords` (`HunspellRule.java` line 79).
pub(super) const COMMON_GERMAN_WORDS: &[&str] = &[
    "-", "das", "sein", "mein", "meine", "meinen", "meines", "meiner", "haben", "kein", "keine",
    "keinen", "keinem", "keines", "keiner", "ein", "eines", "eins", "einen", "einem", "eine",
    "einer", "rund", "sehr", "mach", "noch", "nein", "ja", "hallo", "hi", "das", "die", "der",
    "den", "dem", "des", "nacht", "diesen", "dieser", "dies", "dieses", "diesem", "zum", "zur",
    "beim", "noch", "nichts", "aufs", "aufm", "aufn", "ausn", "ausm", "aus", "fürs", "für",
    "osten", "rein", "raus", "namen", "shippen", "amt", "wir",
];

/// `CommonFileTypes.COMMON_FILE_TYPES` (`CommonFileTypes.java` line 30).
pub(super) const COMMON_FILE_TYPES: &[&str] = &[
    "jpeg", "jpg", "gif", "png", "bmp", "svg", "ai", "sketch", "ico", "ps", "psd", "tiff", "tif",
    "mp3", "wav", "midi", "mid", "aif", "mpa", "ogg", "wma", "wpl", "cda", "7z", "arj", "deb",
    "pkg", "plist", "rar", "rpm", "tar.gz", "tar", "zip", "bin", "dmg", "iso", "toast", "vcd",
    "csv", "dat", "db", "log", "mdb", "sav", "sql", "xml", "apk", "bat", "cgi", "com", "exe",
    "gadget", "jar", "py", "js", "jsx", "json", "wsf", "ts", "tsx", "fnt", "fon", "otf", "ttf",
    "woff", "woff2", "rb", "java", "php", "html", "asp", "aspx", "cer", "cfm", "cgi", "pl", "css",
    "scss", "htm", "jsp", "part", "rss", "xhtml", "key", "odp", "pps", "ppt", "pptx", "class",
    "cpp", "cs", "h", "sh", "swift", "vb", "ods", "odt", "xlr", "xls", "xlsx", "xlt", "xltx",
    "bak", "cab", "cfg", "cpl", "cur", "dll", "dmp", "msi", "ini", "tmp", "3g2", "3gp", "avi",
    "flv", "h264", "m4v", "mkv", "mov", "mp4", "mpg", "mpeg", "rm", "swf", "vob", "wmv", "doc",
    "docx", "dot", "dotx", "pdf", "rtf", "srx", "text", "tex", "wks", "wps", "wpd", "txt", "yaml",
    "yml", "csl", "md", "adm", "webm", "webp",
];
