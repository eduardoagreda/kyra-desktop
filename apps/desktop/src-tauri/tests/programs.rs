//! The helper that writes the programs other tests run.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

mod common;
use common::program::{copy_program, write_program};

/// Starts children that stay a moment between `fork` and `exec`, holding every descriptor this
/// process had open: what turns a program written here into a busy one on Linux.
fn fork_slowly_until(done: &AtomicBool) {
    while !done.load(Ordering::Relaxed) {
        let mut child = Command::new("true");
        // SAFETY: between `fork` and `exec` the child only sleeps, which is async-signal-safe.
        unsafe {
            child.pre_exec(|| {
                thread::sleep(Duration::from_millis(2));
                Ok(())
            })
        };
        child.status().expect("true");
    }
}

#[test]
fn programs_written_by_many_threads_at_once_all_run() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| fork_slowly_until(&done));
        }
        let writers: Vec<_> = (0..16)
            .map(|thread| {
                let dir = tmp.path();
                scope.spawn(move || {
                    for round in 0..25 {
                        let path = dir.join(format!("p{thread} '{round}'"));
                        let copy = dir.join(format!("c{thread}-{round}"));
                        let said = format!("{thread} $1 {round} % \\n");
                        write_program(&path, &format!("#!/bin/sh\necho '{said}'\n"));
                        copy_program(&path, &copy);
                        for program in [path, copy] {
                            let mode = fs::metadata(&program).expect("metadata").permissions();
                            assert_eq!(mode.mode() & 0o777, 0o755);
                            let out = Command::new(&program).output().expect("run");
                            assert!(out.status.success(), "{out:?}");
                            assert!(out.stdout.starts_with(format!("{thread} $1 ").as_bytes()));
                        }
                    }
                })
            })
            .collect();
        let results: Vec<_> = writers.into_iter().map(|writer| writer.join()).collect();
        // Stops the forking before any failure is reported, or the scope would never end.
        done.store(true, Ordering::Relaxed);
        results
            .into_iter()
            .for_each(|result| result.expect("writer"));
    });
}
