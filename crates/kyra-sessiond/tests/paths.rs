use kyra_sessiond::paths::kyra_home;

#[test]
fn kyra_home_prefers_the_env_var_then_the_users_data_folder() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::env::set_var("KYRA_HOME", dir.path());
    assert_eq!(kyra_home(), dir.path());

    std::env::remove_var("KYRA_HOME");
    std::env::set_var("HOME", dir.path());
    if cfg!(target_os = "macos") {
        assert_eq!(
            kyra_home(),
            dir.path().join("Library/Application Support/Kyra")
        );
        return;
    }
    std::env::remove_var("XDG_DATA_HOME");
    assert_eq!(kyra_home(), dir.path().join(".local/share/kyra"));
    std::env::set_var("XDG_DATA_HOME", "relative");
    assert_eq!(kyra_home(), dir.path().join(".local/share/kyra"));
    std::env::set_var("XDG_DATA_HOME", dir.path().join("data"));
    assert_eq!(kyra_home(), dir.path().join("data/kyra"));
}
