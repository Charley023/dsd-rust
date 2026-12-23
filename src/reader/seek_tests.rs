//! Reader regressions through the same queue and packers used for playback.
use super::{TrackRef, open, tracks_of};
use crate::{engine::Repeat, native, sequence::Sequence};
use std::{fs, path::Path};

const A: &[u8] = include_bytes!("../../tests/fixtures/stereo-predictor.dst");
const B: &[u8] = include_bytes!("../../tests/fixtures/stereo-predictor-2.dst");
const FRAME: usize = 4704; // DSD64 bytes/channel in 1/75 s

// Each packet is (absolute frame number, total packets in frame, data).
// A count of zero denotes a continuation with no frame header.
fn sector(packets: &[(u32, u8, &[u8])]) -> Vec<u8> {
    let starts = packets.iter().filter(|p| p.1 != 0).count();
    let mut bytes = vec![((packets.len() << 5) | (starts << 2) | 1) as u8];
    for &(_, count, data) in packets {
        let header = if count == 0 { 0x1000 } else { 0x9000 };
        bytes.extend((header | data.len() as u16).to_be_bytes());
    }
    for &(time, count, _) in packets {
        if count != 0 {
            bytes.extend([
                (time / 4500) as u8,
                (time / 75 % 60) as u8,
                (time % 75) as u8,
                count << 2,
            ]);
        }
    }
    for &(_, _, data) in packets {
        bytes.extend_from_slice(data);
    }
    assert!(bytes.len() <= 2048);
    bytes.resize(2048, 0);
    bytes
}

fn image(path: &Path, tracks: &[(u32, u32, u32, u32)], sectors: &[Vec<u8>]) -> Vec<TrackRef> {
    let mut disc = vec![0; 520 * 2048];
    let master = &mut disc[510 * 2048..];
    master[..8].copy_from_slice(b"SACDMTOC");
    master[64..68].copy_from_slice(&520u32.to_be_bytes());
    master[84..86].copy_from_slice(&4u16.to_be_bytes());
    disc.extend(super::sacd::toc::tests::area_toc(tracks, &[]));
    for packet in sectors {
        disc.extend(packet);
    }
    fs::write(path, disc).unwrap();
    tracks_of(path).unwrap()
}

// The original input to the independent DST encoder, generated without the decoder.
fn reference(periods: &[[usize; 2]], skip: usize, slot: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for start in (skip..periods.len() * FRAME).step_by(slot) {
        for period in periods[start / FRAME] {
            for byte in start..start + slot {
                let first = byte % FRAME * 8 + 1;
                out.push(
                    (first..first + 8).fold(0u8, |v, n| (v << 1) | ((n - n / period) & 1) as u8),
                );
            }
        }
    }
    out
}

fn check_suffix(tracks: &[TrackRef], periods: &[[usize; 2]], offset: usize) {
    for slot in [2, 4] {
        let run = Sequence::new(tracks, 0, Repeat::Off);
        let mut src = run.source((slot * 8) as u64).unwrap();
        let mut bytes = Vec::new();
        if slot == 2 {
            assert_eq!(
                src.seek((offset / slot) as u64).unwrap(),
                (offset / slot) as u64
            );
            let mut words = Vec::new();
            while src.read(&mut words).unwrap() != 0 {}
            for word in words {
                bytes.extend((word as u16).to_be_bytes());
            }
        } else {
            let mut src = src.into_dsd().unwrap();
            assert_eq!(src.seek(offset as u64).unwrap(), offset as u64);
            let mut planes = vec![vec![0; src.chunk_bytes()].into_boxed_slice(); 2];
            loop {
                let n = src.read(&mut planes).unwrap();
                if n == 0 {
                    break;
                }
                native::pack_planes(&[&planes[0][..n], &planes[1][..n]], &mut bytes);
            }
        }
        let expected = reference(periods, offset, slot);
        assert_eq!(bytes.len(), expected.len());
        assert!(bytes == expected, "wrong payload at {offset}, slot {slot}");
    }
}

const PA: [usize; 2] = [1009, 2017];
const PB: [usize; 2] = [137, 331];

#[test]
fn sacd_two_starts_in_the_last_sector() {
    let dir = crate::test_dir::tempdir().unwrap();
    let tracks = image(
        &dir.path().join("dual.iso"),
        &[(524, 1, 0, 2)],
        &[sector(&[(0, 1, A), (1, 1, B)])],
    );
    for offset in [0, FRAME - 4, FRAME, FRAME + 100, 2 * FRAME - 4, 2 * FRAME] {
        check_suffix(&tracks, &[PA, PB], offset);
    }
}

