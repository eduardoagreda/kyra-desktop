//! What the registry of Windows says. Elsewhere there is none, and nothing is said.

#[cfg(windows)]
mod windows;

/// The text `name` of `key`, as the whole computer has it and then as this account does, each where it is there.
pub fn texts(key: &str, name: &str) -> Vec<String> {
    #[cfg(windows)]
    return windows::texts(key, name);
    #[cfg(not(windows))]
    {
        let _ = (key, name);
        Vec::new()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_text_of_the_computer_is_read_and_one_that_is_not_there_is_not() {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let build = texts(key, "CurrentBuild");
        assert!(build[0].parse::<u32>().is_ok(), "{build:?}");
        assert!(texts(key, "Kyra has no such value").is_empty());
        assert!(texts(r"SOFTWARE\Kyra has no such key", "CurrentBuild").is_empty());
    }
}
