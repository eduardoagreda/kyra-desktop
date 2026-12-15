use kyra_sessiond::paths::kyra_home;

#[test]
fn kyra_home_prefers_the_env_var_then_application_support() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::env::set_var("KYRA_HOME", dir.path());
    assert_eq!(kyra_home(), dir.path());

    std::env::remove_var("KYRA_HOME");
    std::env::set_var("HOME", dir.path());
    assert_eq!(
        kyra_home(),
        dir.path().join("Library/Application Support/Kyra")
    );
}
