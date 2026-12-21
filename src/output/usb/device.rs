//! Native USB ownership during an explicit playback request.
//!
//! After re-enumeration either audio interface may become available first.
//! Publication wakes the worker, which checks the selected physical port and
//! descriptor roles. A successful half belongs to one registry generation.
//! The interval in which both interfaces can be claimed varies by attachment.

use std::ffi::{CString, c_void};
use std::ptr;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use tracing::debug;

use crate::output::usb::descriptors::{NativeDsd, find_native_dsd};
use crate::output::usb::{events::Publications, sys, timing::Timing};

type DeviceRef = *mut *mut sys::IOUSBDeviceInterface500;
type InterfaceRef = *mut *mut sys::IOUSBInterfaceInterface500;

/// How long one re-enumeration's window is worth waiting for. The DAC is back on the bus
/// within a few hundred milliseconds, so a race still empty after this missed the window or
/// never had one, and the answer is another re-enumeration rather than more polling.
const RACE_TIMEOUT: Duration = Duration::from_millis(1500);
/// Re-enumerations to force before giving up on the DAC.
const RACE_ATTEMPTS: u32 = 4;
/// How long to wait for the DAC to be on the bus at all before asking it to re-enumerate.
const ATTACH_TIMEOUT: Duration = Duration::from_secs(3);
const RACE_POLL: Duration = Duration::from_micros(500);

/// UAC2 class request: set the current value of a control.
const UAC2_CUR: u8 = 0x01;
/// UAC2 class request: report the valid range of a control.
const UAC2_RANGE: u8 = 0x02;
/// A clock range report is a count followed by (min, max, resolution) triples.
const SUBRANGE_BYTES: usize = 12;
const CS_SAM_FREQ_CONTROL: u16 = 0x01;
/// Host to device, class request, addressed to an interface.
const REQUEST_TYPE_SET: u8 = 0x21;
/// Device to host, class request, addressed to an interface.
const REQUEST_TYPE_GET: u8 = 0xA1;

/// Invoke a method on a COM-style IOKit interface.
macro_rules! call {
    ($iface:expr, $method:ident $(, $arg:expr)* $(,)?) => {{
        let method = (**$iface)
            .$method
            .expect(concat!("IOKit vtable provides ", stringify!($method)));
        method($iface.cast::<c_void>() $(, $arg)*)
    }};
}

/// Whether a USB product name and some other name refer to the same device.
///
/// Core Audio and USB report different names for one device -- "Cayin RU7 Playback" against
/// "Cayin RU7" -- and either may be the longer of the two, so whichever contains the other
/// counts. Matching only one way rejects the very name the `devices` command prints.
fn names_match(usb: &str, query: &str) -> bool {
    let usb = usb.trim().to_lowercase();
    let query = query.trim().to_lowercase();
    !usb.is_empty() && !query.is_empty() && (query.contains(&usb) || usb.contains(&query))
}

fn ok(result: sys::IOReturn, what: &str) -> Result<()> {
    if result == sys::kIOReturnSuccess as sys::IOReturn {
        return Ok(());
    }
    bail!("{what} failed: IOReturn 0x{result:08x}")
}

/// A USB DAC that advertises a native DSD alternate setting.
pub struct Dac {
    service: sys::io_service_t,
    pub name: String,
    pub vendor: u16,
    pub product: u16,
    pub native: NativeDsd,
}

impl Dac {
    /// Every attached USB device whose descriptors expose a native DSD path.
    pub fn discover() -> Result<Vec<Self>> {
        let mut found = Vec::new();
        // SAFETY: the matching dictionary is consumed by IOServiceGetMatchingServices.
        unsafe {
            let class = CString::new("IOUSBHostDevice").expect("literal has no interior nul");
            let matching = sys::IOServiceMatching(class.as_ptr());
            if matching.is_null() {
                bail!("cannot build an IOUSBHostDevice matching dictionary");
            }
            let mut iterator: sys::io_iterator_t = 0;
            ok(
                sys::IOServiceGetMatchingServices(0, matching, &raw mut iterator),
                "IOServiceGetMatchingServices",
            )?;

            loop {
                let service = sys::IOIteratorNext(iterator);
                if service == 0 {
                    break;
                }
                match Self::inspect(service) {
                    Some(dac) => found.push(dac),
                    None => {
                        sys::IOObjectRelease(service);
                    }
                }
            }
            sys::IOObjectRelease(iterator);
        }
        Ok(found)
    }

    /// Read one device's descriptors, keeping it only if it can do native DSD.
    fn inspect(service: sys::io_service_t) -> Option<Self> {
        // SAFETY: `service` is a live IOKit object owned by the caller.
        unsafe {
            let device = device_interface(service)?;
            let result = (|| {
                let config = config_descriptor(device)?;
                let native = find_native_dsd(config).ok()?;
                let mut vendor = 0;
                let mut product = 0;
                call!(device, GetDeviceVendor, &raw mut vendor);
                call!(device, GetDeviceProduct, &raw mut product);
                Some(Self {
                    service,
                    name: registry_string(service, "USB Product Name")
                        .unwrap_or_else(|| format!("USB {vendor:04x}:{product:04x}")),
                    vendor,
                    product,
                    native,
                })
            })();
            call!(device, Release);
            result
        }
    }

