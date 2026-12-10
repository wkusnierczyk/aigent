//! Model-backed trigger probe. The lexical probe is in [`crate::tester`].

// Nothing outside the tests uses the parser until the trial runner lands. `expect` makes the
// compiler ask for this attribute to go once everything in the module is used.
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) mod claude;
