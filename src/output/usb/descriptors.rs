//! Find unambiguous high-speed UAC2 RAW_DATA paths matching our 32-bit packer.
//! RAW_DATA alone does not specify a DAC's native DSD byte order.

use anyhow::{Result, bail};

use crate::dsd::DsdFormat;

/// Class-specific interface descriptor.
const CS_INTERFACE: u8 = 0x24;
const DESC_INTERFACE: u8 = 0x04;
const DESC_ENDPOINT: u8 = 0x05;

const AUDIO_CLASS: u8 = 0x01;
const SUBCLASS_CONTROL: u8 = 0x01;
const SUBCLASS_STREAMING: u8 = 0x02;

const AC_CLOCK_SOURCE: u8 = 0x0A;
const AS_GENERAL: u8 = 0x01;
const AS_FORMAT_TYPE: u8 = 0x02;

/// `bmFormats` bit 31: the subslots carry opaque bytes, not PCM samples.
const FORMAT_TYPE_I_RAW_DATA: u32 = 1 << 31;
/// Native DSD packs 32 DSD bits per channel per frame.
const NATIVE_SUBSLOT_BYTES: u8 = 4;

/// Endpoint transfer type field of `bmAttributes`.
const TRANSFER_TYPE_MASK: u8 = 0x03;
const TRANSFER_ISOCHRONOUS: u8 = 0x01;
const ENDPOINT_DIRECTION_IN: u8 = 0x80;

/// Both the sampling frequency control and its range must be host programmable.
const CLOCK_FREQ_HOST_PROGRAMMABLE: u8 = 0x03;

/// Everything needed to drive one DAC's native DSD path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeDsd {
    pub control_interface: u8,
    pub streaming_interface: u8,
    pub alt_setting: u8,
    pub clock_id: u8,
    pub clock_validity: bool,
    pub out_endpoint: u8,
    pub feedback_endpoint: Option<u8>,
    pub max_packet: u16,
    /// Channels the alternate setting carries. A file with any other count cannot be sent
    /// down this path: the subslots would be read as a different channel order.
    pub channels: u8,
}

impl NativeDsd {
    /// Largest DSD rate this endpoint can carry, in bits per second per channel.
    pub const fn max_dsd_rate(self) -> u32 {
        // 8000 microframes per second, 8 DSD bits per byte.
        let subslots = self.max_packet as u32 / self.channels as u32;
        (subslots / NATIVE_SUBSLOT_BYTES as u32) * 32 * 8000
    }

    /// Whether this alternate setting can carry `format` as it stands. The caller names the
    /// DAC, so the message reads as one sentence about that device.
    pub fn accepts(self, format: DsdFormat) -> Result<()> {
        // The alternate setting has a fixed channel count. Sending any other count would put
        // each channel's subslots where the DAC expects a different channel's.
        if format.channels != u16::from(self.channels) {
            bail!(
                "its native DSD path carries {} channels, but this file has {}",
                self.channels,
                format.channels
            );
        }
        let max = self.max_dsd_rate();
        if format.rate.hz() > max {
            bail!(
                "its native endpoint carries at most {:.4} MHz per channel, but this file is {}",
                f64::from(max) / 1_000_000.0,
                format.rate
            );
        }
        Ok(())
    }
}

/// One descriptor in the configuration blob.
struct Descriptor<'a> {
    kind: u8,
    body: &'a [u8],
}

/// Fail the whole configuration on truncation. A missing suffix could
/// otherwise hide a second matching path or an explicit feedback endpoint.
fn next_descriptor<'a>(config: &mut &'a [u8]) -> Result<Descriptor<'a>> {
    let length = config[0] as usize;
    if length < 2 || length > config.len() {
        bail!("malformed USB descriptor length");
    }
    let (item, remaining) = config.split_at(length);
    *config = remaining;
    Ok(Descriptor {
        kind: item[1],
        body: &item[2..],
    })
}

/// What an interface descriptor says about itself, less the fields we never read.
#[derive(Clone, Copy)]
struct Interface {
    number: u8,
    alt_setting: u8,
    class: u8,
    subclass: u8,
}