    /// Frame rates the clock will actually accept, straight from the DAC's RANGE report.
    ///
    /// The endpoint's packet size only bounds what the wire can carry; it says nothing about
    /// what the converter supports. Reporting the bandwidth ceiling as a capability would
    /// promise rates the DAC rejects.
    pub fn clock_rates(&self) -> Result<Vec<u32>> {
        // SAFETY: the device interface is opened and closed on every path.
        unsafe {
            let Some(device) = device_interface(self.service) else {
                bail!("{}: cannot open a USB device interface", self.name);
            };
            // Plain open only, never a seize: reading the clock range is what `devices`
            // does, and taking a device away from whoever is streaming to it would
            // interrupt their playback just to print a line.
            let opened = call!(device, USBDeviceOpen);
            if opened != sys::kIOReturnSuccess as sys::IOReturn {
                call!(device, Release);
                bail!(
                    "{}: in use by another process, so its clock range cannot be read",
                    self.name
                );
            }

            let mut buffer = [0_u8; 2 + SUBRANGE_BYTES * 32];
            let mut request = sys::IOUSBDevRequest {
                bmRequestType: REQUEST_TYPE_GET,
                bRequest: UAC2_RANGE,
                wValue: CS_SAM_FREQ_CONTROL << 8,
                wIndex: (u16::from(self.native.clock_id) << 8)
                    | u16::from(self.native.control_interface),
                wLength: buffer.len() as u16,
                pData: buffer.as_mut_ptr().cast::<c_void>(),
                wLenDone: 0,
            };
            let result = call!(device, DeviceRequest, &raw mut request);
            call!(device, USBDeviceClose);
            call!(device, Release);
            ok(result, "read clock range")?;
            Ok(parse_clock_ranges(&buffer[..request.wLenDone as usize]))
        }
    }

    /// True when `query` names this DAC.
    pub fn matches(&self, query: &str) -> bool {
        names_match(&self.name, query)
    }

    /// Force a re-enumeration, win the race for both audio interfaces, and hold them.
    ///
    /// A re-enumeration already in flight -- because this or another process has just handed
    /// the DAC back -- swallows the request, and `usbaudiod` then takes the interfaces during
    /// a window this process never saw. Polling harder does not help, because nothing will
    /// open that window again, so a race that comes up empty forces another re-enumeration.
    pub fn acquire(self, stop: &AtomicBool, dsd_rate: u32) -> Result<Held> {
        crate::player::check_cancelled(stop)?;
        let started = Instant::now();
        let location =
            location_id(self.service).context("cannot identify USB port for native DSD")?;
        let mut trace = Timing::new(started);
        let result = self.claim_at(location, stop, started, &mut trace);
        let status = match &result {
            Ok(_) => "acquired",
            Err(e) if e.is::<crate::player::PlaybackCancelled>() => "cancelled",
            Err(e) if e.is::<HandbackFailure>() => "handback_failed",
            Err(_) => "failed",
        };
        let header = format!(
            "USB events v1 vid={:04x} pid={:04x} location=0x{location:08x} dsd_hz={dsd_rate} channels={} control={} streaming={}\n",
            self.vendor,
            self.product,
            self.native.channels,
            self.native.control_interface,
            self.native.streaming_interface
        );
        crate::diagnostics::native_trace(header + &trace.report(status), result.is_ok());
        result
    }

    fn claim_at(
        &self,
        location: u32,
        stop: &AtomicBool,
        started: Instant,
        trace: &mut Timing,
    ) -> Result<Held> {
        let mut last = None;
        for attempt in 1..=RACE_ATTEMPTS {
            crate::player::check_cancelled(stop)?;
            trace.begin(attempt);
            let watch = Publications::arm();
            trace.device("watch_armed", i32::from(watch.is_some()));
            if !self.force_reenumeration(stop, location, trace)? {
                debug!(
                    "{}: cannot re-enumerate; racing on the current device",
                    self.name
                );
            }
            match self.race(stop, location, watch.as_ref(), trace) {
                Ok(mut held) => {
                    held.details.attempts = attempt;
                    held.details.elapsed = started.elapsed();
                    return Ok(held);
                }
                Err(error)
                    if error.is::<HandbackFailure>()
                        || error.is::<crate::player::PlaybackCancelled>() =>
                {
                    return Err(error);
                }
                Err(error) => {
                    debug!(
                        "{}: race attempt {attempt} came up empty: {error}",
                        self.name
                    );
                    last = Some(error);
                }
            }
        }
        Err(last.expect("the loop runs at least once")).with_context(|| {
            format!(
                "{}: USB acquisition failed after {RACE_ATTEMPTS} attempts",
                self.name
            )
        })
    }

    /// Ask the DAC to re-enumerate, waiting for it to be on the bus first because a previous
    /// attempt may still have it off.
    ///
    /// `Ok(false)` when it is there but would not re-enumerate, which leaves the race to run
    /// on the device as it stands.
    fn force_reenumeration(
        &self,
        stop: &AtomicBool,
        location: u32,
        trace: &mut Timing,
    ) -> Result<bool> {
        let deadline = Instant::now() + ATTACH_TIMEOUT;
        loop {
            crate::player::check_cancelled(stop)?;
            // SAFETY: the device ref is released before this leaves the block, on every path.
            // Opening the device itself is allowed even while usbaudiod holds the interfaces,
            // and that is enough to ask for a re-enumeration.
            let asked = unsafe {
                find_parent(self.vendor, self.product, location)
                    .and_then(|p| device_interface(p.service))
                    .map(|device| {
                        trace.device("reset_begin", 0);
                        let result = reenumerate(device);
                        match result {
                            Some(code) => trace.device("reset_return", code),
                            None => trace.device("reset_skipped", 0),
                        }
                        call!(device, Release);
                        result
                    })
            };
            match asked {
                Some(Some(result)) => return ok(result, "USBDeviceReEnumerate").map(|()| true),
                Some(None) => return Ok(false),
                None if Instant::now() >= deadline => {
                    bail!("{} is not on the USB bus", self.name)
                }
                None => std::thread::sleep(RACE_POLL),
            }
        }
    }

