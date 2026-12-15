pub fn directory() -> tempfile::TempDir {
    [std::env::temp_dir(), "/var/tmp".into()]
        .into_iter()
        .filter_map(|root| root.canonicalize().ok())
        .filter(|root| !root.ancestors().any(|p| p.join(".git").exists()))
        .find_map(|root| tempfile::tempdir_in(root).ok())
        .expect("a writable temporary folder outside every checkout for the private suite")
}
