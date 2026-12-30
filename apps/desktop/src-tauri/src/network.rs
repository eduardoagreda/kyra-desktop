//! When the network comes back, as the system tells it. The window of macOS does not: its `online` event never comes.
//! On Linux nothing is watched here, and that event is what there is.

/// Turns what the system says of the network into its arrivals.
#[derive(Default)]
struct Arrivals {
    gone: bool,
}

impl Arrivals {
    /// Whether the network has just come back. There being one from the start is no arrival.
    fn arrived(&mut self, up: bool) -> bool {
        let arrived = up && self.gone;
        self.gone = !up;
        arrived
    }
}

/// Calls `back` each time the network comes back, from another thread, until the process ends.
#[cfg(target_os = "macos")]
pub fn on_back(back: impl Fn() + 'static) {
    let arrivals = std::cell::RefCell::new(Arrivals::default());
    macos::watch(move |up| {
        if arrivals.borrow_mut().arrived(up) {
            back();
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn on_back(_back: impl Fn() + 'static) {}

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
    pub fn watch(report: impl Fn(bool) + 'static) {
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
    fn only_a_network_that_was_gone_comes_back() {
        let mut arrivals = Arrivals::default();
        let told = [true, true, false, false, true, true, false, true];
        let arrived: Vec<bool> = told.iter().map(|up| arrivals.arrived(*up)).collect();
        assert_eq!(
            arrived,
            [false, false, false, false, true, false, false, true]
        );
    }

    #[test]
    fn a_kyra_opened_without_a_network_sees_it_come() {
        let mut arrivals = Arrivals::default();
        assert!(!arrivals.arrived(false));
        assert!(arrivals.arrived(true));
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