impl Interface {
    fn parse(body: &[u8]) -> Option<Self> {
        // bInterfaceNumber, bAlternateSetting, bNumEndpoints, bInterfaceClass, bInterfaceSubClass
        if body.len() < 7 || body[5] != 0x20 {
            return None;
        }
        Some(Self {
            number: body[0],
            alt_setting: body[1],
            class: body[3],
            subclass: body[4],
        })
    }

    const fn is_audio_control(self) -> bool {
        self.class == AUDIO_CLASS && self.subclass == SUBCLASS_CONTROL
    }

    const fn is_audio_streaming(self) -> bool {
        self.class == AUDIO_CLASS && self.subclass == SUBCLASS_STREAMING
    }
}

/// An alternate setting that carries raw DSD, once its format descriptors agree.
#[derive(Default, Clone, Copy)]
struct Candidate {
    interface: u8,
    alt_setting: u8,
    raw_data: bool,
    terminal: u8,
    interval: u8,
    word32: bool,
    endpoints: u8,
    invalid: bool,
    asynchronous: bool,
    channels: u8,
    out_endpoint: Option<u8>,
    feedback_endpoint: Option<u8>,
    max_packet: u16,
}

impl Candidate {
    // A zero channel count is not just malformed, it would divide by zero in `max_dsd_rate`.
    fn is_native_dsd(&self) -> bool {
        self.raw_data
            && self.word32
            && !self.invalid
            && self.alt_setting != 0
            && self.endpoints == 1 + u8::from(self.feedback_endpoint.is_some())
            && (!self.asynchronous || self.feedback_endpoint.is_some())
            && self.channels > 0
            && self.out_endpoint.is_some()
    }
}

/// Locate the native DSD alternate setting and the clock that drives it.
pub fn native_settings(mut config: &[u8]) -> Result<Vec<NativeDsd>> {
    let mut control_interface = None;
    // IDs are local to an audio function. Refuse ambiguous composite
    // configurations rather than touching a different function's clock.
    let mut clocks = [0u8; 256];
    let mut terminals = [0u8; 256];
    let mut current: Option<Interface> = None;
    let mut candidate = Candidate::default();
    let mut candidates = Vec::new();

    while !config.is_empty() {
        let descriptor = next_descriptor(&mut config)?;
        match descriptor.kind {
            DESC_INTERFACE => {
                if candidate.is_native_dsd() {
                    candidates.push(candidate);
                }
                let interface = Interface::parse(descriptor.body);
                candidate = Candidate::default();
                if let Some(interface) = interface {
                    if interface.is_audio_control() {
                        if control_interface.is_some_and(|id| id != interface.number) {
                            bail!("multiple audio control interfaces cannot be mapped safely");
                        }
                        control_interface = Some(interface.number);
                    }
                    candidate.endpoints = descriptor.body[2];
                    candidate.interface = interface.number;
                    candidate.alt_setting = interface.alt_setting;
                }
                current = interface;
            }
            CS_INTERFACE => {
                let Some(interface) = current else { continue };
                let Some((&subtype, fields)) = descriptor.body.split_first() else {
                    continue;
                };
                if interface.is_audio_control() {
                    match subtype {
                        AC_CLOCK_SOURCE if fields.len() >= 3 => {
                            clocks[fields[0] as usize] = fields[2];
                        }
                        // UAC2 Input Terminal bTerminalID and bCSourceID
                        0x02 if fields.len() >= 5 => terminals[fields[0] as usize] = fields[4],
                        _ => {}
                    }
                } else if interface.is_audio_streaming()
                    && read_streaming_descriptor(subtype, fields, &mut candidate).is_none()
                {
                    candidate.invalid = true;
                }
            }
            DESC_ENDPOINT => read_endpoint(descriptor.body, &mut candidate),
            _ => {}
        }
    }
    let Some(control_interface) = control_interface else {
        bail!("device has no UAC2 audio control interface");
    };
    // Discovery without a recording (device listing and carrier probes)
    // prefers stereo. Playback always supplies the actual channel count.
    let mut paths = candidates
        .into_iter()
        .chain([candidate])
        .filter_map(|c| {
            let clock_id = terminals[c.terminal as usize];
            if !c.is_native_dsd()
                || c.terminal == 0
                || clock_id == 0
                || clocks[clock_id as usize] & CLOCK_FREQ_HOST_PROGRAMMABLE
                    != CLOCK_FREQ_HOST_PROGRAMMABLE
                || c.interval != 1
            {
                return None;
            }
            Some(NativeDsd {
                control_interface,
                streaming_interface: c.interface,
                alt_setting: c.alt_setting,
                clock_id,
                clock_validity: clocks[clock_id as usize] & 0x04 != 0,
                out_endpoint: c.out_endpoint?,
                feedback_endpoint: c.feedback_endpoint,
                max_packet: packet_capacity(c.max_packet).ok()?,
                channels: c.channels,
            })
        })
        .collect::<Vec<_>>();
    if paths.is_empty() {
        bail!("no native DSD path with a supported UAC2 RAW_DATA layout");
    }
    paths.sort_by_key(|p| {
        (
            p.channels != 2,
            p.channels,
            p.streaming_interface,
            p.alt_setting,
        )
    });
    Ok(paths)
}

