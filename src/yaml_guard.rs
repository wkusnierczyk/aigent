//! Limits on YAML text from files that aigent did not write.
//!
//! The YAML library takes time that grows with the square of the nesting of `[` and
//! `{`, and memory that grows with every alias to a large anchor, so a small file can
//! keep it busy for minutes or fill gigabytes. [`check`] finds such text before it is
//! parsed. All limits are far above what hand-written settings need.

use std::cell::Cell;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, EnumAccess, Error, MapAccess, SeqAccess};
use serde::de::{VariantAccess, Visitor};

/// Largest block of YAML, in bytes.
const MAX_SIZE: usize = 256 * 1024;

/// Largest product of the number of `[` and `{` in a text and its length.
///
/// The library refuses nesting below 128 levels, but only after reading all of the
/// text, and the time that takes grows with depth times length. Which brackets nest
/// depends on quotes, block text and comments, so telling them apart here would repeat
/// the library's scanner, and crafted text could trick it. Their number is a safe upper
/// bound for the depth. The limit allows about 10,000 brackets in a text of 100 KB,
/// nested or not, and holds the worst text to a few seconds instead of minutes.
const MAX_NESTING_COST: u64 = 1_000_000_000;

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
    let brackets = text.bytes().filter(|b| matches!(b, b'[' | b'{')).count();
    if (brackets as u64).saturating_mul(text.len() as u64) > MAX_NESTING_COST {
        return Err("has too many brackets for its size");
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
        for open in ["[", "{a: ", "[\n", "[{a: "] {
            assert_eq!(check(&format!("a: {}", open.repeat(100))), Ok(()));
            assert!(
                check(&format!("a: {}", open.repeat(60_000))).is_err(),
                "{open:?}"
            );
        }
        // Few levels, then a long text that is read at that depth.
        let long = format!("a: {}{}", "[".repeat(2000), "1,".repeat(500_000));
        assert!(check_cost(&long).is_err());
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
        let deep = "[".repeat(60_000);
        for before in [
            "a: it's\nb: ",
            "a: |\n  \"\nb: ",
            "# \"\nb: ",
            "--- 1\n--- ",
        ] {
            assert!(check(&format!("{before}{deep}")).is_err(), "{before:?}");
        }
        // Closing brackets that close nothing.
        for level in ["[\"]\",", "[']',", "[ # ]\n", "{\"}\": "] {
            assert!(check(&format!("a: {}", level.repeat(30_000))).is_err());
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
