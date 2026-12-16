//! Where a session is: the folder and program of its terminal, and the git checkout around that folder.

mod git;
#[cfg(any(target_os = "linux", test))]
mod linux;
mod process;

pub use git::{git_place, parse_gitdir_file, parse_head, Head};
pub use process::{
    descendants, phys_footprint, process_cwd, process_name, process_table, ProcessEntry,
};
