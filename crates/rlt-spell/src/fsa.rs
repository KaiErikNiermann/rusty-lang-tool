//! A morfologik FSA5 automaton built from a word list.
//!
//! `MorfologikMultiSpeller.getDictionary` (LT 6.8, `MorfologikMultiSpeller.java:311-325`) sorts the
//! plain-text words as bytes, builds an automaton with `FSABuilder` and reads it back as a
//! `Dictionary` with the binary dictionary's `.info` metadata. The speller only walks the automaton,
//! so any automaton accepting the same byte strings answers the same; this one is an unminimised
//! trie, which [`rlt_morfologik::Dictionary`] reads as an FSA5 file.
//!
//! Layout (morfologik's `FSA5`): an 8-byte header (`\fsa`, version 5, filler, annotation byte,
//! goto length), then arcs of one label byte and [`GTL`] little-endian goto bytes holding
//! `target << 3 | flags`. Node 0 is a dummy terminal arc and the node after it has one arc to the
//! root (`FSA5.getRootNode`); a target of 0 means the arc leads nowhere.

/// Bytes per goto field: addresses up to $2^{29}$.
const GTL: usize = 4;
const BIT_FINAL: u32 = 1;
const BIT_LAST: u32 = 2;

#[derive(Default)]
struct Node {
    /// `(label, final, child)`, sorted by label; `child` indexes `nodes`.
    arcs: Vec<(u8, bool, usize)>,
}

/// An FSA5 file accepting exactly `words` (which need not be sorted or unique). `None` for no
/// words, as Java's `getDictionary` returns no dictionary for an empty list (line 312).
pub(crate) fn build_fsa5(words: &[&[u8]]) -> Option<Vec<u8>> {
    let mut sorted: Vec<&[u8]> = words.iter().copied().filter(|w| !w.is_empty()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_unstable();
    sorted.dedup();
    let mut nodes = vec![Node::default()];
    for word in sorted {
        let mut node = 0;
        for (i, &label) in word.iter().enumerate() {
            let last = i + 1 == word.len();
            // Sorted input: a shared prefix always continues through the node's last arc.
            let existing = nodes[node]
                .arcs
                .last()
                .filter(|a| a.0 == label)
                .map(|a| a.2);
            let child = if let Some(child) = existing {
                child
            } else {
                nodes.push(Node::default());
                let child = nodes.len() - 1;
                nodes[node].arcs.push((label, false, child));
                child
            };
            if last {
                if let Some(arc) = nodes[node].arcs.last_mut() {
                    arc.1 = true;
                }
            }
            node = child;
        }
    }
    // Offsets: the dummy node and the epsilon node take one arc each, then every node with arcs.
    let arc_len = 1 + GTL;
    let mut offset = vec![0usize; nodes.len()];
    let mut next = 2 * arc_len;
    for (i, n) in nodes.iter().enumerate() {
        if !n.arcs.is_empty() {
            offset[i] = next;
            next += n.arcs.len() * arc_len;
        }
    }
    let mut out = Vec::with_capacity(8 + next);
    out.extend_from_slice(b"\\fsa");
    out.push(5);
    out.push(b'_');
    out.push(b'+');
    out.push(u8::try_from(GTL).ok()?);
    let mut arc = |label: u8, target: usize, flags: u32| -> Option<()> {
        let goto = (u32::try_from(target).ok()? << 3) | flags;
        out.push(label);
        out.extend_from_slice(&goto.to_le_bytes()[..GTL]);
        Some(())
    };
    arc(0, 0, BIT_LAST)?;
    arc(0, offset[0], BIT_LAST)?;
    for n in &nodes {
        for (j, &(label, fin, child)) in n.arcs.iter().enumerate() {
            let mut flags = if fin { BIT_FINAL } else { 0 };
            if j + 1 == n.arcs.len() {
                flags |= BIT_LAST;
            }
            arc(label, offset[child], flags)?;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_automaton_accepts_exactly_its_words() {
        let words: [&[u8]; 5] = [b"car", b"cart", b"cat", b"dog", b"car"];
        let bytes = build_fsa5(&words).expect("non-empty");
        let meta = rlt_morfologik::parse_info("fsa.dict.separator=+\nfsa.dict.encoding=utf-8\n")
            .expect("info");
        let dict = rlt_morfologik::Dictionary::new(bytes, meta).expect("valid FSA5");
        let mut speller = rlt_morfologik::speller::Speller::new(&dict, 1).expect("speller");
        for w in ["car", "cart", "cat", "dog"] {
            assert!(speller.is_in_dictionary(w), "{w}");
        }
        for w in ["ca", "carts", "do", "x"] {
            assert!(!speller.is_in_dictionary(w), "{w}");
        }
        assert!(build_fsa5(&[]).is_none());
    }
}