#[test]
fn sacd_continuations_and_overlapping_track_sectors() {
    let dir = crate::test_dir::tempdir().unwrap();
    let t = 4574; // cross a second boundary at a nonzero disc offset
    let tracks = image(
        &dir.path().join("shared.iso"),
        &[(524, 2, t, 3), (525, 2, t + 3, 2)],
        &[
            sector(&[(t, 2, &A[..60])]),
            sector(&[
                (0, 0, &A[60..]),
                (t + 1, 1, B),
                (t + 2, 1, A),
                (t + 3, 2, &B[..300]),
            ]),
            sector(&[(0, 0, &B[300..]), (t + 4, 1, A)]),
        ],
    );
    for offset in [0, 64, FRAME, 2 * FRAME, 2 * FRAME + 12] {
        check_suffix(&tracks, &[PA, PB, PA, PB, PA], offset);
    }
    for offset in [0, 24, FRAME, FRAME + 16] {
        check_suffix(&tracks[1..], &[PB, PA], offset);
    }
}

#[test]
fn sacd_plain_dsd_seeks_past_continuation_only_sectors() {
    let dir = crate::test_dir::tempdir().unwrap();
    let periods = [PA, PB, PA];
    // Plain DSD interleaves one byte per channel. Each frame spans five
    // sectors. Only the first has a timecode, with no DST packet count.
    let data = reference(&periods, 0, 1);
    let mut sectors = Vec::new();
    for (frame, payload) in data.chunks_exact(2 * FRAME).enumerate() {
        for (index, chunk) in payload.chunks(2000).enumerate() {
            let mut bytes = if index == 0 {
                vec![0x24, 0x90, 0, 1, 0, frame as u8]
            } else {
                vec![0x20, 0x10, 0]
            };
            bytes[1] |= (chunk.len() >> 8) as u8;
            bytes[2] = chunk.len() as u8;
            bytes.extend(chunk);
            bytes.resize(2048, 0);
            sectors.push(bytes);
        }
    }
    let tracks = image(&dir.path().join("raw.iso"), &[(524, 15, 4500, 3)], &sectors);
    for offset in [0, FRAME - 4, FRAME, FRAME + 2020, 2 * FRAME, 3 * FRAME - 4] {
        check_suffix(&tracks, &periods, offset);
    }
}

#[test]
fn sacd_missing_or_duplicate_frame_cannot_substitute_another_timecode() {
    let dir = crate::test_dir::tempdir().unwrap();
    for time in [0, 2] {
        let tracks = image(
            &dir.path().join("gap.iso"),
            &[(524, 1, 0, 2)],
            &[sector(&[(0, 1, A), (time, 1, B)])],
        );
        let mut src = open(&tracks[0]).unwrap();
        let mut words = vec![];
        assert_eq!(src.read(&mut words).unwrap(), FRAME / 2);
        assert!(src.read(&mut words).is_err());
        assert_eq!(words.len(), FRAME);
        assert!(src.seek((FRAME / 2) as u64).is_err());
    }
}

#[test]
fn mixed_cue_rejects_shared_audio_and_data_files() {
    let dir = crate::test_dir::tempdir().unwrap();
    let path = dir.path().join("mixed.cue");
    fs::write(
        dir.path().join("side.flac"),
        include_bytes!("../../tests/fixtures/cue-blocks.flac"),
    )
    .unwrap();
    for modes in [
        ["AUDIO", "MODE1/2352", "AUDIO"],
        ["MODE1/2048", "AUDIO", "AUDIO"],
        ["AUDIO", "AUDIO", "MODE2/2352"],
    ] {
        let mut text = String::from("FILE side.flac WAVE\n");
        for (i, mode) in modes.iter().enumerate() {
            text.push_str(&format!("TRACK 0{} {mode}\nINDEX 01 00:00:0{i}\n", i + 1));
        }
        fs::write(&path, text).unwrap();
        assert!(format!("{:#}", tracks_of(&path).unwrap_err()).contains("mixed-mode"));
        assert!(open(&TrackRef::of_disc(path.clone(), 2)).is_err());
    }
}

