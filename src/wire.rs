//! Version negotiation, gaze subscription and display geometry.
use crate::display::Area;
use std::collections::BTreeSet;
use std::io::{Error, Result};

pub const GAZE: u32 = 0x500;
pub const SUBSCRIBE: u32 = 0x4c4;
pub const HELLO: u32 = 1000;
pub const READ_DISPLAY: u32 = 0x596;
pub const SET_DISPLAY: u32 = 0x5a0;

pub enum Command {
    Hello,
    Gaze,
    ReadDisplay,
    SetDisplay(Area),
}

pub fn packet(kind: u32, seq: u32, op: u32, status: u32, body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(24 + body.len());
    for word in [
        kind,
        seq,
        u32::from(kind != 0x51),
        op,
        status,
        body.len() as u32,
    ] {
        bytes.extend(word.to_be_bytes());
    }
    bytes.extend(body);
    bytes
}

pub fn field(buf: &mut Vec<u8>, code: u8, value: &[u8]) {
    buf.push(code);
    buf.extend((value.len() as u32).to_be_bytes());
    buf.extend(value);
}

pub fn number(buf: &mut Vec<u8>, value: u32) {
    field(buf, 2, &value.to_be_bytes())
}

pub fn tag(out: &mut Vec<u8>, id: u32) {
    field(out, 5, &id.to_be_bytes())
}

pub fn point(out: &mut Vec<u8>, values: &[f64]) {
    tag(out, if values.len() == 2 { 0x21f40 } else { 0x31f41 });
    for x in values {
        field(
            out,
            4,
            &((*x * 4398046511104.).round() as i64).to_be_bytes(),
        );
    }
}

pub fn request(seq: u32, cmd: Command) -> Vec<u8> {
    let mut body = vec![0, 0];
    let op = match cmd {
        Command::Hello => {
            let versions: Vec<_> = std::iter::once(9u32)
                .chain(0x10000..=0x10008)
                .flat_map(u32::to_be_bytes)
                .collect();
            field(&mut body, 23, &versions);
            HELLO
        }
        Command::Gaze => {
            number(&mut body, GAZE);
            field(&mut body, 23, &[0; 4]);
            SUBSCRIBE
        }
        Command::ReadDisplay => {
            body.clear();
            READ_DISPLAY
        }
        Command::SetDisplay(area) => {
            for corner in area.0 {
                point(&mut body, &corner);
            }
            tag(&mut body, 0x10100);
            number(&mut body, 12345);
            SET_DISPLAY
        }
    };
    let inner = packet(0x51, seq, op, 0, &body);
    let mut usb = vec![0; 4];
    usb.extend((inner.len() as u32).to_le_bytes());
    usb.extend(inner);
    usb
}

pub fn word(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().unwrap())
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Sample {
    pub gaze: Option<[f64; 2]>,
    pub eyes: Option<[[f64; 3]; 2]>,
}

struct Fields<'a>(&'a [u8]);
impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (value, rest) = self
            .0
            .split_at_checked(n)
            .ok_or_else(|| Error::other("truncated tracker field"))?;
        self.0 = rest;
        Ok(value)
    }

    fn next(&mut self) -> Result<(u8, &'a [u8])> {
        let h = self.take(5)?;
        Ok((h[0], self.take(word(&h[1..]) as usize)?))
    }

    fn integer(&mut self, expected: u8) -> Result<u32> {
        let (kind, data) = self.next()?;
        if kind != expected || data.len() != 4 {
            return Err(Error::other("unexpected tracker field type"));
        }
        Ok(word(data))
    }

    fn point<const N: usize>(&mut self) -> Result<[f64; N]> {
        let tag = self.integer(5)?;
        let mut values = [0.; N];
        for v in &mut values {
            let (kind, data) = self.next()?;
            *v = match (tag, N, kind, data.len()) {
                (0x21f40, 2, 4, 8) | (0x31f41, 3, 4, 8) => {
                    i64::from_be_bytes(data.try_into().unwrap()) as f64 / 4398046511104.
                }
                (0x21f43, 2, 3, 4) | (0x31f42, 3, 3, 4) => word(data) as i32 as f64 / 65536.,
                _ => return Err(Error::other("invalid coordinate encoding")),
            };
        }
        Ok(values)
    }

    fn skip(&mut self, depth: u8) -> Result<()> {
        let (kind, v) = self.next()?;
        if kind == 5 {
            if depth == 0 || v.len() != 4 {
                return Err(Error::other("unsupported nested field"));
            }
            for _ in 0..word(v) >> 16 {
                self.skip(depth - 1)?;
            }
        }
        Ok(())
    }
}

