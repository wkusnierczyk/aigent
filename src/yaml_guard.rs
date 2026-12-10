//! Limits on YAML text from files that aigent did not write.
//!
//! The YAML library takes time that grows with the square of the nesting of `[` and
//! `{`, and memory that grows with every alias to a large anchor, so a small file can
//! keep it busy for minutes or fill gigabytes. [`check`] finds such text before it is
//! parsed. All limits are far above what hand-written settings need.

use std::cell::Cell;
use std::fmt;
use std::mem::MaybeUninit;

use serde::de::{DeserializeSeed, Deserializer, EnumAccess, Error, MapAccess, SeqAccess};
use serde::de::{VariantAccess, Visitor};

/// Largest block of YAML, in bytes.
const MAX_SIZE: usize = 256 * 1024;

/// Deepest nesting of lists and maps. The library itself gives up at 128 levels, but
/// only after reading all of the text.
const MAX_DEPTH: usize = 200;

/// Most data that the text may expand to through aliases, counted as the length of
/// all text plus `VALUE_COST` for each value.
const MAX_EXPANSION: usize = 16 * 1024 * 1024;
const VALUE_COST: usize = 64;

/// Checks that the text can be parsed in reasonable time and memory. The error says
/// what is wrong with it, to follow "the settings block" or the like.
///
/// Text that is not valid YAML passes; the parser reports that.
pub(crate) fn check(text: &str) -> Result<(), &'static str> {
    if text.len() > MAX_SIZE {
        return Err("is larger than 256 KiB");
    }
    check_cost(text)
}

/// Like [`check`], but without a limit on the size, for files that programs write and
/// that may be long.
pub(crate) fn check_cost(text: &str) -> Result<(), &'static str> {
    // Only brackets make nesting costly. With few of them in the text there is nothing
    // to measure, and that is nearly always so.
    let brackets = text.bytes().filter(|b| matches!(b, b'[' | b'{')).count();
    if brackets > MAX_DEPTH && is_deeper_than(text, MAX_DEPTH) {
        return Err("is nested too deeply");
    }
    if text.contains('&') && text.contains('*') {
        let left = Cell::new(MAX_EXPANSION);
        // The result does not matter, only whether the budget was used up.
        let _ = Counter(&left).deserialize(serde_yaml_ng::Deserializer::from_str(text));
        if left.get() == 0 {
            return Err("expands to too much data through its aliases");
        }
    }
    Ok(())
}

/// True if lists and maps in the text are nested deeper than `limit`.
///
/// Which brackets open a list depends on quotes, block text, comments and
/// indentation, so counting them in the text either refuses ordinary prose or can be
/// tricked. This asks the parser that will read the text, one event at a time, and
/// stops at the limit, before the nesting gets costly. Text that is not valid is read
/// up to the fault, where the library stops as well.
fn is_deeper_than(text: &str, limit: usize) -> bool {
    use unsafe_libyaml as unsafe_yaml;

    /// Frees the parser, however the function ends.
    struct Parser(Box<MaybeUninit<unsafe_yaml::yaml_parser_t>>);

    impl Drop for Parser {
        fn drop(&mut self) {
            // SAFETY: a `Parser` is only made once the parser is initialized.
            unsafe { unsafe_yaml::yaml_parser_delete(self.0.as_mut_ptr()) }
        }
    }

    let mut memory = Box::new(MaybeUninit::uninit());
    // SAFETY: this fills in the memory, which is of the right type and size.
    if unsafe { unsafe_yaml::yaml_parser_initialize(memory.as_mut_ptr()) }.fail {
        return true;
    }
    let mut parser = Parser(memory);
    let parser = parser.0.as_mut_ptr();
    // SAFETY: the parser is initialized, boxed so that it does not move, and `text`
    // outlives it.
    unsafe {
        unsafe_yaml::yaml_parser_set_encoding(parser, unsafe_yaml::YAML_UTF8_ENCODING);
        unsafe_yaml::yaml_parser_set_input_string(parser, text.as_ptr(), text.len() as u64);
    }

    let mut depth = 0usize;
    loop {
        let mut event = MaybeUninit::<unsafe_yaml::yaml_event_t>::uninit();
        // SAFETY: the parser is initialized and has not failed. The event is read and
        // freed only after the call has filled it in.
        let kind = unsafe {
            if unsafe_yaml::yaml_parser_parse(parser, event.as_mut_ptr()).fail {
                return false;
            }
            let kind = (*event.as_ptr()).type_;
            unsafe_yaml::yaml_event_delete(event.as_mut_ptr());
            kind
        };
        match kind {
            unsafe_yaml::YAML_SEQUENCE_START_EVENT | unsafe_yaml::YAML_MAPPING_START_EVENT => {
                depth += 1;
                if depth > limit {
                    return true;
                }
            }
            unsafe_yaml::YAML_SEQUENCE_END_EVENT | unsafe_yaml::YAML_MAPPING_END_EVENT => {
                depth = depth.saturating_sub(1);
            }
            unsafe_yaml::YAML_STREAM_END_EVENT => return false,
            _ => {}
        }
    }
}

/// Walks a YAML value without keeping any of it, and fails once the budget is used up.
#[derive(Clone, Copy)]
struct Counter<'a>(&'a Cell<usize>);