    /// Notifications wake this worker early. Timed scans cover publication
    /// before registration, coalesced notifications and partial claims.
    fn race(
        &self,
        stop: &AtomicBool,
        location: u32,
        watch: Option<&Publications>,
        trace: &mut Timing,
    ) -> Result<Held> {
        let started = Instant::now();
        let mut polls = 0;
        let mut pair = InterfacePair::new(
            self.native.control_interface,
            self.native.streaming_interface,
        );
        let mut active: Option<(u64, DeviceRef)> = None;
        let mut iterator_error = None;
        while started.elapsed() < RACE_TIMEOUT && !stop.load(Ordering::Acquire) {
            if polls != 0 {
                if let Some(watch) = watch {
                    if watch.wait(RACE_POLL) {
                        trace.device("publication_wake", 0);
                    }
                } else {
                    std::thread::sleep(RACE_POLL);
                }
                if stop.load(Ordering::Acquire) || started.elapsed() >= RACE_TIMEOUT {
                    break;
                }
            }
            polls += 1;
            let Some(parent) = find_parent(self.vendor, self.product, location) else {
                trace.device("no_parent", 0);
                continue;
            };
            trace.device("parent", 0);
            // SAFETY: active owns a device interface for exactly one registry
            // generation. Keep it for handback even if a lookup temporarily fails.
            unsafe {
                if let Some((id, device)) = active {
                    if id != parent.id {
                        trace.device("replacement", 0);
                        close_partial(&mut pair);
                        call!(device, Release);
                        active = None;
                        pair.last = [None, None];
                    }
                }
                let device = match active {
                    Some((_, device)) => device,
                    None => {
                        let Some(device) = device_interface(parent.service) else {
                            trace.device("parent_plugin_failed", 0);
                            continue;
                        };
                        active = Some((parent.id, device));
                        trace.device("parent_ready", 0);
                        device
                    }
                };
                // Allow a slow or incomplete registry publication to fall back
                // to the original USB iterator within the same claim window.
                let direct = use_registry(started.elapsed(), &pair.last);
                iterator_error =
                    open_interfaces(device, parent.service, direct, &mut pair, trace, stop).err();
                if let [Some(control), Some(streaming)] = pair.open {
                    trace.device("both_open", 0);
                    return Ok(Held::claim(device, control, streaming, self, polls));
                }
            }
        }

        if let Some((_, device)) = active {
            // SAFETY: no claim was transferred to Held. Restore only if we
            // opened an interface. A failed handback takes priority over retry.
            unsafe {
                let partial = pair.open.iter().any(Option::is_some);
                close_partial(&mut pair);
                let result = partial.then(|| reenumerate(device));
                call!(device, Release);
                if let Some(result) = result {
                    trace.device("partial_handback", result.unwrap_or(-1));
                    handback_result(&self.name, result)?;
                }
            }
        }
        crate::player::check_cancelled(stop)?;
        if let Some(code) = iterator_error {
            bail!("USB interface enumeration failed (0x{code:08x})");
        }
        bail!(
            "last attempt {:.1} s, {polls} polls: control {}, streaming {}",
            started.elapsed().as_secs_f64(),
            pair.outcome(0),
            pair.outcome(1)
        )
    }
}

impl Drop for Dac {
    fn drop(&mut self) {
        // SAFETY: `service` is owned by this struct.
        unsafe { sys::IOObjectRelease(self.service) };
    }
}

/// Immutable observations from the original successful claim, retained across reuse.
#[derive(Clone, Copy, Debug)]
pub struct ClaimDetails {
    pub vendor: u16,
    pub product: u16,
    pub native: NativeDsd,
    pub attempts: u32,
    pub polls: u32,
    pub elapsed: Duration,
}

/// Both audio interfaces of one DAC, held open so `usbaudiod` cannot take them back.
pub struct Held {
    device: DeviceRef,
    streaming: InterfaceRef,
    pub native: NativeDsd,
    pub name: String,
    pub details: ClaimDetails,
    owns_claim: bool,
}

// The interfaces are driven from one thread at a time; the session owns them exclusively.
unsafe impl Send for Held {}

impl Held {
    /// Take ownership of the interfaces and record them where a signal handler can find
    /// them, so the DAC is handed back even on a path that runs no destructors.
    fn claim(
        device: DeviceRef,
        control: InterfaceRef,
        streaming: InterfaceRef,
        dac: &Dac,
        polls: u32,
    ) -> Self {
        let name = dac.name.clone();
        let native = dac.native;
        // Reaching here means `race` just opened both interfaces, which the previous holder
        // must therefore have closed. So an entry still sitting here belongs to a `Held`
        // that leaked, and handing that DAC back beats dropping its refs on the floor.
        release_claimed_dac();
        *CLAIMED.lock().unwrap_or_else(|error| error.into_inner()) = Some(Claim {
            device,
            control,
            streaming,
            name: name.clone(),
        });
        Self {
            device,
            streaming,
            native,
            name,
            details: ClaimDetails {
                vendor: dac.vendor,
                product: dac.product,
                native,
                attempts: 0,
                polls,
                elapsed: Duration::ZERO,
            },
            owns_claim: true,
        }
    }

    pub fn release(mut self) -> Result<()> {
        self.owns_claim = false;
        hand_back_dac()
    }

    /// Select the native DSD alternate setting and set the clock, returning what the DAC
    /// reports back. A DAC that accepts the request but reports a different rate has not
    /// done what was asked, so the readback is checked rather than assumed.
    pub fn configure(&self, dsd_rate: u32) -> Result<u32> {
        let frame_rate = dsd_rate / 32;
        // SAFETY: both interfaces are open for the lifetime of `self`.
        unsafe {
            ok(
                call!(
                    self.streaming,
                    SetAlternateInterface,
                    self.native.alt_setting
                ),
                "SetAlternateInterface",
            )?;
            self.set_clock(frame_rate)?;
            let readback = self.clock()?;
            if readback != frame_rate {
                bail!(
                    "{}: asked for {frame_rate} Hz but the clock reports {readback} Hz, so it \
                     cannot play this rate natively",
                    self.name
                );
            }
            Ok(readback)
        }
    }

