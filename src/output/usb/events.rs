//! Publication is a wake-up signal only. Never open anything from a callback.
//! The claiming thread checks the selected USB parent and both descriptor roles.
use super::sys;
use std::{ffi::c_void, ptr, time::Duration};

pub(super) struct Publications {
    port: sys::IONotificationPortRef,
    source: sys::CFRunLoopSourceRef,
    mode: sys::CFStringRef,
    iterator: sys::io_iterator_t,
}

// Draining the initial set arms notifications. Draining each subsequent batch
// rearms them. No application pointers escape into IOKit.
unsafe extern "C" fn drain(_: *mut c_void, iterator: sys::io_iterator_t) {
    // SAFETY: the caller holds the notification iterator through the callback.
    unsafe {
        loop {
            let node = sys::IOIteratorNext(iterator);
            if node == 0 {
                break;
            }
            sys::IOObjectRelease(node);
        }
    }
}

impl Publications {
    pub(super) fn arm() -> Option<Self> {
        // SAFETY: the source is borrowed from the port. The private mode keeps
        // unrelated worker callbacks out of the acquisition loop. No dispatch queue.
        unsafe {
            let port = sys::IONotificationPortCreate(0);
            if port.is_null() {
                return None;
            }
            let source = sys::IONotificationPortGetRunLoopSource(port);
            let mode = sys::CFStringCreateWithCString(
                sys::kCFAllocatorDefault,
                c"RustInPeace.USBPublication".as_ptr(),
                sys::kCFStringEncodingUTF8,
            );
            if source.is_null() || mode.is_null() {
                if !mode.is_null() {
                    sys::CFRelease(mode.cast());
                }
                sys::IONotificationPortDestroy(port);
                return None;
            }
            let mut watch = Self {
                port,
                source,
                mode,
                iterator: 0,
            };
            sys::CFRunLoopAddSource(sys::CFRunLoopGetCurrent(), source, mode);
            let matching = sys::IOServiceMatching(c"IOUSBHostInterface".as_ptr());
            if matching.is_null() {
                return None;
            }
            let mut it = 0;
            // IOServiceAddMatchingNotification consumes the dictionary even on failure.
            let status = sys::IOServiceAddMatchingNotification(
                port,
                sys::kIOFirstPublishNotification.as_ptr().cast(),
                matching,
                Some(drain),
                ptr::null_mut(),
                &raw mut it,
            );
            if status != 0 || it == 0 {
                return None;
            }
            watch.iterator = it;
            drain(ptr::null_mut(), it);
            Some(watch)
        }
    }

    pub(super) fn wait(&self, timeout: Duration) -> bool {
        // SAFETY: self owns the mode and port on this thread. The only source
        // registered in this mode is the notification port above.
        let result = unsafe { sys::CFRunLoopRunInMode(self.mode, timeout.as_secs_f64(), 1) };
        if result as u32 == sys::kCFRunLoopRunFinished || result as u32 == sys::kCFRunLoopRunStopped
        {
            std::thread::sleep(timeout);
        }
        result as u32 == sys::kCFRunLoopRunHandledSource
    }
}

impl Drop for Publications {
    fn drop(&mut self) {
        // SAFETY: no other thread runs this source. Unregister it before
        // releasing the iterator and the port that owns the source.
        unsafe {
            sys::CFRunLoopRemoveSource(sys::CFRunLoopGetCurrent(), self.source, self.mode);
            if self.iterator != 0 {
                sys::IOObjectRelease(self.iterator);
            }
            sys::IONotificationPortDestroy(self.port);
            sys::CFRelease(self.mode.cast());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_port_arms_and_releases_without_opening_usb() {
        for _ in 0..3 {
            let watch = Publications::arm().expect("IOKit first publication registration");
            watch.wait(Duration::from_millis(1));
        }
    }
}
