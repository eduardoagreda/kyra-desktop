use kyra_sessiond::paths::kyra_home;

#[cfg(unix)]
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

#[cfg(windows)]
#[test]
fn kyra_home_prefers_the_env_var_then_the_local_data_of_the_account() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::env::set_var("KYRA_HOME", dir.path());
    assert_eq!(kyra_home(), dir.path());

    std::env::remove_var("KYRA_HOME");
    std::env::remove_var("HOME");
    std::env::set_var("LOCALAPPDATA", dir.path());
    assert_eq!(kyra_home(), dir.path().join("Kyra"));
}
