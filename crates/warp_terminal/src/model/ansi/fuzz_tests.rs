use std::{env, io, panic};

use super::{MAX_CONTROL_BYTES, MockHandler, Processor};

const CORPUS: &[&[u8]] = &[
    b"",
    b"\x00\x07\t\r\n\x1b(0lqqk\x1b(B",
    b"\x1b[38:2::1:2:3mRGB\x1b[0m",
    b"\x1b[999999999999999999999;65536H\x1b[0I",
    b"\x1b[?2026h\x1b[?2\x00026h",
    b"\x1b[?2026hframe\x1b[?2026l",
    b"\x1b[?2026h\x1b]2;partial",
    b"\x1b]52;c;YQ==\x07",
    b"\x1b]8;id=a;https://example.invalid\x1b\\label\x1b]8;;\x1b\\",
    b"\x1b]7;file://remote.invalid/path\x07",
    b"\x1b]1337;File=inline=1:AA==\x07",
    b"\x1b]777;notify;title;body\x07",
    b"\x1bP$f{\"hook\":\"Clear\",\"value\":{}}\x1b\\",
    b"\x1bP$d7b7d\x9c",
    b"\x1bP$qm\x1b\\",
    b"\x1b_Ga=T,f=32,s=1,v=1;AQIDBA==\x1b\\",
    b"\x1b_Gm=1;AAAA",
    "e\u{301}界👩‍💻".as_bytes(),
    b"\xf0\x9f\x8c",
    b"\xed\xa0\x80\xff\x80",
    b"\x1b[1;2:3;4;5;6;7;8;9;10;11;12;13;14;15;16;17;18u",
    b"\x1b]2;\x18\x1bP$f{\x1a\x1b_",
];

// A fixed PRNG keeps a failing seed reproducible across rand upgrades.
struct Mutator(u64);

impl Mutator {
    fn index(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % count as u64) as usize
    }

    fn mutate(&mut self) -> Vec<u8> {
        let mut bytes = CORPUS[self.index(CORPUS.len())].to_vec();
        for _ in 0..=self.index(16) {
            let at = self.index(bytes.len() + 1);
            let byte = self.index(256) as u8;
            match self.index(6) {
                0 => bytes.truncate(at),
                1 => {
                    let control = CORPUS[self.index(CORPUS.len())];
                    bytes.splice(at..at, control.iter().copied());
                }
                2 if at < bytes.len() => bytes[at] ^= 1 << self.index(8),
                3 if at < bytes.len() => {
                    bytes.remove(at);
                }
                4 => {
                    bytes.splice(at..at, std::iter::repeat_n(byte, self.index(256)));
                }
                _ => bytes.insert(at, byte),
            }
        }
        bytes
    }
}

fn parse(bytes: &[u8], width: usize) -> MockHandler {
    let mut handler = MockHandler::default();
    let mut parser = Processor::new();
    for chunk in bytes.chunks(width) {
        parser.parse_bytes(&mut handler, chunk, &mut io::sink());
    }
    parser.finish_sync_output(&mut handler, &mut io::sink());
    assert_eq!(parser.sync_output_buffer_len(), None);
    assert!(parser.state.dcs_data.data.bytes.len() <= MAX_CONTROL_BYTES);
    assert!(parser.state.apc_data.bytes.len() <= MAX_CONTROL_BYTES);
    parser.parse_bytes(&mut handler, b"\x18\x1b\\\x18ready", &mut io::sink());
    assert!(handler.printed.ends_with("ready"));
    handler
}

fn check(bytes: &[u8]) {
    let expected = parse(bytes, usize::MAX);
    for width in [1, 7] {
        let actual = parse(bytes, width);
        assert_eq!(actual.printed, expected.printed);
        assert_eq!(actual.title, expected.title);
        assert_eq!(actual.clipboard_writes, expected.clipboard_writes);
        assert_eq!(actual.hyperlink_events, expected.hyperlink_events);
        assert_eq!(actual.cwd_updates, expected.cwd_updates);
        assert_eq!(
            actual.pluggable_notifications,
            expected.pluggable_notifications
        );
        assert_eq!(actual.d_proto_hooks.len(), expected.d_proto_hooks.len());
    }
}

#[test]
fn ansi_mutation_fuzz() {
    if let Ok(hex) = env::var("OWNTERM_FUZZ_HEX") {
        check(&hex::decode(hex).unwrap());
        return;
    }
    let seed = env::var("OWNTERM_FUZZ_SEED").map_or(20261218, |s| s.parse().unwrap());
    assert_ne!(seed, 0);
    let runs = env::var("OWNTERM_FUZZ_RUNS").map_or(512usize, |s| s.parse().unwrap());
    let mut generator = Mutator(seed);
    let inputs = CORPUS
        .iter()
        .map(|seed| seed.to_vec())
        .chain((0..runs).map(|_| generator.mutate()));
    for (case, input) in inputs.enumerate() {
        if let Err(payload) = panic::catch_unwind(|| check(&input)) {
            eprintln!(
                "Seed {seed}, case {case}. Replay with OWNTERM_FUZZ_HEX={}",
                hex::encode(input)
            );
            panic::resume_unwind(payload);
        }
    }
}

#[test]
fn flushing_sync_frame_cannot_reactivate_buffer() {
    for nested in [b"\x1b[?2\x00026h".as_slice(), b"\x1b[?25;2026h"] {
        let mut handler = MockHandler::default();
        let mut parser = Processor::new();
        for part in [b"\x1b[?2026h".as_slice(), nested, b"frame\x1b[?2026ltyped"] {
            parser.parse_bytes(&mut handler, part, &mut io::sink());
        }
        assert_eq!(parser.sync_output_buffer_len(), None);
        assert_eq!(handler.printed, "frametyped");
    }
}
