//! English inflection lookup for local subtitle searches and Skill patterns.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Irregular inflected forms mapped to their base lemma(s).
/// Ambiguous forms (e.g. `lay` -> `lie`/`lay`, `found` -> `find`/`found`) list
/// the irregular lemma while `lemma_candidates` always keeps the surface word.
const IRREGULAR_PAIRS: &[(&str, &str)] = &[
    // be / have / do / modals
    ("am", "be"),
    ("is", "be"),
    ("are", "be"),
    ("was", "be"),
    ("were", "be"),
    ("been", "be"),
    ("being", "be"),
    ("has", "have"),
    ("had", "have"),
    ("having", "have"),
    ("does", "do"),
    ("did", "do"),
    ("done", "do"),
    ("doing", "do"),
    // core irregular verbs (A-Z)
    ("arose", "arise"),
    ("arisen", "arise"),
    ("awoke", "awake"),
    ("awoken", "awake"),
    ("bore", "bear"),
    ("borne", "bear"),
    ("born", "bear"),
    ("beaten", "beat"),
    ("became", "become"),
    ("began", "begin"),
    ("begun", "begin"),
    ("bent", "bend"),
    ("bound", "bind"),
    ("bit", "bite"),
    ("bitten", "bite"),
    ("bled", "bleed"),
    ("blew", "blow"),
    ("blown", "blow"),
    ("broke", "break"),
    ("broken", "break"),
    ("bred", "breed"),
    ("brought", "bring"),
    ("built", "build"),
    ("burnt", "burn"),
    ("bought", "buy"),
    ("caught", "catch"),
    ("chose", "choose"),
    ("chosen", "choose"),
    ("clung", "cling"),
    ("came", "come"),
    ("crept", "creep"),
    ("dealt", "deal"),
    ("dug", "dig"),
    ("dove", "dive"),
    ("drew", "draw"),
    ("drawn", "draw"),
    ("dreamt", "dream"),
    ("drank", "drink"),
    ("drunk", "drink"),
    ("drove", "drive"),
    ("driven", "drive"),
    ("ate", "eat"),
    ("eaten", "eat"),
    ("fell", "fall"),
    ("fallen", "fall"),
    ("fed", "feed"),
    ("felt", "feel"),
    ("fought", "fight"),
    ("found", "find"),
    ("fled", "flee"),
    ("flung", "fling"),
    ("flew", "fly"),
    ("flown", "fly"),
    ("forbade", "forbid"),
    ("forbidden", "forbid"),
    ("forgot", "forget"),
    ("forgotten", "forget"),
    ("forgave", "forgive"),
    ("forgiven", "forgive"),
    ("froze", "freeze"),
    ("frozen", "freeze"),
    ("got", "get"),
    ("gotten", "get"),
    ("gave", "give"),
    ("given", "give"),
    ("goes", "go"),
    ("went", "go"),
    ("gone", "go"),
    ("ground", "grind"),
    ("grew", "grow"),
    ("grown", "grow"),
    ("hung", "hang"),
    ("heard", "hear"),
    ("hid", "hide"),
    ("hidden", "hide"),
    ("held", "hold"),
    ("kept", "keep"),
    ("knelt", "kneel"),
    ("knew", "know"),
    ("known", "know"),
    ("laid", "lay"),
    ("led", "lead"),
    ("leant", "lean"),
    ("leapt", "leap"),
    ("learnt", "learn"),
    ("left", "leave"),
    ("lent", "lend"),
    ("lay", "lie"),
    ("lain", "lie"),
    ("lit", "light"),
    ("lost", "lose"),
    ("made", "make"),
    ("meant", "mean"),
    ("met", "meet"),
    ("mistook", "mistake"),
    ("mistaken", "mistake"),
    ("misunderstood", "misunderstand"),
    ("overcame", "overcome"),
    ("overtook", "overtake"),
    ("overtaken", "overtake"),
    ("paid", "pay"),
    ("proven", "prove"),
    ("rode", "ride"),
    ("ridden", "ride"),
    ("rang", "ring"),
    ("rung", "ring"),
    ("rose", "rise"),
    ("risen", "rise"),
    ("ran", "run"),
    ("said", "say"),
    ("saw", "see"),
    ("seen", "see"),
    ("sought", "seek"),
    ("sold", "sell"),
    ("sent", "send"),
    ("sewn", "sew"),
    ("shook", "shake"),
    ("shaken", "shake"),
    ("shone", "shine"),
    ("shot", "shoot"),
    ("shown", "show"),
    ("shrank", "shrink"),
    ("shrunk", "shrink"),
    ("sang", "sing"),
    ("sung", "sing"),
    ("sank", "sink"),
    ("sunk", "sink"),
    ("sat", "sit"),
    ("slept", "sleep"),
    ("slid", "slide"),
    ("smelt", "smell"),
    ("sown", "sow"),
    ("spoke", "speak"),
    ("spoken", "speak"),
    ("spelt", "spell"),
    ("spent", "spend"),
    ("spilt", "spill"),
    ("spun", "spin"),
    ("spat", "spit"),
    ("spoilt", "spoil"),
    ("sprang", "spring"),
    ("sprung", "spring"),
    ("stood", "stand"),
    ("stole", "steal"),
    ("stolen", "steal"),
    ("stuck", "stick"),
    ("stung", "sting"),
    ("stank", "stink"),
    ("stunk", "stink"),
    ("strode", "stride"),
    ("strung", "string"),
    ("strove", "strive"),
    ("striven", "strive"),
    ("swore", "swear"),
    ("sworn", "swear"),
    ("swept", "sweep"),
    ("swollen", "swell"),
    ("swam", "swim"),
    ("swum", "swim"),
    ("swung", "swing"),
    ("took", "take"),
    ("taken", "take"),
    ("taught", "teach"),
    ("tore", "tear"),
    ("torn", "tear"),
    ("told", "tell"),
    ("thought", "think"),
    ("threw", "throw"),
    ("thrown", "throw"),
    ("trod", "tread"),
    ("trodden", "tread"),
    ("underwent", "undergo"),
    ("undergone", "undergo"),
    ("understood", "understand"),
    ("undertook", "undertake"),
    ("undertaken", "undertake"),
    ("woke", "wake"),
    ("woken", "wake"),
    ("wore", "wear"),
    ("worn", "wear"),
    ("wove", "weave"),
    ("woven", "weave"),
    ("wept", "weep"),
    ("won", "win"),
    ("wound", "wind"),
    ("withdrew", "withdraw"),
    ("withdrawn", "withdraw"),
    ("withheld", "withhold"),
    ("withstood", "withstand"),
    ("wrung", "wring"),
    ("wrote", "write"),
    ("written", "write"),
    // common irregular nouns / adjectives
    ("children", "child"),
    ("men", "man"),
    ("women", "woman"),
    ("people", "person"),
    ("feet", "foot"),
    ("teeth", "tooth"),
    ("mice", "mouse"),
    ("better", "good"),
    ("best", "good"),
    ("worse", "bad"),
    ("worst", "bad"),
];

