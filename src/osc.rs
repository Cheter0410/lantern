//! OSC remote control over UDP (Show Master, QLab, Bitfocus Companion…).
//!
//! `/lantern/go` (or `/lantern/next`), `/lantern/back`, `/lantern/slide <n>`
//! (from 1), `/lantern/first`, `/lantern/blackout [0|1]` (no argument =
//! toggle), `/lantern/reset` (back to black before the first slide; `/clear` too).
//! `/lantern/testpicture [0|1]` (no argument = on; not in Live).
//! The live slide's video or sound: `/lantern/video/play`, `/video/pause`,
//! `/video/toggle`, `/video/restart`, `/video/seek <seconds>`,
//! `/video/skip <seconds, negative = back>`.
//! The `/lantern` prefix may be left out.

use rosc::{OscPacket, OscType};
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Go,
    Back,
    Slide(usize),
    First,
    Blackout(Option<bool>),
    Reset,
    /// The test picture on the outputs, for before a rehearsal or show.
    TestPicture(bool),
    Video(VideoCmd),
    Stage(StageCmd),
    Graphics(GraphicsCmd),
    /// Timed slides run or stop.
    Auto(Option<bool>),
    /// The first slide of a presentation (from 0).
    Presentation(usize),
}

/// What lies over the slides.
#[derive(Clone, Debug, PartialEq)]
pub enum GraphicsCmd {
    /// The pause picture.
    Pause(Option<bool>),
    /// One of the names of the show (from 0), or none.
    Title(Option<usize>),
    /// A name and what the person does.
    TitleText(String, String),
    Logo(Option<bool>),
    Clock(Option<bool>),
}

/// The stage display's message and countdown.
#[derive(Clone, Debug, PartialEq)]
pub enum StageCmd {
    Message(String),
    ClearMessage,
    TimerStart,
    TimerPause,
    TimerToggle,
    /// Back to the length (or to this many minutes).
    TimerReset(Option<u32>),
}

/// Transport of the live slide's video (or sound).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VideoCmd {
    Play,
    Pause,
    Toggle,
    Restart,
    /// To this many seconds.
    Seek(f64),
    /// By this many seconds (negative: back).
    Skip(f64),
}

