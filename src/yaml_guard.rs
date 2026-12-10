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

/// Most brackets that may be open at once. The library itself gives up at 128 levels,
/// but only after reading all of them.
const MAX_OPEN: usize = 200;

/// Limit on the number of opening brackets times the size of the text, which bounds
/// the time to parse it: under a second. `MAX_OPEN` is easy to get around, because
/// the count does not know which brackets are inside quotes.
const MAX_WORK: usize = 500_000_000;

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
    let mut opened = 0usize;
    let mut open = 0usize;
    for byte in text.bytes() {
        match byte {
            b'[' | b'{' => {
                opened += 1;
                open += 1;
            }
            b']' | b'}' => open = open.saturating_sub(1),
            _ => {}
        }
        if open > MAX_OPEN {
            return Err("is nested too deeply");
        }
    }
    if opened.saturating_mul(text.len()) > MAX_WORK {
        return Err("has too many brackets");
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
        for open in ["[", "{a: ", "[{"] {
            assert!(check(&format!("a: {}", open.repeat(201))).is_err());
            assert!(check(&format!("a: {}", open.repeat(50))).is_ok());
        }
        // Closing brackets inside quotes do not close anything.
        assert!(check(&format!("a: {}", "[\"]\",".repeat(20_000))).is_err());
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