#[test]
fn mixed_cue_checks_repeated_files_and_preserves_separate_audio() {
    let dir = crate::test_dir::tempdir().unwrap();
    let path = dir.path().join("mixed.cue");
    fs::write(dir.path().join("side.flac"), variable_flac()).unwrap();
    for data in ["side.wav", "./side.flac", "side.bin"] {
        fs::write(&path, format!("FILE side.wav WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:01\nFILE {data} BINARY\nTRACK 02 MODE1/2352\nTITLE Data\nINDEX 01 00:00:02\n")).unwrap();
        if data != "side.bin" {
            assert!(format!("{:#}", tracks_of(&path).unwrap_err()).contains("mixed-mode"));
            continue;
        }
        let tracks = tracks_of(&path).unwrap();
        assert_eq!(tracks.len(), 1);
        let mut src = Sequence::new(&tracks, 0, Repeat::Off).source(1).unwrap();
        let mut out = vec![];
        while src.read(&mut out).unwrap() != 0 {}
        assert_eq!(out, ramp(588, 1331));
    }
}

fn ramp(start: i32, end: i32) -> Vec<i32> {
    (start..end)
        .flat_map(|i| [(13 * i - 400) << 8, (500 - 7 * i) << 8])
        .collect()
}

#[test]
fn flac_fixed_short_tail_checks_seek_points_before_output() {
    let dir = crate::test_dir::tempdir().unwrap();
    let path = dir.path().join("fixed.flac");
    let mut file = *include_bytes!("../../tests/fixtures/stereo-ramp-seek.flac");
    for sample in [64, 63, 65] {
        file[53] = sample;
        fs::write(&path, file).unwrap();
        let mut src = open(&TrackRef::file(path.clone())).unwrap();
        let mut out = Vec::new();
        if sample == 64 {
            for start in [75, 64, 95, 0] {
                assert_eq!(src.seek(start).unwrap(), start);
                out.clear();
                while src.read(&mut out).unwrap() != 0 {}
                assert_eq!(out, ramp(start as i32, 96));
            }
        } else {
            assert!(src.seek(75).is_err(), "accepted sample {sample}");
        }
    }
}

// Variable-block verbatim stereo. The first tick of the middle CUE window
// is sample 588, inside the second block. Its end (1176) is inside the third.
fn variable_flac() -> Vec<u8> {
    use super::flac::tests::{crc, streaminfo};
    let mut file = b"fLaC\x00\0\0\x22".to_vec();
    let mut info = streaminfo(44_100, 16, 2, 1331);
    info[..2].copy_from_slice(&67u16.to_be_bytes());
    info[2..4].copy_from_slice(&512u16.to_be_bytes());
    file.extend(info);
    file.extend([0x83, 0, 0, 18]);
    file.extend(512u64.to_be_bytes());
    file.extend([0; 8]);
    file.extend(320u16.to_be_bytes());
    for (start, len) in [(0u16, 512u16), (512, 320), (832, 432), (1264, 67)] {
        if start == 512 {
            let offset = file.len() as u64 - 64;
            file[54..62].copy_from_slice(&offset.to_be_bytes());
        }
        let mut frame = vec![0xff, 0xf9, 0x79, 0x18];
        if start == 0 {
            frame.push(0);
        } else {
            frame.extend([0xc0 | (start >> 6) as u8, 0x80 | (start & 63) as u8]);
        }
        frame.extend((len - 1).to_be_bytes());
        frame.push((crc(&frame, 0x0700) >> 8) as u8);
        for ch in 0..2 {
            frame.push(2); // verbatim
            for i in start..start + len {
                let x = if ch == 0 {
                    i as i16 * 13 - 400
                } else {
                    500 - i as i16 * 7
                };
                frame.extend(x.to_be_bytes());
            }
        }
        frame.extend(crc(&frame, 0x8005).to_be_bytes());
        file.extend(frame);
    }
    file
}

#[test]
fn flac_variable_seeks_and_bounded_spans_return_exact_codes() {
    let dir = crate::test_dir::tempdir().unwrap();
    let path = dir.path().join("side.flac");
    let cue = dir.path().join("side.cue");
    fs::write(&cue, "FILE side.flac WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:00:01\nTRACK 03 AUDIO\nINDEX 01 00:00:02\n").unwrap();
    let mut data = variable_flac();
    for table in [true, false] {
        if !table {
            data.drain(42..64);
            data[4] = 0x80;
        }
        fs::write(&path, &data).unwrap();
        let mut src = open(&TrackRef::file(path.clone())).unwrap();
        for start in [588, 512, 1265, 831, 0, 1331] {
            assert_eq!(src.seek(start).unwrap(), start);
            let mut out = vec![];
            while src.read(&mut out).unwrap() != 0 {}
            assert_eq!(out, ramp(start as i32, 1331));
        }
        let track = TrackRef::of_disc(cue.clone(), 2);
        let mut src = Sequence::new(&[track], 0, Repeat::Off).source(1).unwrap();
        for (i, start) in [0, 7, 587, 0].into_iter().enumerate() {
            if i != 0 {
                assert_eq!(src.seek(start).unwrap(), start);
            }
            let mut out = vec![];
            while src.read(&mut out).unwrap() != 0 {}
            assert_eq!(out, ramp(588 + start as i32, 1176));
        }
    }
}

