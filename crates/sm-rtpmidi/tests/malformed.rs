//! Packets from the network can be anything: the session, data and journal
//! parsers take random, cut-off and corrupted packets without panicking.

use sm_rtpmidi::applemidi::{self, Exchange, SessionPacket, Sync};
use sm_rtpmidi::journal::JournalHistory;
use sm_rtpmidi::recovery::{parse_journal, ReceiverState};
use sm_rtpmidi::rtp::{self, RtpHeader};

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

fn seeds() -> Vec<Vec<u8>> {
    let exchange = Exchange {
        version: 2,
        token: 0x1234_5678,
        ssrc: 0x0bad_cafe,
        name: Some("Show Master".into()),
    };
    let mut history = JournalHistory::new();
    let messages: [&[u8]; 5] = [
        &[0x90, 60, 100],
        &[0x80, 60, 0],
        &[0xB0, 7, 90],
        &[0xC0, 5],
        &[0xF0, 0x7F, 0x7F, 0x01, 0x01, 0x21, 0x02, 0x03, 0x04, 0xF7],
    ];
    for (i, m) in messages.iter().enumerate() {
        history.record(i as u64 + 1, m);
    }
    let mut journal = Vec::new();
    history.encode(1, 5, &mut journal);
    let (list, z) = rtp::encode_midi_list(&[(0, &[0x90, 60, 100]), (12, &[0xB0, 7, 90])]);
    let header = RtpHeader {
        marker: true,
        payload_type: 0x61,
        sequence: 77,
        timestamp: 123_456,
        ssrc: 0x0bad_cafe,
    };
    vec![
        applemidi::encode(&SessionPacket::Invitation(exchange.clone())),
        applemidi::encode(&SessionPacket::Accepted(exchange)),
        applemidi::encode(&SessionPacket::Sync(Sync {
            ssrc: 1,
            count: 1,
            timestamps: [10, 20, 0],
        })),
        rtp::encode_data_packet(&header, z, &list, Some(&journal)).unwrap_or_default(),
        rtp::encode_data_packet(&header, z, &list, None).unwrap_or_default(),
        journal,
        list,
    ]
}

fn parse_all(b: &[u8]) {
    let _ = applemidi::is_session_packet(b);
    let _ = applemidi::parse(b);
    if let Ok(p) = rtp::parse_data_packet(b) {
        let _ = format!("{p:?}");
    }
    let _ = rtp::parse_midi_list(b, true);
    let _ = rtp::parse_midi_list(b, false);
    let _ = rtp::split_midi(b);
    let _ = parse_journal(b);
    ReceiverState::new().record(b);
}

#[test]
fn every_parser_survives_cut_and_corrupted_packets() {
    let seeds = seeds();
    for s in &seeds {
        assert!(!s.is_empty());
        for len in 0..=s.len() {
            parse_all(&s[..len]);
        }
    }
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    for _ in 0..200_000 {
        let mut b = seeds[rng.below(seeds.len())].clone();
        for _ in 0..1 + rng.below(6) {
            if b.is_empty() {
                break;
            }
            let i = rng.below(b.len());
            match rng.below(4) {
                0 => b[i] = rng.next() as u8,
                1 => b[i] = [0x00, 0x7f, 0x80, 0xff][rng.below(4)],
                2 => b.truncate(i),
                _ => b.insert(i, rng.next() as u8),
            }
        }
        parse_all(&b);
    }
}

#[test]
fn random_bytes_never_panic() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..100_000 {
        let n = rng.below(400);
        let b: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
        parse_all(&b);
    }
}