fn irregular_map() -> &'static HashMap<&'static str, Vec<&'static str>> {
    static MAP: OnceLock<HashMap<&'static str, Vec<&'static str>>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map: HashMap<&'static str, Vec<&'static str>> =
            HashMap::with_capacity(IRREGULAR_PAIRS.len());
        for &(form, base) in IRREGULAR_PAIRS {
            let entry = map.entry(form).or_default();
            if !entry.contains(&base) {
                entry.push(base);
            }
        }
        map
    })
}

/// Distinguish irregular verb forms from productive suffix guesses and
/// the noun/adjective entries shared with the lexical matcher.
pub(crate) fn has_irregular_verb_lemma(word: &str) -> bool {
    !matches!(
        word,
        "children"
            | "men"
            | "women"
            | "people"
            | "feet"
            | "teeth"
            | "mice"
            | "better"
            | "best"
            | "worse"
            | "worst"
    ) && irregular_map().contains_key(word)
        && lemma_candidates(word).iter().any(|lemma| lemma != word)
}

fn push_unique(out: &mut Vec<String>, candidate: String) {
    if !candidate.is_empty() && !out.iter().any(|existing| existing == &candidate) {
        out.push(candidate);
    }
}

fn is_ascii_consonant(b: u8) -> bool {
    b.is_ascii_lowercase() && !matches!(b, b'a' | b'e' | b'i' | b'o' | b'u')
}

fn is_short_cvc_requiring_silent_e(stem: &str) -> bool {
    let bytes = stem.as_bytes();
    if bytes.len() == 3 {
        // Short CVC stems (`rat`, `car`, `hop`, `tap`) double their final
        // consonant before `-ed`/`-ing` (`ratted`, `hopped`), except `w/x/y`
        // (`fixed`, `bowed`). Without doubling, `rated` is `rate`, `caring` is
        // `care`, `hoped` is `hope`.
        let (a, b, c) = (bytes[0], bytes[1], bytes[2]);
        return is_ascii_consonant(a)
            && !is_ascii_consonant(b)
            && is_ascii_consonant(c)
            && !matches!(c, b'w' | b'x' | b'y');
    }
    if bytes.len() == 2 {
        // `used` -> `use` (not `us`), `aged` -> `age`, `iced` -> `ice`.
        let (a, b) = (bytes[0], bytes[1]);
        return !is_ascii_consonant(a) && is_ascii_consonant(b) && !matches!(b, b'w' | b'x' | b'y');
    }
    false
}

fn undouble_trailing_consonant(stem: &str) -> Option<String> {
    let bytes = stem.as_bytes();
    if bytes.len() >= 3 {
        let last = bytes[bytes.len() - 1];
        let prev = bytes[bytes.len() - 2];
        if last == prev
            && is_ascii_consonant(last)
            && !matches!(last, b'l' | b's' | b'z' | b'f' | b'w' | b'x' | b'y')
        {
            return Some(stem[..stem.len() - 1].to_string());
        }
        // Double `l` after a short vowel (e.g. `travelled`/`cancelled`)
        if last == b'l' && prev == b'l' && bytes.len() >= 4 {
            return Some(stem[..stem.len() - 1].to_string());
        }
    }
    None
}