pub fn select_setting(paths: &[NativeDsd], format: DsdFormat) -> Result<NativeDsd> {
    if let [only] = paths {
        only.accepts(format)?;
        return Ok(*only);
    }
    let mut compatible = paths.iter().filter(|p| p.accepts(format).is_ok());
    let Some(&selected) = compatible.next() else {
        bail!("no native DSD setting supports this rate and channel count");
    };
    if compatible.next().is_some() {
        bail!("multiple compatible native DSD settings, cannot safely choose one");
    }
    Ok(selected)
}

fn read_streaming_descriptor(subtype: u8, fields: &[u8], candidate: &mut Candidate) -> Option<()> {
    match subtype {
        // bTerminalLink, bmControls, bFormatType, bmFormats(4), bNrChannels
        AS_GENERAL => {
            let formats: [u8; 4] = fields.get(3..7)?.try_into().ok()?;
            candidate.invalid |= candidate.terminal != 0 || fields.len() < 13 || fields[0] == 0;
            candidate.terminal = fields[0];
            candidate.raw_data =
                fields[2] == 1 && u32::from_le_bytes(formats) == FORMAT_TYPE_I_RAW_DATA;
            candidate.channels = *fields.get(7)?;
        }
        // bFormatType, bSubslotSize, bBitResolution
        AS_FORMAT_TYPE => {
            candidate.invalid |= candidate.word32 || fields != [1, NATIVE_SUBSLOT_BYTES, 32];
            candidate.word32 = true;
        }
        _ => {}
    }
    Some(())
}

/// USB 2.0 high-speed isochronous wMaxPacketSize encodes up to
/// three transactions per service interval in bits 12:11.
pub(super) fn packet_capacity(raw: u16) -> Result<u16> {
    let count = 1 + ((raw >> 11) & 3);
    let bytes = raw & 0x07ff;
    if raw & 0xe000 != 0 || count > 3 || !(1..=1024).contains(&bytes) {
        bail!("invalid native USB packet size {raw:#06x}");
    }
    Ok(bytes * count)
}

fn read_endpoint(body: &[u8], candidate: &mut Candidate) {
    // bEndpointAddress, bmAttributes, wMaxPacketSize(2), bInterval
    let [address, attributes, lo, hi, interval, ..] = *body else {
        candidate.invalid = true;
        return;
    };
    let size = u16::from_le_bytes([lo, hi]);
    let usage = (attributes >> 4) & 3;
    let sync = (attributes >> 2) & 3;
    candidate.invalid |= attributes & TRANSFER_TYPE_MASK != TRANSFER_ISOCHRONOUS
        || address & 0x0f == 0
        || address & 0x70 != 0;
    if address & ENDPOINT_DIRECTION_IN == 0 {
        candidate.invalid |= usage != 0 || candidate.out_endpoint.is_some() || sync == 0;
        candidate.asynchronous = sync == 1;
        candidate.interval = interval;
        candidate.out_endpoint = Some(address);
        candidate.max_packet = size;
    } else {
        // The scheduler reads only explicit four-byte high-speed feedback.
        candidate.invalid |= usage != 1
            || sync != 0
            || size != 4
            || !(1..=16).contains(&interval)
            || candidate.feedback_endpoint.is_some();
        candidate.feedback_endpoint = Some(address);
    }
}