/// All arguments as text, joined by spaces.
fn text(args: &[OscType]) -> String {
    args.iter()
        .filter_map(|a| match a {
            OscType::String(s) => Some(s.clone()),
            OscType::Int(i) => Some(i.to_string()),
            OscType::Float(f) => Some(f.to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn number(args: &[OscType]) -> Option<f64> {
    args.first().and_then(|a| match a {
        OscType::Int(i) => Some(f64::from(*i)),
        OscType::Float(f) => Some(f64::from(*f)),
        OscType::Double(d) => Some(*d),
        OscType::Long(l) => Some(*l as f64),
        OscType::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        OscType::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

/// On, off, or the other way round without a value.
fn on(args: &[OscType]) -> Option<bool> {
    number(args).map(|v| v >= 0.5)
}

/// A button that was let go: controllers send 1 when pressed and 0 then. Only where 0 is a value
/// (blackout off, a time, a text) is it a command.
fn let_go(a: &str, args: &[OscType]) -> bool {
    let button = matches!(
        a,
        "/go"
            | "/next"
            | "/back"
            | "/prev"
            | "/previous"
            | "/first"
            | "/reset"
            | "/clear"
            | "/video"
            | "/video/play"
            | "/video/resume"
            | "/video/pause"
            | "/video/toggle"
            | "/video/restart"
            | "/stage/clear"
            | "/timer"
            | "/timer/start"
            | "/timer/pause"
            | "/timer/stop"
            | "/timer/toggle"
            | "/presentation"
            | "/title/off"
    ) || a.starts_with("/slide/");
    button && !matches!(args.first(), Some(OscType::String(_))) && number(args) == Some(0.0)
}

pub fn parse(addr: &str, args: &[OscType]) -> Option<Command> {
    let a = addr.trim_end_matches('/').to_ascii_lowercase();
    let a = a.strip_prefix("/lantern").unwrap_or(&a);
    if let_go(a, args) {
        return None;
    }
    match a {
        "/go" | "/next" => Some(Command::Go),
        "/back" | "/prev" | "/previous" => Some(Command::Back),
        "/first" => Some(Command::First),
        "/reset" | "/clear" => Some(Command::Reset),
        "/slide" => {
            let n = number(args)?;
            (n >= 1.0).then(|| Command::Slide(n as usize - 1))
        }
        "/blackout" => Some(Command::Blackout(number(args).map(|v| v >= 0.5))),
        "/pausepicture" | "/hold" => Some(Command::Graphics(GraphicsCmd::Pause(on(args)))),
        "/logo" => Some(Command::Graphics(GraphicsCmd::Logo(on(args)))),
        "/clock" => Some(Command::Graphics(GraphicsCmd::Clock(on(args)))),
        "/auto" => Some(Command::Auto(on(args))),
        "/title" => {
            let n = number(args)?;
            let n = (n >= 1.0).then(|| n as usize - 1);
            Some(Command::Graphics(GraphicsCmd::Title(n)))
        }
        "/title/off" => Some(Command::Graphics(GraphicsCmd::Title(None))),
        "/title/text" => {
            let one = |n: usize| args.get(n).map(|a| text(std::slice::from_ref(a)));
            Some(Command::Graphics(GraphicsCmd::TitleText(
                one(0)?,
                one(1).unwrap_or_default(),
            )))
        }
        "/presentation" => {
            let n = number(args)?;
            (n >= 1.0).then(|| Command::Presentation(n as usize - 1))
        }
        "/testpicture" => Some(Command::TestPicture(number(args).is_none_or(|v| v >= 0.5))),
        "/video/play" | "/video/resume" => Some(Command::Video(VideoCmd::Play)),
        "/video/pause" => Some(Command::Video(VideoCmd::Pause)),
        "/video" | "/video/toggle" => Some(Command::Video(VideoCmd::Toggle)),
        "/video/restart" => Some(Command::Video(VideoCmd::Restart)),
        "/video/seek" => Some(Command::Video(VideoCmd::Seek(number(args)?.max(0.0)))),
        "/video/skip" => Some(Command::Video(VideoCmd::Skip(number(args)?))),
        "/stage/message" | "/message" => {
            let t = text(args);
            Some(Command::Stage(if t.trim().is_empty() {
                StageCmd::ClearMessage
            } else {
                StageCmd::Message(t)
            }))
        }
        "/stage/clear" => Some(Command::Stage(StageCmd::ClearMessage)),
        "/timer/start" => Some(Command::Stage(StageCmd::TimerStart)),
        "/timer/pause" | "/timer/stop" => Some(Command::Stage(StageCmd::TimerPause)),
        "/timer" | "/timer/toggle" => Some(Command::Stage(StageCmd::TimerToggle)),
        "/timer/reset" => Some(Command::Stage(StageCmd::TimerReset(
            number(args).filter(|m| *m >= 1.0).map(|m| m as u32),
        ))),
        _ => {
            // `/lantern/slide/3`
            let n = a.strip_prefix("/slide/")?.parse::<usize>().ok()?;
            (n >= 1).then(|| Command::Slide(n - 1))
        }
    }
}

fn flatten(p: OscPacket, out: &mut Vec<rosc::OscMessage>) {
    match p {
        OscPacket::Message(m) => out.push(m),
        OscPacket::Bundle(b) => {
            for p in b.content {
                flatten(p, out);
            }
        }
    }
}

/// Bundles in one packet; no controller sends more.
const MAX_BUNDLES: usize = 64;

pub struct Listener {
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Listener {
    pub fn start(
        port: u16,
        tx: Sender<Command>,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Listener, String> {
        let sock = UdpSocket::bind((crate::net::LISTEN, port))
            .map_err(|e| format!("OSC-Port {port}: {e}"))?;
        sock.set_read_timeout(Some(Duration::from_millis(250)))
            .map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        std::thread::Builder::new()
            .name("lantern-osc".into())
            .spawn(move || {
                let mut buf = vec![0u8; 65_536];
                while !stop2.load(Ordering::Relaxed) {
                    let Ok((n, _)) = sock.recv_from(&mut buf) else {
                        continue;
                    };
                    // The decoder goes one call deeper for each bundle in a bundle: a packet made
                    // of nothing else would end the program.
                    if buf[..n].windows(8).filter(|w| w == b"#bundle\0").count() > MAX_BUNDLES {
                        continue;
                    }
                    let Ok((_, packet)) = rosc::decoder::decode_udp(&buf[..n]) else {
                        continue;
                    };
                    let mut msgs = Vec::new();
                    flatten(packet, &mut msgs);
                    for m in msgs {
                        if let Some(c) = parse(&m.addr, &m.args) {
                            let _ = tx.send(c);
                            wake();
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Listener { port, stop })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn letting_a_button_go_does_nothing() {
        let zero = [
            OscType::Int(0),
            OscType::Float(0.0),
            OscType::Double(0.0),
            OscType::Bool(false),
        ];
        for z in zero {
            for a in ["go", "back", "first", "reset", "slide/3", "video/toggle"] {
                assert_eq!(
                    parse(&format!("/lantern/{a}"), std::slice::from_ref(&z)),
                    None,
                    "{a}"
                );
            }
            assert_eq!(
                parse("/lantern/blackout", &[z]),
                Some(Command::Blackout(Some(false)))
            );
        }
        assert_eq!(
            parse("/lantern/go", &[OscType::Float(1.0)]),
            Some(Command::Go)
        );
        assert_eq!(parse("/lantern/go", &[]), Some(Command::Go));
        assert_eq!(
            parse("/lantern/video/seek", &[OscType::Int(0)]),
            Some(Command::Video(VideoCmd::Seek(0.0)))
        );
    }

    #[test]
    fn addresses() {
        assert_eq!(parse("/lantern/go", &[]), Some(Command::Go));
        assert_eq!(
            parse("/lantern/video/pause", &[]),
            Some(Command::Video(VideoCmd::Pause))
        );
        assert_eq!(
            parse("/video/seek", &[OscType::Float(12.5)]),
            Some(Command::Video(VideoCmd::Seek(12.5)))
        );
        assert_eq!(
            parse("/lantern/video/skip", &[OscType::Int(-10)]),
            Some(Command::Video(VideoCmd::Skip(-10.0)))
        );
        assert_eq!(parse("/lantern/video/seek", &[]), None);
        assert_eq!(parse("/next", &[]), Some(Command::Go));
        assert_eq!(
            parse("/lantern/slide", &[OscType::Int(3)]),
            Some(Command::Slide(2))
        );
        assert_eq!(
            parse("/lantern/slide", &[OscType::String("2".into())]),
            Some(Command::Slide(1))
        );
        assert_eq!(parse("/lantern/slide/5", &[]), Some(Command::Slide(4)));
        assert_eq!(
            parse(
                "/lantern/stage/message",
                &[OscType::String("Wrap up".into())]
            ),
            Some(Command::Stage(StageCmd::Message("Wrap up".into())))
        );
        assert_eq!(
            parse("/lantern/stage/message", &[]),
            Some(Command::Stage(StageCmd::ClearMessage))
        );
        assert_eq!(
            parse("/lantern/timer/reset", &[OscType::Int(20)]),
            Some(Command::Stage(StageCmd::TimerReset(Some(20))))
        );
        assert_eq!(
            parse("/lantern/timer/start", &[]),
            Some(Command::Stage(StageCmd::TimerStart))
        );
        assert_eq!(parse("/lantern/slide", &[OscType::Int(0)]), None);
        assert_eq!(
            parse("/lantern/blackout", &[]),
            Some(Command::Blackout(None))
        );
        assert_eq!(
            parse("/lantern/blackout", &[OscType::Float(1.0)]),
            Some(Command::Blackout(Some(true)))
        );
        assert_eq!(parse("/other", &[]), None);
    }

    /// The decoder goes one call deeper per bundle in a bundle; a packet full of them can use
    /// up the stack, and the whole program goes down.
    #[test]
    fn bundles_in_bundles_do_no_harm() {
        let (tx, rx) = std::sync::mpsc::channel();
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = sock.local_addr().unwrap().port();
        drop(sock);
        let _l = Listener::start(port, tx, || {}).unwrap();
        let mut deep: Vec<u8> = Vec::new();
        for _ in 0..450 {
            let mut b = b"#bundle\0\0\0\0\0\0\0\0\x01".to_vec();
            if !deep.is_empty() {
                b.extend((deep.len() as u32).to_be_bytes());
                b.extend(&deep);
            }
            deep = b;
        }
        let go = rosc::encoder::encode(&OscPacket::Bundle(rosc::OscBundle {
            timetag: (0, 1).into(),
            content: vec![OscPacket::Message(rosc::OscMessage {
                addr: "/lantern/go".into(),
                args: vec![],
            })],
        }))
        .unwrap();
        let out = UdpSocket::bind("127.0.0.1:0").unwrap();
        out.send_to(&deep, ("127.0.0.1", port)).unwrap();
        out.send_to(&go, ("127.0.0.1", port)).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Command::Go,
            "an ordinary bundle still works"
        );
    }

    #[test]
    fn receives_over_udp() {
        let (tx, rx) = std::sync::mpsc::channel();
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = sock.local_addr().unwrap().port();
        drop(sock);
        let _l = Listener::start(port, tx, || {}).unwrap();
        let msg = rosc::encoder::encode(&OscPacket::Message(rosc::OscMessage {
            addr: "/lantern/slide".into(),
            args: vec![OscType::Int(4)],
        }))
        .unwrap();
        UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .send_to(&msg, ("127.0.0.1", port))
            .unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            Command::Slide(3)
        );
    }
}