impl Counter<'_> {
    fn spend<E: Error>(self, text_len: usize) -> Result<(), E> {
        let left = self.0.get().saturating_sub(VALUE_COST + text_len);
        self.0.set(left);
        if left == 0 {
            return Err(E::custom("too much data"));
        }
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for Counter<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Counter<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any YAML value")
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<(), E> {
        self.spend(0)
    }

    fn visit_i64<E: Error>(self, _: i64) -> Result<(), E> {
        self.spend(0)
    }

    fn visit_u64<E: Error>(self, _: u64) -> Result<(), E> {
        self.spend(0)
    }

    fn visit_f64<E: Error>(self, _: f64) -> Result<(), E> {
        self.spend(0)
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<(), E> {
        self.spend(text.len())
    }

    fn visit_unit<E: Error>(self) -> Result<(), E> {
        self.spend(0)
    }

    fn visit_none<E: Error>(self) -> Result<(), E> {
        self.spend(0)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        self.deserialize(deserializer)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        self.spend(0)?;
        while seq.next_element_seed(self)?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        self.spend(0)?;
        while map.next_entry_seed(self, self)?.is_some() {}
        Ok(())
    }

    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<(), A::Error> {
        let (_tag, contents) = data.variant::<String>()?;
        contents.newtype_variant_seed(self)
    }
}

#[cfg(test)]
mod tests {
    use super::{check, check_cost};

    #[test]
    fn ordinary_text_passes() {
        for text in [
            "",
            "a: [b, {c: d}]\n",
            "a: [",
            "a: &x [1, 2]\nb: *x\nc: *x\n",
            "a: &x {b: !tag c}\nd: {<<: *x}\n",
            "a: Use *stars* & ampersands\n",
            "a: *unknown & b\n",
        ] {
            assert_eq!(check(text), Ok(()), "{text:?}");
        }
        // A JSON table in an inline prompt.
        let rows = "    {\"id\": 1, \"tags\": [\"a\", \"b\"]},\n".repeat(1000);
        assert_eq!(check(&format!("execution:\n  prompt: |\n{rows}")), Ok(()));
        assert_eq!(check(&"a long list\n".repeat(20_000)), Ok(()));
    }

    #[test]
    fn large_text() {
        assert!(check(&"a".repeat(256 * 1024)).is_ok());
        assert!(check(&"a".repeat(256 * 1024 + 1)).is_err());
        assert!(check_cost(&"a".repeat(1024 * 1024)).is_ok());
    }

    #[test]
    fn deep_nesting() {
        for (open, close) in [("[", "]"), ("{a: ", "}"), ("[\n", "]"), ("[{a: ", "}]")] {
            let nested = |n: usize| format!("a: {}1{}", open.repeat(n), close.repeat(n));
            assert_eq!(check(&nested(50)), Ok(()), "{open:?}");
            assert!(check(&nested(201)).is_err(), "{open:?}");
            // Also when it is never closed.
            assert!(check(&format!("a: {}", open.repeat(20_000))).is_err());
        }
    }

    #[test]
    fn brackets_in_text_are_not_nesting() {
        let repeat = |start: &str, line: &str| format!("{start}{}", line.repeat(2000));
        for text in [
            repeat("queries:\n", "  - input: \"Explain the [ character\"\n"),
            repeat("queries:\n", "  - input: 'Explain {'\n"),
            repeat("queries:\n", "  - input: Explain [ and it's {\n"),
            repeat("prompt: |\n", "  x: [y \"and [\n"),
            repeat("prompt: >-\n", "  [[ {\n"),
            repeat("a: 1\n", "# [ {\n"),
            repeat("a: \"x\n", "  [\\\" [\n") + "\"",
            repeat("- 1\n", "- [a, {b: c}]\n"),
        ] {
            assert_eq!(check_cost(&text), Ok(()), "{}", &text[..60]);
        }
    }

    #[test]
    fn nesting_cannot_be_hidden() {
        let deep = "[".repeat(1000);
        for before in [
            "a: it's\nb: ",
            "a: x \" y\nb: ",
            "a: |\n  \"\nb: ",
            "a: >\n  ' [\n\nb: ",
            "# \"\nb: ",
            "a: 'it''s \"'\nb: ",
            "a: \"\\\"\"\nb: ",
            "a: &x [\"]\", ']', x#y]\nb: !t &y ",
            "- - ? ",
            "--- 1\n--- ",
            "\u{feff}b: ",
        ] {
            let text = format!("{before}{deep}");
            assert!(check(&text).is_err(), "{before:?}");
        }
        // Closing brackets that close nothing.
        for level in ["[\"]\",", "[']',", "[ # ]\n", "[[a#], ", "{\"}\": "] {
            assert!(check(&format!("a: {}", level.repeat(1000))).is_err());
        }
    }

    #[test]
    fn aliases_to_large_anchors() {
        // Aliases within aliases hit a limit of the library itself.
        let list = |item: &str, n: usize| vec![item; n].join(",");
        let wide = format!("a: &x [{}]\nb: [{}]\n", list("1", 5000), list("*x", 5000));
        assert!(check(&wide).is_err());
        let text = format!("a: &x {}\nb: [{}]\n", "t".repeat(50_000), list("*x", 5000));
        assert!(check(&text).is_err());
    }
}