#[cfg(test)]
mod tests {
    use super::NativeDsd;
    use crate::dsd::{DsdFormat, DsdRate};

    fn find_native_dsd(config: &[u8]) -> anyhow::Result<NativeDsd> {
        Ok(super::native_settings(config)?[0])
    }

    fn interface(number: u8, alt: u8, endpoints: u8, subclass: u8) -> Vec<u8> {
        vec![9, 0x04, number, alt, endpoints, 0x01, subclass, 0x20, 0]
    }

    fn endpoint(address: u8, attributes: u8, max_packet: u16) -> Vec<u8> {
        let [lo, hi] = max_packet.to_le_bytes();
        vec![7, 0x05, address, attributes, lo, hi, 1]
    }

    /// The Cayin RU7's real configuration descriptor, transcribed from its USB descriptors:
    /// four PCM alternate settings and one RAW_DATA setting for native DSD.
    fn ru7() -> Vec<u8> {
        let mut config = vec![9, 0x02, 0, 0, 2, 1, 0, 0x80, 50];

        config.extend(interface(0, 0, 0, 0x01));
        // Audio control: header, clock source (ID 5, host programmable), terminals.
        config.extend([9, 0x24, 0x01, 0x00, 0x02, 0x04, 0x40, 0x00, 0x00]);
        config.extend([8, 0x24, 0x0A, 0x05, 0x03, 0x07, 0x00, 0x00]);
        config.extend([
            17, 0x24, 0x02, 0x01, 0x01, 0x01, 0x00, 0x05, 0x02, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00,
        ]);

        config.extend(interface(1, 0, 0, 0x02));
        for (alt, subslot, bits) in [(1_u8, 2_u8, 16_u8), (2, 3, 24), (3, 4, 32)] {
            config.extend(interface(1, alt, 2, 0x02));
            config.extend([
                16, 0x24, 0x01, 0x01, 0x05, 0x01, 0x01, 0x00, 0x00, 0x00, 0x02, 0x03, 0x00, 0x00,
                0x00, 0x00,
            ]);
            config.extend([6, 0x24, 0x02, 0x01, subslot, bits]);
            config.extend(endpoint(0x01, 0x05, 776));
            config.extend(endpoint(0x81, 0x11, 4));
        }
        // Alt 4: bmFormats = 0x80000000, RAW_DATA.
        config.extend(interface(1, 4, 2, 0x02));
        config.extend([
            16, 0x24, 0x01, 0x01, 0x05, 0x01, 0x00, 0x00, 0x00, 0x80, 0x02, 0x03, 0x00, 0x00, 0x00,
            0x00,
        ]);
        config.extend([6, 0x24, 0x02, 0x01, 0x04, 0x20]);
        config.extend(endpoint(0x01, 0x05, 776));
        config.extend(endpoint(0x81, 0x11, 4));
        config
    }

    #[test]
    fn reject_inconsistent_raw_layouts_and_unusable_feedback() {
        let config = ru7();
        let start = config.len() - 45;
        // Interface protocol, general type, mixed raw/PCM, word type, bit
        // resolution, output usage, feedback usage, size and interval.
        for (offset, byte) in [
            (7, 0),
            (14, 2),
            (15, 1),
            (28, 2),
            (30, 24),
            (34, 0x15),
            (41, 5),
            (42, 3),
            (44, 0),
        ] {
            let mut bad = config.clone();
            bad[start + offset] = byte;
            assert!(find_native_dsd(&bad).is_err(), "offset {offset}");
        }
    }

    #[test]
    fn missing_clock_validity_control_and_relocated_interfaces_are_supported() {
        let mut blob = ru7();
        blob[11] = 3;
        blob[32] = 3;
        let start = blob.len() - 45;
        blob[start + 2] = 6;
        blob[start + 3] = 9;
        blob[start + 33] = 0x06;
        blob[start + 40] = 0x87;
        let path = find_native_dsd(&blob).unwrap();
        assert!(!path.clock_validity);
        assert_eq!(
            (
                path.control_interface,
                path.streaming_interface,
                path.alt_setting
            ),
            (3, 6, 9)
        );
        assert_eq!((path.out_endpoint, path.feedback_endpoint), (6, Some(0x87)));
        blob.push(0);
        assert!(find_native_dsd(&blob).is_err());
    }

