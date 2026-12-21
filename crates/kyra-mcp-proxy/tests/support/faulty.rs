//! A secret store that fails when a test says so, the way a keychain can:
//! no file permissions involved, so it fails for every user, root included.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use kyra_mcp_proxy::host::{MemorySecrets, SecretError, Secrets, SETTINGS_KEY};

#[derive(Default)]
pub struct Faulty {
    inner: MemorySecrets,
    /// Reading the key that signs the settings fails: no save succeeds.
    saves: AtomicBool,
    /// Storing a key that ends with this fails.
    puts_of: Mutex<Option<String>>,
    deletes: AtomicBool,
}

impl Faulty {
    /// Makes every save of the settings fail, or work again.
    pub fn fail_saves(&self, fail: bool) {
        self.saves.store(fail, Ordering::SeqCst);
    }

    /// Makes storing keys that end with `suffix` fail.
    #[allow(dead_code)]
    pub fn fail_puts_of(&self, suffix: &str) {
        *self.puts_of.lock().unwrap() = Some(suffix.to_string());
    }

    /// Makes every delete fail.
    #[allow(dead_code)]
    pub fn fail_deletes(&self, fail: bool) {
        self.deletes.store(fail, Ordering::SeqCst);
    }
}

fn refused() -> SecretError {
    SecretError("the store refused".into())
}

impl Secrets for Faulty {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if key == SETTINGS_KEY && self.saves.load(Ordering::SeqCst) {
            return Err(refused());
        }
        self.inner.get(key)
    }

    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        let fails = self.puts_of.lock().unwrap();
        if fails.as_deref().is_some_and(|s| key.ends_with(s)) {
            return Err(refused());
        }
        self.inner.put(key, value)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        if self.deletes.load(Ordering::SeqCst) {
            return Err(refused());
        }
        self.inner.delete(key)
    }
}
