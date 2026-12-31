//! Hands an address to the program that opens it, such as the person's browser.

use std::io;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

/// Opens `url` in what the person has for its kind of address. An error is one the system told at once; what the
/// program that opens it does afterwards is not known. The caller decides which addresses may be opened.
pub fn open_address(url: &str) -> io::Result<()> {
    system::open_address(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    // What it opens would be a browser: only a refusal is asked for here.
    #[test]
    fn an_address_cut_by_a_nul_is_refused_before_anything_is_opened() {
        let error = open_address("https://example.com/\0more").expect_err("refused");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