    #[test]
    fn match_recording_independently_of_descriptor_order() {
        let mut config = ru7();
        let stereo = config.split_off(config.len() - 45);
        let mut surround = stereo.clone();
        surround[3] = 7;
        surround[19] = 8;
        let format = DsdFormat {
            channels: 2,
            rate: DsdRate::new(2_822_400),
        };
        for (a, b) in [(&stereo, &surround), (&surround, &stereo)] {
            let blob = [config.as_slice(), a, b].concat();
            let paths = super::native_settings(&blob).unwrap();
            assert_eq!(
                super::select_setting(&paths, format).unwrap().alt_setting,
                4
            );
            assert_eq!(
                super::select_setting(
                    &paths,
                    DsdFormat {
                        channels: 8,
                        ..format
                    }
                )
                .unwrap()
                .alt_setting,
                7
            );
        }
        surround[19] = 2;
        config.extend(stereo);
        config.extend(surround);
        assert!(super::select_setting(&super::native_settings(&config).unwrap(), format).is_err());
    }

    #[test]
    fn select_the_linked_clock_and_validate_high_speed_bandwidth() {
        let mut config = ru7();
        config.splice(27..27, [8, 0x24, 0x0a, 8, 3, 7, 0, 0]);
        assert_eq!(find_native_dsd(&config).unwrap().clock_id, 5);
        let end = config.len() - 14;
        config[end + 6] = 2;
        assert!(find_native_dsd(&config).is_err());
        config[end + 6] = 1;
        config[end + 4..end + 6].copy_from_slice(&0x0a80u16.to_le_bytes());
        let native = find_native_dsd(&config).unwrap();
        assert_eq!(native.max_packet, 1280);
        assert_eq!(native.max_dsd_rate(), 40_960_000);
        for size in [0, 1025, 0x1801, 0x2001] {
            assert!(super::packet_capacity(size).is_err());
        }
        // Remove the referenced source. The unrelated programmable clock is insufficient.
        config.drain(35..43);
        assert!(find_native_dsd(&config).is_err());
    }

    #[test]
    fn the_ru7_native_dsd_path_is_found() {
        let found = find_native_dsd(&ru7()).expect("RU7 advertises native DSD");

        assert_eq!(
            found,
            NativeDsd {
                control_interface: 0,
                streaming_interface: 1,
                alt_setting: 4,
                clock_id: 5,
                clock_validity: true,
                out_endpoint: 0x01,
                feedback_endpoint: Some(0x81),
                max_packet: 776,
                channels: 2,
            }
        );
    }

    #[test]
    fn a_stereo_endpoint_carries_dsd256_but_not_a_rate_or_channel_count_past_it() {
        let found = find_native_dsd(&ru7()).expect("RU7 advertises native DSD");

        found
            .accepts(DsdFormat {
                rate: DsdRate::new(11_289_600),
                channels: 2,
            })
            .expect("DSD256 stereo fits the RU7 endpoint");
        let too_many = found
            .accepts(DsdFormat {
                rate: DsdRate::new(11_289_600),
                channels: 6,
            })
            .expect_err("six channels do not fit a two channel alternate setting");
        assert!(too_many.to_string().contains("carries 2 channels"));
        let too_fast = found
            .accepts(DsdFormat {
                rate: DsdRate::new(45_158_400),
                channels: 2,
            })
            .expect_err("DSD1024 is past what 776 bytes per microframe carry");
        assert!(too_fast.to_string().contains("24.8320 MHz"));
    }

    #[test]
    fn the_ru7_endpoint_has_room_for_dsd256_but_not_dsd1024() {
        let found = find_native_dsd(&ru7()).expect("RU7 advertises native DSD");

        // 776 bytes per microframe over two channels is 97 subslots, so 24.832 MHz.
        assert_eq!(found.channels, 2);
        assert_eq!(found.max_dsd_rate(), 24_832_000);
        assert!(found.max_dsd_rate() >= 22_579_200, "reaches DSD512");
        assert!(found.max_dsd_rate() < 45_158_400, "but not DSD1024");
    }