    /// Release the alternate setting so the DAC returns to its PCM path.
    pub fn reset(&self) {
        // SAFETY: the interface is open until `Drop` runs.
        unsafe {
            call!(self.streaming, SetAlternateInterface, 0);
        }
    }

    unsafe fn set_clock(&self, hz: u32) -> Result<()> {
        let mut value = hz.to_le_bytes();
        let mut request = sys::IOUSBDevRequest {
            bmRequestType: REQUEST_TYPE_SET,
            bRequest: UAC2_CUR,
            wValue: CS_SAM_FREQ_CONTROL << 8,
            wIndex: (u16::from(self.native.clock_id) << 8)
                | u16::from(self.native.control_interface),
            wLength: 4,
            pData: value.as_mut_ptr().cast::<c_void>(),
            wLenDone: 0,
        };
        // SAFETY: `request` and its buffer outlive the synchronous call.
        unsafe {
            ok(
                call!(self.device, DeviceRequest, &raw mut request),
                "set sample clock",
            )
        }
    }

    unsafe fn clock(&self) -> Result<u32> {
        let mut value = [0_u8; 4];
        let mut request = sys::IOUSBDevRequest {
            bmRequestType: REQUEST_TYPE_GET,
            bRequest: UAC2_CUR,
            wValue: CS_SAM_FREQ_CONTROL << 8,
            wIndex: (u16::from(self.native.clock_id) << 8)
                | u16::from(self.native.control_interface),
            wLength: 4,
            pData: value.as_mut_ptr().cast::<c_void>(),
            wLenDone: 0,
        };
        // SAFETY: as above.
        unsafe {
            ok(
                call!(self.device, DeviceRequest, &raw mut request),
                "read sample clock",
            )?;
        }
        anyhow::ensure!(
            request.wLenDone == 4,
            "short USB clock readback: {} bytes",
            request.wLenDone
        );
        Ok(u32::from_le_bytes(value))
    }

    /// Pipe references for the data and feedback endpoints, which only exist once the
    /// alternate setting is active.
    pub fn pipes(&self) -> Result<(u8, Option<u8>)> {
        let mut data = None;
        let mut feedback = None;
        // SAFETY: the streaming interface is open and its alt setting selected.
        unsafe {
            let mut endpoints = 0_u8;
            ok(
                call!(self.streaming, GetNumEndpoints, &raw mut endpoints),
                "GetNumEndpoints",
            )?;
            for pipe in 1..=endpoints {
                let (mut direction, mut number, mut kind, mut interval) = (0_u8, 0_u8, 0_u8, 0_u8);
                let mut max_packet = 0_u16;
                let result = call!(
                    self.streaming,
                    GetPipeProperties,
                    pipe,
                    &raw mut direction,
                    &raw mut number,
                    &raw mut kind,
                    &raw mut max_packet,
                    &raw mut interval,
                );
                ok(result, "GetPipeProperties")?;
                if u32::from(kind) != sys::kUSBIsoc {
                    continue;
                }
                if u32::from(direction) == sys::kUSBOut && number == self.native.out_endpoint {
                    data = Some(pipe);
                } else if u32::from(direction) == sys::kUSBIn
                    && self.native.feedback_endpoint == Some(number | 0x80)
                {
                    feedback = Some(pipe);
                }
            }
        }
        let Some(data) = data else {
            bail!(
                "{}: native DSD alt setting exposes no isochronous output pipe",
                self.name
            );
        };
        if self.native.feedback_endpoint.is_some() && feedback.is_none() {
            bail!(
                "{}: advertised native USB clock feedback endpoint is unavailable",
                self.name
            );
        }
        Ok((data, feedback))
    }

    pub const fn streaming(&self) -> InterfaceRef {
        self.streaming
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.owns_claim {
            release_claimed_dac();
        }
    }
}

/// The refs needed to hand one DAC back, kept where a signal handler can reach them.
struct Claim {
    device: DeviceRef,
    control: InterfaceRef,
    streaming: InterfaceRef,
    name: String,
}

// SAFETY: the refs are only ever touched under CLAIMED, and `release_claimed_dac` takes the
// entry before using them, so whichever thread wins releases each exactly once.
unsafe impl Send for Claim {}

static CLAIMED: Mutex<Option<Claim>> = Mutex::new(None);

