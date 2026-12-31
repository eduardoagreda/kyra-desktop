//! The terminal of a session: one adapter per system, `unix.rs` over portable-pty and `windows.rs` over ConPTY.
//! Both give a `PtyProcess` with the same methods, and `is_pty_closed`.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::{is_pty_closed, PtyProcess};
#[cfg(windows)]
pub use windows::{is_pty_closed, PtyProcess};

/// How a child's environment differs from the daemon's, applied in field order around `spec.env`.
pub struct ChildEnv<'a> {
    /// Inherited variables the child must not see.
    pub unset: &'a [&'a str],
    /// Set before `spec.env`, so an explicit spec value wins.
    pub defaults: &'a [(&'a str, &'a str)],
    /// Set after `spec.env`; the spec cannot change them.
    pub forced: &'a [(&'a str, &'a str)],
}