pub fn display_area(body: &[u8]) -> Result<Area> {
    let mut f = Fields(body);
    if f.take(2)? != [0, 0] {
        return Err(Error::other("unexpected display prefix"));
    }
    let area = Area([f.point()?, f.point()?, f.point()?]);
    // Only accept bare corners or the complete, known display end marker.
    if !f.0.is_empty() && (f.integer(5)? != 0x10100 || f.integer(2)? != 12345 || !f.0.is_empty()) {
        return Err(Error::other("unexpected display end marker"));
    }
    Ok(area)
}

// Only status and presence evidence leaves the decoder alongside validated data.
pub struct Observation {
    pub flags: [Option<u32>; 34],
    pub gaze_present: bool,
    pub pair_present: bool,
    pub plausible: bool,
    pub unfiltered_on_screen: bool,
    pub per_eye_on_screen: [bool; 2],
}

pub fn decode(body: &[u8]) -> Result<Sample> {
    Ok(decode_observed(body)?.0)
}

pub fn decode_observed(body: &[u8]) -> Result<(Sample, Observation)> {
    let mut f = Fields(body);
    f.take(2)?;
    let row = f.integer(5)?;
    if row & 0xffff != 3000 || !(1..=128).contains(&(row >> 16)) {
        return Err(Error::other("invalid gaze row"));
    }
    let mut seen = BTreeSet::new();
    let mut gaze = None;
    let mut origins = [None; 2];
    let mut flags = [None; 34];
    let mut per_eye_on_screen = [false; 2];
    let mut unfiltered_on_screen = false;
    let within = |p: [f64; 2]| p.into_iter().all(|v| (0.0..=1.0).contains(&v));
    for _ in 0..row >> 16 {
        if f.integer(5)? != 0x20bb9 {
            return Err(Error::other("invalid column tag"));
        }
        let id = f.integer(2)?;
        if !seen.insert(id) {
            return Err(Error::other("duplicate gaze column"));
        }
        match id {
            2 => origins[0] = Some(f.point()?),
            8 => origins[1] = Some(f.point()?),
            0x15 | 0x16 | 0x1b => flags[id as usize] = Some(f.integer(2)?),
            0x07 | 0x0d | 0x1d..=0x1f | 0x21 => {
                let (kind, bytes) = f.next()?;
                if matches!(kind, 1 | 2) && bytes.len() == 4 {
                    flags[id as usize] = Some(word(bytes));
                }
            }
            5 => per_eye_on_screen[0] = within(f.point()?),
            11 => per_eye_on_screen[1] = within(f.point()?),
            0x20 => unfiltered_on_screen = within(f.point()?),
            0x1c => gaze = Some(f.point()?),
            _ => f.skip(2)?,
        }
    }
    if !f.0.is_empty() {
        return Err(Error::other("unexpected trailing gaze bytes"));
    }
    let pair = origins[0].zip(origins[1]).map(|(a, b)| [a, b]);
    let observation = Observation {
        flags,
        gaze_present: gaze.is_some(),
        pair_present: pair.is_some(),
        plausible: pair.and_then(crate::motion::measure).is_some(),
        unfiltered_on_screen,
        per_eye_on_screen,
    };
    let sample = Sample {
        gaze: gaze.filter(|_| flags[0x1b] == Some(1)),
        eyes: pair.filter(|_| flags[0x15] == Some(1) && flags[0x16] == Some(1)),
    };
    Ok((sample, observation))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_query_reads_only_and_reports_physical_edge_lengths() {
        let query = request(2, Command::ReadDisplay);
        assert_eq!(&query[20..], &[0, 0, 5, 150, 0, 0, 0, 0, 0, 0, 0, 0]);
        let mut data = vec![0, 0];
        for corner in [[-250i64, 310, 0], [250, 310, 0], [-250, 10, 0]] {
            field(&mut data, 5, &0x31f41u32.to_be_bytes());
            for v in corner {
                field(&mut data, 4, &(v << 42).to_be_bytes());
            }
        }
        assert_eq!(display_area(&data).unwrap().size(), [500., 300.]);
        assert!(display_area(&data[..data.len() - 1]).is_err());
    }

    #[test]
    fn display_write_has_three_signed_q42_points_and_display_tag() {
        let area = Area([[-298.5, 346., 0.], [298.5, 346., 0.], [-298.5, 10., 0.]]);
        let bytes = request(3, Command::SetDisplay(area));
        let mut expected = vec![
            0, 0, 0, 0, 188, 0, 0, 0, 0, 0, 0, 81, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 5, 160, 0, 0, 0,
            0, 0, 0, 0, 164, 0, 0,
        ];
        for half_mm in [[-597i64, 692, 0], [597, 692, 0], [-597, 20, 0]] {
            expected.extend([5, 0, 0, 0, 4, 0, 3, 31, 65]);
            for v in half_mm {
                expected.extend([4, 0, 0, 0, 8]);
                expected.extend((v << 41).to_be_bytes());
            }
        }
        expected.extend([5, 0, 0, 0, 4, 0, 1, 1, 0, 2, 0, 0, 0, 4, 0, 0, 48, 57]);
        assert_eq!(bytes, expected);
        assert_eq!(display_area(&bytes[32..]).unwrap(), area);
        for n in 179..196 {
            assert!(display_area(&bytes[32..n]).is_err());
        }
        for i in [32, 33, 178, 186, 187, 195] {
            let mut malformed = bytes.clone();
            malformed[i] ^= 1;
            assert!(display_area(&malformed[32..]).is_err());
        }
        expected.push(0);
        assert!(display_area(&expected[32..]).is_err());
    }

    #[test]
    fn probe_distinguishes_missing_fields_from_rejected_coordinates() {
        let mut body = vec![0, 0];
        field(&mut body, 5, &0x60bb8u32.to_be_bytes());
        for (id, value) in [(0x15, 1), (0x16, 0), (0x1b, 0), (0x1d, 1), (7, 4), (13, 0)] {
            field(&mut body, 5, &0x20bb9u32.to_be_bytes());
            number(&mut body, id);
            number(&mut body, value);
        }
        let (sample, info) = decode_observed(&body).unwrap();
        assert!(sample.gaze.is_none() && sample.eyes.is_none());
        assert_eq!(info.flags[0x15], Some(1));
        assert_eq!(info.flags[0x16], Some(0));
        assert_eq!(info.flags[0x1f], None);
        assert_eq!(info.flags[7], Some(4));
        assert!(!info.gaze_present && !info.pair_present);
    }

    #[test]
    fn subscription_matches_usb_and_ttp_framing() {
        let bytes = request(7, Command::Gaze);
        assert_eq!(&bytes[..8], &[0, 0, 0, 0, 44, 0, 0, 0]);
        assert_eq!(
            &bytes[8..32],
            &[
                0, 0, 0, 81, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 4, 196, 0, 0, 0, 0, 0, 0, 0, 20
            ]
        );
        assert_eq!(
            &bytes[32..],
            &[0, 0, 2, 0, 0, 0, 4, 0, 0, 5, 0, 23, 0, 0, 0, 4, 0, 0, 0, 0]
        );
        let hello = request(0, Command::Hello);
        assert_eq!(hello.len(), 79);
        assert_eq!(&hello[75..], &[0, 1, 0, 8]);
    }

    #[test]
    fn gaze_requires_both_a_point_and_its_valid_flag() {
        let mut row = vec![
            0, 0, 5, 0, 0, 0, 4, 0, 2, 11, 184, 5, 0, 0, 0, 4, 0, 2, 11, 185, 2, 0, 0, 0, 4, 0, 0,
            0, 27, 2, 0, 0, 0, 4, 0, 0, 0, 1, 5, 0, 0, 0, 4, 0, 2, 11, 185, 2, 0, 0, 0, 4, 0, 0, 0,
            28, 5, 0, 0, 0, 4, 0, 2, 31, 64, 4, 0, 0, 0, 8, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 8,
            0, 0, 3, 0, 0, 0, 0, 0,
        ];
        assert_eq!(decode(&row).unwrap().gaze, Some([0.25, 0.75]));
        for n in 0..row.len() {
            assert!(decode(&row[..n]).is_err());
        }
        row[37] = 0;
        assert_eq!(decode(&row).unwrap().gaze, None);
        row[4..7].fill(255);
        assert!(decode(&row).is_err());
    }
}
