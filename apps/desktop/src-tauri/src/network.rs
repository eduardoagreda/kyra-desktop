//! Whether there is a network, as the system tells it. The window of macOS does not: its `online` and `offline` events
//! never come. On Linux nothing is watched here, and those events are what there is.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// What the system last said. Until it says otherwise, there is a network.
#[derive(Clone, Default)]
pub struct Network {
    gone: Arc<AtomicBool>,
}

impl Network {
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    /// Keeps what the system said; whether it is something new.
    #[cfg(any(target_os = "macos", test))]
    fn changed(&self, up: bool) -> bool {
        self.gone.swap(!up, Ordering::SeqCst) == up
    }
}

/// Calls `told` each time the network goes (false) or comes back (true), from another thread, until the process ends.
#[cfg(target_os = "macos")]
pub fn watch(told: impl Fn(bool) + Send + 'static) -> Network {
    let network = Network::default();
    let kept = network.clone();
    macos::watch(move |up| {
        if kept.changed(up) {
            told(up);
        }
    });
    network
}

#[cfg(not(target_os = "macos"))]
pub fn watch(_told: impl Fn(bool) + Send + 'static) -> Network {
    Network::default()
}

/// Whether there is no network now.
#[tauri::command]
pub fn network_gone(network: tauri::State<Network>) -> bool {
    network.is_gone()
}

#[cfg(target_os = "macos")]
mod macos {
    use block2::{Block, RcBlock};
    use std::ffi::{c_char, c_int, c_void};
    use std::ptr;

    /// `nw_path_status_satisfied`: there is a network that can be used now.
    const SATISFIED: c_int = 1;

    #[link(name = "Network", kind = "framework")]
    extern "C" {
        fn nw_path_monitor_create() -> *mut c_void;
        fn nw_path_monitor_set_queue(monitor: *mut c_void, queue: *mut c_void);
        fn nw_path_monitor_set_update_handler(
            monitor: *mut c_void,
            handler: &Block<dyn Fn(*mut c_void)>,
        );
        fn nw_path_monitor_start(monitor: *mut c_void);
        fn nw_path_get_status(path: *mut c_void) -> c_int;
    }

    extern "C" {
        fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> *mut c_void;
    }

    /// Tells `report` whether there is a network: now, and each time it changes. The calls come one at a time.
    pub fn watch(report: impl Fn(bool) + Send + 'static) {
        let handler = RcBlock::new(move |path: *mut c_void| {
            // SAFETY: the system hands over a path that is good for as long as this call.
            report(unsafe { nw_path_get_status(path) } == SATISFIED);
        });
        // SAFETY: both objects are made here and never released, so they outlive every call; the monitor keeps its own
        // copy of the handler. Null attributes make a serial queue, the only one the handler runs on.
        unsafe {
            let monitor = nw_path_monitor_create();
            let queue = dispatch_queue_create(c"dev.kyra.network".as_ptr(), ptr::null());
            nw_path_monitor_set_queue(monitor, queue);
            nw_path_monitor_set_update_handler(monitor, &handler);
            nw_path_monitor_start(monitor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_is_told() {
        let network = Network::default();
        let told = [true, true, false, false, true, true, false];
        let changes: Vec<bool> = told.iter().map(|up| network.changed(*up)).collect();
        assert_eq!(changes, [false, false, true, false, true, false, true]);
        assert!(network.is_gone());
    }

    #[test]
    fn a_kyra_opened_without_a_network_knows_it() {
        let network = Network::default();
        assert!(!network.is_gone());
        assert!(network.changed(false));
        assert!(network.is_gone());
        assert!(network.changed(true));
        assert!(!network.is_gone());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_tells_how_the_network_is() {
        let (tell, told) = std::sync::mpsc::channel();
        macos::watch(move |up| {
            let _ = tell.send(up);
        });
        told.recv_timeout(std::time::Duration::from_secs(10))
            .expect("the monitor said nothing");
    }
}
