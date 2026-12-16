use ma_trace::covers;

#[covers("TOOL.TRACE.01")]
#[test]
fn annotated_test_still_runs() {
    assert_eq!(2 + 2, 4);
}

#[covers("TOOL.TRACE.01")]
#[test]
fn attribute_keeps_function_unchanged() {
    // Fonction annotée qui n'est pas un test, déclarée dans le test : hors de la portée de
    // `cargo xtask trace` (éléments de premier niveau et modules seulement), qui la signalait à
    // chaque passage (« #[covers] sur `helper`, qui n'est pas un test : ignoré ») sans rien en
    // tirer. Le message lui-même est vérifié par les tests de xtask sur leur propre exemple.
    #[covers("TOOL.TRACE.01", "TOOL.TRACE.02")]
    fn helper() -> u8 {
        7
    }
    assert_eq!(helper(), 7);
}
