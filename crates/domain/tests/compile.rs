//! Compile-time checks of the turn proof (FEAT-002 design, "The turn proof"; D-001 early
//! check 2): code outside `domain` cannot build a `CompletedTurn` or a transition, and can read
//! transitions the way the store does. The expected compiler errors are in `tests/ui/*.stderr`.

#[test]
fn the_proof_and_the_transitions_cannot_be_forged() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/forge_*.rs");
    t.pass("tests/ui/store_reads_transitions.rs");
}