/// Hand the claimed DAC back to `usbaudiod`, if one is claimed.
///
/// `Held::drop` runs this on the normal path, but a signal handler has to call it too:
/// `std::process::exit` runs no destructors, and a DAC that is never handed back stays
/// missing from Core Audio until it is physically replugged.
pub fn release_claimed_dac() {
    if let Err(error) = hand_back_dac() {
        crate::diagnostics::output_error(format!("{error:#}"));
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct HandbackFailure(pub String);

fn handback_result(name: &str, result: Option<sys::IOReturn>) -> Result<()> {
    let Some(status) = result else {
        return Err(HandbackFailure(format!("{name}: could not reopen the DAC for handback; reconnect it before using another player")).into());
    };
    ok(status, "USBDeviceReEnumerate").map_err(|error| {
        HandbackFailure(format!(
            "{name}: DAC handback failed ({error:#}); reconnect it before using another player"
        ))
        .into()
    })
}

fn hand_back_dac() -> Result<()> {
    let claimed = CLAIMED
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take();
    let Some(claim) = claimed else {
        return Ok(());
    };
    // SAFETY: every ref was created in `race`, and taking the entry above means this runs
    // once for them.
    unsafe {
        call!(claim.streaming, SetAlternateInterface, 0);
        call!(claim.streaming, USBInterfaceClose);
        call!(claim.streaming, Release);
        call!(claim.control, USBInterfaceClose);
        call!(claim.control, Release);

        // Closing the interfaces is not enough on its own. usbaudiod only looks at a
        // device when it enumerates, so a device it lost stays lost: the DAC would
        // vanish from Core Audio until physically replugged. Re-enumerating puts it
        // through the normal matching path again and the daemon picks it back up.
        let result = reenumerate(claim.device);
        call!(claim.device, Release);
        handback_result(&claim.name, result)
    }
}

/// Open the device, ask it to re-enumerate, and close it again. `None` when the device
/// could not be opened at all, which leaves it exactly as it was.
///
/// SAFETY: `device` must be a live device ref; it is not consumed.
unsafe fn reenumerate(device: DeviceRef) -> Option<sys::IOReturn> {
    unsafe {
        let mut opened = call!(device, USBDeviceOpen);
        if opened != sys::kIOReturnSuccess as sys::IOReturn {
            opened = call!(device, USBDeviceOpenSeize);
        }
        if opened != sys::kIOReturnSuccess as sys::IOReturn {
            return None;
        }
        let result = call!(device, USBDeviceReEnumerate, 0);
        call!(device, USBDeviceClose);
        Some(result)
    }
}

/// Build a device interface for one IOKit service.
unsafe fn device_interface(service: sys::io_service_t) -> Option<DeviceRef> {
    let mut plugin: *mut sys::IOCFPlugInInterface = ptr::null_mut();
    let mut plugin_ref = &raw mut plugin;
    let mut score = 0_i32;
    // SAFETY: the plugin is destroyed before returning.
    unsafe {
        let result = sys::IOCreatePlugInInterfaceForService(
            service,
            sys::uuid::device_user_client_type(),
            sys::uuid::plugin_interface(),
            &raw mut plugin_ref,
            &raw mut score,
        );
        if result != sys::kIOReturnSuccess as sys::IOReturn || plugin_ref.is_null() {
            return None;
        }
        let mut device: *mut c_void = ptr::null_mut();
        let query = (**plugin_ref)
            .QueryInterface
            .expect("plugin provides QueryInterface");
        query(
            plugin_ref.cast::<c_void>(),
            sys::CFUUIDGetUUIDBytes(sys::uuid::device_interface_500()),
            &raw mut device,
        );
        sys::IODestroyPlugInInterface(plugin_ref);
        if device.is_null() {
            return None;
        }
        Some(device.cast::<*mut sys::IOUSBDeviceInterface500>())
    }
}

/// A CoreFoundation number holding one 32-bit value, or null if it could not be made.
///
/// SAFETY: the caller owns the result and must release it.
unsafe fn cf_number(value: i32) -> sys::CFNumberRef {
    unsafe {
        sys::CFNumberCreate(
            sys::kCFAllocatorDefault,
            sys::kCFNumberSInt32Type as sys::CFNumberType,
            ptr::from_ref(&value).cast::<c_void>(),
        )
    }
}

/// A matching dictionary for one USB device, keyed by its vendor and product id.
///
/// The ids go into the dictionary rather than being compared afterwards because the race
/// runs this every poll: matching in the kernel returns one service, where matching on the
/// class alone returns every attached USB device and costs a plugin interface for each.
///
/// SAFETY: the result is consumed by `IOServiceGetMatchingServices`, or must be released.
unsafe fn matching_device(vendor: u16, product: u16) -> sys::CFMutableDictionaryRef {
    unsafe {
        let class = CString::new("IOUSBHostDevice").expect("literal has no interior nul");
        let matching = sys::IOServiceMatching(class.as_ptr());
        if matching.is_null() {
            return matching;
        }
        for (name, value) in [(c"idVendor", vendor), (c"idProduct", product)] {
            let key = sys::CFStringCreateWithCString(
                sys::kCFAllocatorDefault,
                name.as_ptr(),
                sys::kCFStringEncodingUTF8,
            );
            let number = cf_number(i32::from(value));
            if !key.is_null() && !number.is_null() {
                // The dictionary retains both, so the refs made here are released either way.
                sys::CFDictionarySetValue(matching, key.cast(), number.cast());
            }
            if !key.is_null() {
                sys::CFRelease(key.cast());
            }
            if !number.is_null() {
                sys::CFRelease(number.cast());
            }
            if key.is_null() || number.is_null() {
                sys::CFRelease(matching.cast());
                return ptr::null_mut();
            }
        }
        matching
    }
}

/// Read only numeric properties. USB location IDs may occupy all 32 bits.
fn registry_number(service: sys::io_service_t, name: &std::ffi::CStr) -> Option<i64> {
    // SAFETY: the caller's service is borrowed. Both Create calls transfer
    // ownership here, and only a CFNumber is passed to CFNumberGetValue.
    unsafe {
        let key = sys::CFStringCreateWithCString(
            sys::kCFAllocatorDefault,
            name.as_ptr(),
            sys::kCFStringEncodingUTF8,
        );
        if key.is_null() {
            return None;
        }
        let value = sys::IORegistryEntryCreateCFProperty(service, key, sys::kCFAllocatorDefault, 0);
        sys::CFRelease(key.cast());
        if value.is_null() {
            return None;
        }
        let mut number = 0i64;
        let valid = sys::CFGetTypeID(value) == sys::CFNumberGetTypeID()
            && sys::CFNumberGetValue(
                value.cast(),
                sys::kCFNumberSInt64Type as sys::CFNumberType,
                (&raw mut number).cast(),
            ) != 0;
        sys::CFRelease(value);
        valid.then_some(number)
    }
}

fn location_id(service: sys::io_service_t) -> Option<u32> {
    registry_number(service, c"locationID").map(|id| id as u32)
}

struct Parent {
    service: sys::io_service_t,
    id: u64,
}
impl Drop for Parent {
    fn drop(&mut self) {
        // SAFETY: adopted exactly once from IOIteratorNext.
        unsafe {
            sys::IOObjectRelease(self.service);
        }
    }
}

fn find_parent(vendor: u16, product: u16, location: u32) -> Option<Parent> {
    // SAFETY: only the matching service escapes into Parent. Release every
    // other result and the iterator. Matching consumes the dictionary.
    unsafe {
        let matching = matching_device(vendor, product);
        if matching.is_null() {
            return None;
        }
        let mut iterator = 0;
        if sys::IOServiceGetMatchingServices(0, matching, &raw mut iterator) != 0 {
            return None;
        }
        let result = loop {
            let service = sys::IOIteratorNext(iterator);
            if service == 0 {
                break None;
            }
            let mut id = 0;
            if location_id(service) == Some(location)
                && sys::IORegistryEntryGetRegistryEntryID(service, &raw mut id) == 0
            {
                break Some(Parent { service, id });
            }
            sys::IOObjectRelease(service);
        };
        sys::IOObjectRelease(iterator);
        result
    }
}

fn use_registry(elapsed: Duration, last: &[Option<sys::IOReturn>; 2]) -> bool {
    elapsed < Duration::from_millis(100) || last.iter().all(Option::is_some)
}

unsafe fn close_partial(pair: &mut InterfacePair<InterfaceRef>) {
    // SAFETY: every retained slot is an open interface owned by this worker.
    unsafe {
        for interface in pair.take_open() {
            call!(interface, USBInterfaceClose);
            call!(interface, Release);
        }
    }
}

/// Slots are always [control, streaming], regardless of USB enumeration order.
/// Keep a successful half through later polls on the same attachment.
struct InterfacePair<T> {
    numbers: [u8; 2],
    open: [Option<T>; 2],
    last: [Option<sys::IOReturn>; 2],
}

impl<T> InterfacePair<T> {
    fn new(control: u8, streaming: u8) -> Self {
        Self {
            numbers: [control, streaming],
            open: [None, None],
            last: [None, None],
        }
    }

    /// The caller keeps ownership of the interface unless this returns true.
    fn try_open(&mut self, number: u8, interface: T, open: impl FnOnce() -> sys::IOReturn) -> bool {
        let Some(slot) = self.numbers.iter().position(|&n| n == number) else {
            return false;
        };
        if self.open[slot].is_some() {
            return false;
        }
        let code = open();
        self.last[slot] = Some(code);
        if code != sys::kIOReturnSuccess as sys::IOReturn {
            return false;
        }
        self.open[slot] = Some(interface);
        true
    }

    fn take_open(&mut self) -> impl Iterator<Item = T> {
        std::mem::take(&mut self.open).into_iter().flatten()
    }

    fn outcome(&self, slot: usize) -> String {
        match self.last[slot] {
            None => "never reached open".into(),
            Some(0) => "opened then released".into(),
            // kIOReturnExclusiveAccess does not identify the current owner.
            Some(code) if code as u32 == 0xe00002c5 => {
                format!("exclusive access denied (0x{code:08x})")
            }
            Some(code) => format!("open failed (0x{code:08x})"),
        }
    }
}

/// Try both roles in one enumeration. Never reopen a held role or infer an
/// interface number when GetInterfaceNumber fails.
unsafe fn open_interfaces(
    device: DeviceRef,
    service: sys::io_service_t,
    direct: bool,
    pair: &mut InterfacePair<InterfaceRef>,
    trace: &mut Timing,
    stop: &AtomicBool,
) -> Result<(), sys::IOReturn> {
    // SAFETY: both enumeration paths refer to the same verified parent.
    // Only successful opens transfer into the pair. Release all node and iterator refs.
    unsafe {
        let mut iterator = 0;
        let status = if direct {
            trace.device("children_begin", 0);
            sys::IORegistryEntryGetChildIterator(
                service,
                sys::kIOServicePlane.as_ptr().cast(),
                &raw mut iterator,
            )
        } else {
            trace.device("fallback_begin", 0);
            let mut request = sys::IOUSBFindInterfaceRequest {
                bInterfaceClass: sys::kIOUSBFindInterfaceDontCare as u16,
                bInterfaceSubClass: sys::kIOUSBFindInterfaceDontCare as u16,
                bInterfaceProtocol: sys::kIOUSBFindInterfaceDontCare as u16,
                bAlternateSetting: sys::kIOUSBFindInterfaceDontCare as u16,
            };
            call!(
                device,
                CreateInterfaceIterator,
                &raw mut request,
                &raw mut iterator
            )
        };
        trace.device(
            if direct {
                "children_ready"
            } else {
                "fallback_ready"
            },
            status,
        );
        if status != 0 {
            return Err(status);
        }
        while pair.open.iter().any(Option::is_none) && !stop.load(Ordering::Acquire) {
            let node = sys::IOIteratorNext(iterator);
            if node == 0 {
                break;
            }
            if !direct || sys::IOObjectConformsTo(node, c"IOUSBHostInterface".as_ptr()) != 0 {
                try_node(node, pair, trace);
            }
            sys::IOObjectRelease(node);
        }
        sys::IOObjectRelease(iterator);
        Ok(())
    }
}

unsafe fn try_node(
    node: sys::io_service_t,
    pair: &mut InterfacePair<InterfaceRef>,
    trace: &mut Timing,
) {
    // An early registry entry may still lack a number. In that case consult
    // the plug-in. Only its confirmed descriptor number can authorize an open.
    let reported = registry_number(node, c"bInterfaceNumber").and_then(|v| u8::try_from(v).ok());
    if let Some(number) = reported {
        let Some(slot) = pair.numbers.iter().position(|&n| n == number) else {
            return;
        };
        if pair.open[slot].is_some() {
            return;
        }
        trace.mark(["control", "streaming"][slot], "visible", number.into());
    }
    // SAFETY: node is held by the caller. Release the plugin reference on all
    // paths except a successful transfer into an empty matching slot.
    unsafe {
        let Some(interface) = interface_interface(node) else {
            trace.device("interface_plugin_failed", 0);
            return;
        };
        let mut number = 0_u8;
        let status = call!(interface, GetInterfaceNumber, &raw mut number);
        if status != 0 {
            trace.device("number_failed", status);
        }
        let confirmed = status == 0 && reported.is_none_or(|n| n == number);
        if status == 0 && !confirmed {
            trace.device("number_mismatch", number.into());
        }
        let control = pair.numbers[0];
        let kept = confirmed
            && pair.try_open(number, interface, || {
                let lane = if number == control {
                    "control"
                } else {
                    "streaming"
                };
                trace.mark(lane, "open_begin", number.into());
                let result = call!(interface, USBInterfaceOpen);
                trace.mark(lane, "open", result);
                if result == 0 {
                    return result;
                }
                let result = call!(interface, USBInterfaceOpenSeize);
                trace.mark(lane, "open_seize", result);
                result
            });
        if !kept {
            call!(interface, Release);
        }
    }
}

unsafe fn interface_interface(node: sys::io_service_t) -> Option<InterfaceRef> {
    let mut plugin: *mut sys::IOCFPlugInInterface = ptr::null_mut();
    let mut plugin_ref = &raw mut plugin;
    let mut score = 0_i32;
    // SAFETY: the plugin is destroyed before returning.
    unsafe {
        let result = sys::IOCreatePlugInInterfaceForService(
            node,
            sys::uuid::interface_user_client_type(),
            sys::uuid::plugin_interface(),
            &raw mut plugin_ref,
            &raw mut score,
        );
        if result != sys::kIOReturnSuccess as sys::IOReturn || plugin_ref.is_null() {
            return None;
        }
        let mut interface: *mut c_void = ptr::null_mut();
        let query = (**plugin_ref)
            .QueryInterface
            .expect("plugin provides QueryInterface");
        query(
            plugin_ref.cast::<c_void>(),
            sys::CFUUIDGetUUIDBytes(sys::uuid::usb_interface_500()),
            &raw mut interface,
        );
        sys::IODestroyPlugInInterface(plugin_ref);
        if interface.is_null() {
            return None;
        }
        Some(interface.cast::<*mut sys::IOUSBInterfaceInterface500>())
    }
}

/// The active configuration descriptor, including every alternate setting.
unsafe fn config_descriptor<'a>(device: DeviceRef) -> Option<&'a [u8]> {
    let mut descriptor: sys::IOUSBConfigurationDescriptorPtr = ptr::null_mut();
    // SAFETY: the descriptor is owned by IOKit and lives as long as the device interface.
    unsafe {
        if call!(
            device,
            GetConfigurationDescriptorPtr,
            0,
            &raw mut descriptor
        ) != sys::kIOReturnSuccess as sys::IOReturn
            || descriptor.is_null()
        {
            return None;
        }
        let bytes = descriptor.cast::<u8>();
        // wTotalLength sits at offset 2, little endian.
        let total = u16::from_le_bytes([*bytes.add(2), *bytes.add(3)]) as usize;
        if total < 9 {
            return None;
        }
        Some(std::slice::from_raw_parts(bytes, total))
    }
}

/// Read a string property from the IO registry, for a human-readable device name.
fn registry_string(service: sys::io_service_t, key: &str) -> Option<String> {
    let key = CString::new(key).ok()?;
    // SAFETY: every CoreFoundation object created here is released before returning.
    unsafe {
        let name = sys::CFStringCreateWithCString(
            sys::kCFAllocatorDefault,
            key.as_ptr(),
            sys::kCFStringEncodingUTF8,
        );
        if name.is_null() {
            return None;
        }
        let value =
            sys::IORegistryEntryCreateCFProperty(service, name, sys::kCFAllocatorDefault, 0);
        sys::CFRelease(name.cast());
        if value.is_null() {
            return None;
        }
        let mut buffer = [0_i8; 256];
        let copied = sys::CFStringGetCString(
            value.cast(),
            buffer.as_mut_ptr(),
            buffer.len() as i64,
            sys::kCFStringEncodingUTF8,
        );
        sys::CFRelease(value);
        if copied == 0 {
            return None;
        }
        let bytes: Vec<u8> = buffer
            .iter()
            .take_while(|b| **b != 0)
            .map(|b| *b as u8)
            .collect();
        String::from_utf8(bytes).ok()
    }
}

/// Flatten a UAC2 range report into the discrete rates it allows.
///
/// A subrange with a resolution walks from min to max in steps; one with a zero resolution
/// is a single rate, which is how clock sources usually report a fixed rate list.
fn parse_clock_ranges(report: &[u8]) -> Vec<u32> {
    let Some(count) = report.first_chunk::<2>().map(|n| u16::from_le_bytes(*n)) else {
        return Vec::new();
    };
    let mut rates = Vec::new();
    for index in 0..count as usize {
        let start = 2 + index * SUBRANGE_BYTES;
        let Some(triple) = report.get(start..start + SUBRANGE_BYTES) else {
            break;
        };
        let value = |at: usize| {
            u32::from_le_bytes([triple[at], triple[at + 1], triple[at + 2], triple[at + 3]])
        };
        let (min, max, step) = (value(0), value(4), value(8));
        if step == 0 || min == max {
            rates.push(min);
            if max != min {
                rates.push(max);
            }
            continue;
        }
        let mut rate = min;
        while rate <= max {
            rates.push(rate);
            let Some(next) = rate.checked_add(step) else {
                break;
            };
            rate = next;
        }
    }
    rates.sort_unstable();
    rates.dedup();
    rates
}

#[cfg(test)]
mod tests {
    #[test]
    fn fall_back_when_registry_scan_cannot_reach_a_role() {
        use super::{Duration, use_registry};
        let early = Duration::from_millis(99);
        let later = Duration::from_millis(100);
        assert!(use_registry(early, &[None, None]));
        assert!(!use_registry(later, &[None, None]));
        assert!(!use_registry(later, &[None, Some(0)]));
        assert!(!use_registry(later, &[Some(-1), None]));
        assert!(use_registry(later, &[Some(0), Some(-1)]));
    }

    #[test]
    fn native_roles_are_selected_by_descriptor_in_either_order() {
        for order in [[7, 2], [2, 7]] {
            let mut pair = super::InterfacePair::new(7, 2);
            assert!(!pair.try_open(0, 0, || panic!("unrelated interface")));
            for n in order {
                assert!(pair.try_open(n, n, || 0));
                assert!(!pair.try_open(n, n, || panic!("duplicate interface")));
            }
            assert_eq!(pair.open, [Some(7), Some(2)]);
            assert_eq!(pair.take_open().collect::<Vec<_>>(), [7, 2]);
            assert_eq!(pair.take_open().count(), 0);
        }
    }

    #[test]
    fn failed_control_does_not_discard_streaming_and_only_missing_role_retries() {
        let mut pair = super::InterfacePair::new(0, 1);
        assert!(!pair.try_open(0, 10, || 0xe00002c5u32 as i32));
        assert!(pair.try_open(1, 11, || 0));
        assert_eq!(pair.outcome(0), "exclusive access denied (0xe00002c5)");
        assert!(!pair.try_open(1, 12, || panic!("streaming already open")));
        assert!(pair.try_open(0, 13, || 0));
        assert_eq!(pair.open, [Some(13), Some(11)]);
    }

    #[test]
    fn disconnect_clears_a_partial_claim_before_another_attachment() {
        let mut pair = super::InterfacePair::new(0, 1);
        assert!(pair.try_open(0, 10, || 0));
        assert_eq!(pair.take_open().collect::<Vec<_>>(), [10]);
        assert!(pair.try_open(1, 21, || 0));
        assert_eq!(pair.open, [None, Some(21)]);
        assert!(pair.try_open(0, 20, || 0));
        assert_eq!(pair.open, [Some(20), Some(21)]);
    }

    use crate::output::usb::device::{names_match, parse_clock_ranges};

    #[test]
    fn handback_reports_both_reopen_and_reenumeration_failure() {
        use super::*;
        assert!(handback_result("test DAC", Some(sys::kIOReturnSuccess as _)).is_ok());
        for failed in [None, Some(-1)] {
            let error = handback_result("test DAC", failed).unwrap_err();
            let result = crate::player::with_handback::<()>(
                Err(anyhow::anyhow!("track failed")),
                Err(error),
            );
            let message = format!("{:#}", result.unwrap_err());
            assert!(
                message.contains("test DAC")
                    && message.contains("reconnect")
                    && message.contains("track failed")
            );
        }
    }

    #[test]
    fn the_core_audio_name_and_the_usb_name_of_one_device_match_either_way_round() {
        assert!(names_match("Cayin RU7", "Cayin RU7 Playback"));
        assert!(names_match("Cayin RU7 Playback", "Cayin RU7"));
        // The fragment a user would actually type.
        assert!(names_match("Cayin RU7", "ru7"));
        assert!(names_match("Cayin RU7", "CAYIN"));
    }

    #[test]
    fn a_different_device_does_not_match_and_neither_does_an_empty_name() {
        assert!(!names_match("Cayin RU7", "MacBook Pro Speakers"));
        // An empty name is contained by every string, so it must not match anything.
        assert!(!names_match("", "Cayin RU7"));
        assert!(!names_match("Cayin RU7", ""));
        assert!(!names_match("Cayin RU7", "   "));
    }

    fn subrange(min: u32, max: u32, step: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for field in [min, max, step] {
            out.extend_from_slice(&field.to_le_bytes());
        }
        out
    }

    #[test]
    fn discrete_rates_are_listed_once_each() {
        let mut report = 3_u16.to_le_bytes().to_vec();
        report.extend(subrange(44_100, 44_100, 0));
        report.extend(subrange(176_400, 176_400, 0));
        report.extend(subrange(352_800, 352_800, 0));

        assert_eq!(parse_clock_ranges(&report), [44_100, 176_400, 352_800]);
    }

    #[test]
    fn a_stepped_subrange_walks_from_min_to_max() {
        let mut report = 1_u16.to_le_bytes().to_vec();
        report.extend(subrange(44_100, 176_400, 44_100));

        assert_eq!(
            parse_clock_ranges(&report),
            [44_100, 88_200, 132_300, 176_400]
        );
    }

    #[test]
    fn a_report_shorter_than_it_claims_stops_at_what_is_there() {
        let mut report = 4_u16.to_le_bytes().to_vec();
        report.extend(subrange(352_800, 352_800, 0));

        assert_eq!(parse_clock_ranges(&report), [352_800]);
    }

    #[test]
    fn an_empty_report_yields_no_rates() {
        assert!(parse_clock_ranges(&[]).is_empty());
        assert!(parse_clock_ranges(&0_u16.to_le_bytes()).is_empty());
    }
}