#[test]
fn flac_variable_bad_seek_points_never_reach_a_cue_window() {
    let dir = crate::test_dir::tempdir().unwrap();
    let path = dir.path().join("side.flac");
    let cue = dir.path().join("side.cue");
    fs::write(&cue, "FILE side.flac WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nINDEX 01 00:00:01\nTRACK 03 AUDIO\nINDEX 01 00:00:02\n").unwrap();
    let file = variable_flac();
    let point = u64::from_be_bytes(file[54..62].try_into().unwrap());
    for (sample, offset) in [
        (511u64, point),
        (513, point),
        (512, 0),                           // valid earlier frame
        (512, point + 9 + 2 + 320 * 4 + 2), // valid later frame
        (512, point + 1),
        (512, 100000),
        (512, u64::MAX),
    ] {
        let mut data = file.clone();
        data[46..54].copy_from_slice(&sample.to_be_bytes());
        data[54..62].copy_from_slice(&offset.to_be_bytes());
        fs::write(&path, data).unwrap();
        let track = TrackRef::of_disc(cue.clone(), 2);
        let mut src = Sequence::new(&[track], 0, Repeat::Off).source(1).unwrap();
        let mut out = vec![123];
        assert!(
            src.read(&mut out).is_err(),
            "sample {sample}, offset {offset}"
        );
        assert_eq!(out, [123]);
    }
}

#[test]
fn dst_impossible_packet_sequences_never_replace_a_frame() {
    let dir = crate::test_dir::tempdir().unwrap();
    let mut zero = sector(&[(0, 1, A)]);
    zero[6] = 0;
    let mut switched = sector(&[(0, 0, &A[60..])]);
    switched[0] &= !1;
    for (i, packets) in [
        vec![zero, sector(&[(0, 0, A)]), sector(&[(0, 1, B)])],
        vec![sector(&[(0, 2, A), (0, 1, B)])],
        vec![sector(&[(0, 2, &A[..60])]), switched],
        vec![sector(&[(0, 2, A), (0, 0, &[])])],
        vec![sector(&[(0, 2, A)])],
    ]
    .into_iter()
    .enumerate()
    {
        let tracks = image(
            &dir.path().join("bad.iso"),
            &[(524, packets.len() as u32, 0, 1)],
            &packets,
        );
        assert!(open(&tracks[0]).is_err(), "case {i}");
    }
}

#[test]
fn dst_continuations_are_only_skipped_at_an_initial_boundary() {
    let dir = crate::test_dir::tempdir().unwrap();
    let tracks = image(
        &dir.path().join("orphan.iso"),
        &[(524, 2, 0, 2)],
        &[
            sector(&[(0, 0, &B[300..]), (0, 1, A)]),
            sector(&[(0, 0, &A[60..]), (1, 1, B)]),
        ],
    );
    let mut src = open(&tracks[0]).unwrap();
    let mut out = vec![];
    assert_eq!(src.read(&mut out).unwrap(), FRAME / 2);
    assert!(src.read(&mut out).is_err());
    assert_eq!(out.len(), FRAME);
}

#[test]
fn dst_undercounted_last_frame_cannot_hide_an_extra_packet() {
    let dir = crate::test_dir::tempdir().unwrap();
    let tracks = image(
        &dir.path().join("extra.iso"),
        &[(524, 1, 0, 1)],
        &[sector(&[(0, 1, A), (0, 0, &[0x01])])],
    );
    assert!(open(&tracks[0]).is_err());
}

#[test]
fn dst_max_packet_count_preserves_every_bit() {
    let dir = crate::test_dir::tempdir().unwrap();
    let mut packets = vec![sector(&[(0, 31, &A[..1])])];
    for i in 1..30 {
        packets.push(sector(&[(0, 0, &A[i..i + 1])]));
    }
    packets.push(sector(&[(0, 0, &A[30..])]));
    let tracks = image(&dir.path().join("full.iso"), &[(524, 31, 0, 1)], &packets);
    check_suffix(&tracks, &[PA], 0);
}

#[test]
fn sacd_track_cannot_extend_beyond_image() {
    let dir = crate::test_dir::tempdir().unwrap();
    let tracks = image(
        &dir.path().join("short.iso"),
        &[(524, 2, 0, 2)],
        &[sector(&[(0, 1, A)])],
    );
    assert!(open(&tracks[0]).is_err());
}
