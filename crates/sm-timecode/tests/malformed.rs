//! Incoming timecode can be anything: MTC messages of any shape and LTC
//! audio full of noise never make the readers panic.

use sm_timecode::mtc_in::parse_full_frame;
use sm_timecode::{full_frame_message, FrameRate, LtcDecoder, MtcReceiver, Timecode};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

#[test]
fn mtc_messages_of_any_shape_are_survived() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let mut rx = MtcReceiver::new();
    let full = full_frame_message(
        Timecode {
            hours: 1,
            minutes: 2,
            seconds: 3,
            frames: 4,
        },
        FrameRate::F25,
    )
    .to_vec();
    for at in 0..300_000u64 {
        let msg: Vec<u8> = match rng.below(4) {
            0 => vec![0xF1, rng.next() as u8],
            1 => {
                let mut m = full.clone();
                let i = rng.below(m.len());
                m[i] = rng.next() as u8;
                m.truncate(rng.below(m.len() + 1));
                m
            }
            2 => vec![0xF1, (rng.below(8) as u8) << 4 | rng.below(16) as u8],
            _ => (0..rng.below(16)).map(|_| rng.next() as u8).collect(),
        };
        let _ = parse_full_frame(&msg);
        let _ = rx.push(&msg, at * 480);
    }
}

#[test]
fn ltc_noise_and_extremes_are_survived() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for rate in [8_000, 44_100, 48_000, 192_000] {
        let mut dec = LtcDecoder::new(rate);
        let mut out = Vec::new();
        for _ in 0..200 {
            let n = rng.below(4096);
            let block: Vec<f32> = (0..n)
                .map(|_| match rng.below(20) {
                    0 => f32::NAN,
                    1 => f32::INFINITY,
                    2 => f32::NEG_INFINITY,
                    3 => 0.0,
                    _ => (rng.next() as i32) as f32 / i32::MAX as f32,
                })
                .collect();
            dec.push(&block, &mut out);
            out.clear();
        }
    }
}
