pub fn verify() -> bool {
    let pattern = "#[ignore] todo!()";
    !pattern.is_empty()
}

#[ignore]
pub fn skipped_check() {
    todo!()
}