/// Return lowercase candidate lemmas for a lowercase ASCII English word.
/// The surface form itself is always first; irregular and conservative regular
/// stems follow so matching is symmetric across inflections without heavy NLP
/// or noisy external tables.
pub(crate) fn lemma_candidates(word: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(4);
    if word.is_empty() {
        return out;
    }
    out.push(word.to_string());

    if !word.bytes().all(|b| b.is_ascii_lowercase()) {
        return out;
    }

    if let Some(bases) = irregular_map().get(word) {
        for &base in bases {
            push_unique(&mut out, base.to_string());
        }
    }

    // Do not strip suffixes from very short or closed-class words.
    if word.len() < 4
        || matches!(
            word,
            "this"
                | "that"
                | "thus"
                | "plus"
                | "less"
                | "pass"
                | "loss"
                | "mass"
                | "boss"
                | "miss"
                | "mess"
                | "kiss"
                | "toss"
                | "cross"
                | "class"
                | "glass"
                | "grass"
                | "press"
                | "dress"
                | "guess"
                | "stress"
                | "access"
                | "process"
                | "success"
                | "express"
                | "address"
                | "business"
                | "witness"
                | "series"
                | "species"
                | "news"
                | "lens"
                | "does"
                | "goes"
                | "was"
                | "has"
                | "his"
                | "its"
                | "ours"
                | "yours"
                | "theirs"
                | "during"
                | "nothing"
                | "something"
                | "anything"
                | "everything"
                | "morning"
                | "evening"
                | "spring"
                | "string"
                | "thing"
                | "bring"
                | "swing"
                | "king"
                | "ring"
                | "sing"
                | "wing"
                | "feed"
                | "need"
                | "seed"
                | "weed"
                | "speed"
                | "bleed"
                | "breed"
                | "indeed"
                | "shed"
                | "sled"
                | "fled"
                | "bred"
        )
    {
        return out;
    }

    // -ing / -ying
    if let Some(stem) = word.strip_suffix("ing")
        && stem.len() >= 2
    {
        if let Some(y_stem) = stem.strip_suffix('y')
            && !y_stem.is_empty()
        {
            // dying -> die, lying -> lie, tying -> tie
            push_unique(&mut out, format!("{y_stem}ie"));
        }
        if !is_short_cvc_requiring_silent_e(stem) {
            push_unique(&mut out, stem.to_string());
        }
        if let Some(undoubled) = undouble_trailing_consonant(stem) {
            push_unique(&mut out, undoubled);
        }
        // making -> make, taking -> take, caring -> care, using -> use
        if stem.len() >= 2 && is_ascii_consonant(stem.as_bytes()[stem.len() - 1]) {
            push_unique(&mut out, format!("{stem}e"));
        }
    }

    // -ied / -ed
    if let Some(stem) = word.strip_suffix("ied")
        && stem.len() >= 2
    {
        push_unique(&mut out, format!("{stem}y"));
    } else if let Some(stem) = word.strip_suffix("ed")
        && stem.len() >= 2
    {
        if !is_short_cvc_requiring_silent_e(stem) {
            push_unique(&mut out, stem.to_string());
        }
        if let Some(undoubled) = undouble_trailing_consonant(stem) {
            push_unique(&mut out, undoubled);
        }
        // rated -> rate, lived -> live, used -> use
        if is_ascii_consonant(stem.as_bytes()[stem.len() - 1]) {
            push_unique(&mut out, format!("{stem}e"));
        }
    }

    // -ies / -es / -s
    if let Some(stem) = word.strip_suffix("ies")
        && stem.len() >= 2
    {
        push_unique(&mut out, format!("{stem}y"));
    } else if let Some(stem) = word.strip_suffix("es")
        && stem.len() >= 2
    {
        if stem.ends_with('s') || stem.ends_with('z') {
            // `phrases` -> `phrase`, `uses` -> `use`, `sizes` -> `size`,
            // while also keeping `passes` -> `pass` / `focuses` -> `focus`.
            push_unique(&mut out, format!("{stem}e"));
            if stem.len() >= 3 {
                push_unique(&mut out, stem.to_string());
            }
        } else if stem.ends_with('x')
            || stem.ends_with("ch")
            || stem.ends_with("sh")
            || stem.ends_with('o')
        {
            push_unique(&mut out, stem.to_string());
        } else {
            // `takes` -> `take`, `makes` -> `make`, `moves` -> `move`
            push_unique(&mut out, format!("{stem}e"));
        }
    } else if let Some(stem) = word.strip_suffix('s')
        && stem.len() >= 3
        && !stem.ends_with('s')
        && !stem.ends_with('u')
        && !stem.ends_with('i')
    {
        push_unique(&mut out, stem.to_string());
    }

    out
}