    #[test]
    fn a_setting_that_claims_no_channels_is_rejected_rather_than_divided_by() {
        let mut config = vec![9, 0x02, 0, 0, 2, 1, 0, 0x80, 50];
        config.extend(interface(0, 0, 0, 0x01));
        config.extend([8, 0x24, 0x0A, 0x05, 0x03, 0x07, 0x00, 0x00]);
        config.extend(interface(1, 1, 2, 0x02));
        // RAW_DATA and a native subslot, but bNrChannels is 0.
        config.extend([
            16, 0x24, 0x01, 0x01, 0x05, 0x01, 0x00, 0x00, 0x00, 0x80, 0x00, 0x03, 0x00, 0x00, 0x00,
            0x00,
        ]);
        config.extend([6, 0x24, 0x02, 0x01, 0x04, 0x20]);
        config.extend(endpoint(0x01, 0x05, 776));

        assert!(find_native_dsd(&config).is_err());
    }

    #[test]
    fn more_channels_share_the_same_microframe_and_so_reach_a_lower_rate() {
        let found = find_native_dsd(&ru7()).expect("RU7 advertises native DSD");
        let quad = NativeDsd {
            channels: 4,
            ..found
        };

        // 776 bytes over four channels is 48 whole subslots each, not the 97 stereo gets.
        assert_eq!(quad.max_dsd_rate(), 12_288_000);
        assert!(quad.max_dsd_rate() < found.max_dsd_rate());
    }

    #[test]
    fn a_pcm_only_device_is_rejected_with_a_reason() {
        let mut config = vec![9, 0x02, 0, 0, 2, 1, 0, 0x80, 50];
        config.extend(interface(0, 0, 0, 0x01));
        config.extend([8, 0x24, 0x0A, 0x05, 0x03, 0x07, 0x00, 0x00]);
        config.extend(interface(1, 1, 2, 0x02));
        config.extend([
            16, 0x24, 0x01, 0x01, 0x05, 0x01, 0x01, 0x00, 0x00, 0x00, 0x02, 0x03, 0x00, 0x00, 0x00,
            0x00,
        ]);
        config.extend([6, 0x24, 0x02, 0x01, 0x04, 0x20]);
        config.extend(endpoint(0x01, 0x05, 776));

        let error = find_native_dsd(&config).expect_err("PCM only");

        assert!(error.to_string().contains("no native DSD"), "{error}");
    }

    #[test]
    fn raw_data_in_a_non_native_subslot_is_not_accepted() {
        let mut config = vec![9, 0x02, 0, 0, 2, 1, 0, 0x80, 50];
        config.extend(interface(0, 0, 0, 0x01));
        config.extend([8, 0x24, 0x0A, 0x05, 0x03, 0x07, 0x00, 0x00]);
        config.extend(interface(1, 1, 2, 0x02));
        config.extend([
            16, 0x24, 0x01, 0x01, 0x05, 0x01, 0x00, 0x00, 0x00, 0x80, 0x02, 0x03, 0x00, 0x00, 0x00,
            0x00,
        ]);
        // Three-byte subslots cannot hold a 32-bit native DSD word.
        config.extend([6, 0x24, 0x02, 0x01, 0x03, 0x18]);
        config.extend(endpoint(0x01, 0x05, 776));

        assert!(find_native_dsd(&config).is_err());
    }

    #[test]
    fn a_truncated_descriptor_stops_the_walk_instead_of_reading_past_the_end() {
        let mut config = ru7();
        config.truncate(config.len() - 4);

        // The final endpoint is lost, so the last candidate no longer qualifies.
        assert!(find_native_dsd(&config).is_err());
        assert!(find_native_dsd(&config[..20]).is_err());
    }

    #[test]
    fn a_zero_length_descriptor_does_not_loop_forever() {
        let config = vec![9, 0x02, 0, 0, 1, 1, 0, 0x80, 50, 0, 0, 0];

        assert!(find_native_dsd(&config).is_err());
    }
}
