//! The web remote: a small HTTP server for a phone or tablet in the same
//! network. It serves one page (GO+, GO−, Blackout, the slide now and next,
//! the countdown and stage messages), the show's state as JSON and the two
//! pictures as JPEG; buttons come back as commands, like OSC.
//!
//! Plain HTTP/1.1 on std (one short thread per request, `Connection: close`):
//! a few phones polling a few times a second is all it has to carry. An
//! optional PIN keeps others in the network out.

use crate::deck::Image;
use crate::osc::{Command, GraphicsCmd, StageCmd, VideoCmd};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("web_remote.html");
/// The stage display in a browser (an iPad on a stand): the same JSON and pictures as the remote,
/// so it needs only a few kilobytes a second, not a video stream.
const STAGE_PAGE: &str = include_str!("web_stage.html");

/// Clients seen within this count as connected.
const SEEN: Duration = Duration::from_secs(5);

/// A picture for the page: changes `id` when it changes.
struct Pic {
    id: u64,
    image: Image,
    jpeg: Option<Arc<Vec<u8>>>,
}

#[derive(Default)]
struct Shared {
    /// The state as JSON (made by the app).
    state: String,
    pics: [Option<Pic>; 2],
    pin: String,
    active: HashMap<IpAddr, usize>,
    clients: HashMap<IpAddr, Instant>,
    /// Devices showing the stage page.
    stage_clients: HashMap<IpAddr, Instant>,
}

pub struct Server {
    pub port: u16,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Requests answered at the same time, in all and for one device.
const MAX_REQUESTS: usize = 64;
const MAX_PER_DEVICE: usize = 16;
/// A request has to be here, and its answer taken, within this.
const PATIENCE: Duration = Duration::from_secs(5);
/// A wrong PIN is answered after this, one at a time: trying them all takes hours.
const WRONG_PIN: Duration = Duration::from_millis(400);
static WRONG: Mutex<()> = Mutex::new(());

/// A place among the requests being answered.
struct Place(Arc<Mutex<Shared>>, IpAddr);

impl Place {
    fn take(shared: &Arc<Mutex<Shared>>, ip: IpAddr) -> Option<Place> {
        let mut s = shared.lock().ok()?;
        let all: usize = s.active.values().sum();
        let n = s.active.entry(ip).or_default();
        if all >= MAX_REQUESTS || *n >= MAX_PER_DEVICE {
            return None;
        }
        *n += 1;
        Some(Place(shared.clone(), ip))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Ok(mut s) = self.0.lock() {
            if let Some(n) = s.active.get_mut(&self.1) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    s.active.remove(&self.1);
                }
            }
        }
    }
}

/// Which picture.
#[derive(Clone, Copy)]
pub enum Which {
    Now = 0,
    Next = 1,
}

impl Server {
    /// Listen on `port` (0: any free one) on all addresses. `pin`: asked for from the first
    /// request on (empty: none).
    pub fn start(
        port: u16,
        pin: &str,
        tx: Sender<Command>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Server, String> {
        let listener = TcpListener::bind((crate::net::LISTEN, port)).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AddrInUse {
                format!("Port {port} is taken by another program – choose another one.")
            } else {
                format!("Port {port}: {e}")
            }
        })?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let shared = Arc::new(Mutex::new(Shared {
            pin: pin.to_string(),
            ..Shared::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (sh, st) = (shared.clone(), stop.clone());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        std::thread::Builder::new()
            .name("lantern-web".into())
            .spawn(move || {
                while !st.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, peer)) => {
                            // One device (or a broken program) can't take all the threads.
                            let Some(place) = Place::take(&sh, peer.ip()) else {
                                continue;
                            };
                            let (sh, tx, wake) = (sh.clone(), tx.clone(), wake.clone());
                            let _ = std::thread::Builder::new()
                                .name("lantern-web-request".into())
                                .spawn(move || {
                                    let _ = serve(stream, peer, &sh, &tx, &*wake);
                                    drop(place);
                                });
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(15)),
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Server { port, shared, stop })
    }

    pub fn set_state(&self, json: String) {
        if let Ok(mut s) = self.shared.lock() {
            s.state = json;
        }
    }

    pub fn set_pin(&self, pin: &str) {
        if let Ok(mut s) = self.shared.lock() {
            if s.pin != pin {
                s.pin = pin.to_string();
            }
        }
    }

    /// Hand over a picture (`id` says when it is another one).
    pub fn set_pic(&self, which: Which, id: u64, image: Option<&Image>) {
        if let Ok(mut s) = self.shared.lock() {
            let slot = &mut s.pics[which as usize];
            match image {
                None => *slot = None,
                Some(img) if slot.as_ref().is_none_or(|p| p.id != id) => {
                    *slot = Some(Pic {
                        id,
                        image: img.clone(),
                        jpeg: None,
                    });
                }
                Some(_) => {}
            }
        }
    }

    /// Devices showing the stage page within the last seconds.
    pub fn stage_clients(&self) -> usize {
        self.shared
            .lock()
            .map(|s| {
                s.stage_clients
                    .values()
                    .filter(|t| t.elapsed() < SEEN)
                    .count()
            })
            .unwrap_or(0)
    }

    /// Devices that asked within the last seconds.
    pub fn clients(&self) -> usize {
        self.shared
            .lock()
            .map(|s| s.clients.values().filter(|t| t.elapsed() < SEEN).count())
            .unwrap_or(0)
    }
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: String,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let until = Instant::now() + PATIENCE;
    let mut read = |chunk: &mut [u8]| -> Option<usize> {
        // Also ends a client that sends a byte now and then.
        let left = until.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        stream.read(chunk).ok()
    };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = read(&mut chunk)?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > 32 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.lines();
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_string();
    let target = first.next()?.to_string();
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
        .min(64 * 1024);
    let mut body = buf[head_end..].to_vec();
    while body.len() < len {
        let n = read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    let (path, q) = target.split_once('?').unwrap_or((&target, ""));
    let query = q
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), unescape(v)))
        .collect();
    Some(Request {
        method,
        path: path.to_string(),
        query,
        headers,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

/// `%20` and `+` in a query value.
fn unescape(s: &str) -> String {
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], hex(b.get(i + 1)), hex(b.get(i + 2))) {
            (b'+', ..) => out.push(b' '),
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 2;
            }
            (c, ..) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// A button pressed on a page that is not Lantern's own (any web site open on a phone or
/// computer in this network could send one). Browsers say where a page comes from; programs
/// (Companion, curl) send no origin and are welcome.
fn from_elsewhere(headers: &HashMap<String, String>) -> bool {
    let Some(origin) = headers.get("origin") else {
        return false;
    };
    let from = origin.split_once("://").map_or("", |(_, h)| h);
    let host = headers.get("host").map_or("", String::as_str);
    from.is_empty() || !from.eq_ignore_ascii_case(host)
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// What a button on the page does.
pub fn command_for(action: &str, body: &str) -> Option<Command> {
    Some(match action {
        "go" => Command::Go,
        "back" => Command::Back,
        // The page says which way: two phones pressing at once must not undo each other.
        "blackout" => Command::Blackout(match body.trim() {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        }),
        "pause-picture" => Command::Graphics(GraphicsCmd::Pause(match body.trim() {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        })),
        // The number of the name, 0 for none.
        "title" => {
            let n: usize = body.trim().parse().ok()?;
            Command::Graphics(GraphicsCmd::Title(n.checked_sub(1)))
        }
        "auto" => Command::Auto(Some(body.trim() == "1")),
        "reset" => Command::Reset,
        "video" => Command::Video(VideoCmd::Toggle),
        "timer" => Command::Stage(StageCmd::TimerToggle),
        "timer-reset" => Command::Stage(StageCmd::TimerReset(None)),
        "message" => {
            if body.trim().is_empty() {
                Command::Stage(StageCmd::ClearMessage)
            } else {
                Command::Stage(StageCmd::Message(body.chars().take(300).collect()))
            }
        }
        "clear-message" => Command::Stage(StageCmd::ClearMessage),
        _ => return None,
    })
}

fn serve(
    mut stream: TcpStream,
    peer: SocketAddr,
    shared: &Mutex<Shared>,
    tx: &Sender<Command>,
    wake: &(dyn Fn() + Send + Sync),
) -> std::io::Result<()> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_write_timeout(Some(PATIENCE));
    let Some(req) = read_request(&mut stream) else {
        return Ok(());
    };
    if req.path == "/stage" || req.path == "/stage/" {
        return respond(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            STAGE_PAGE.as_bytes(),
        );
    }
    if req.path == "/" || req.path == "/index.html" {
        return respond(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            PAGE.as_bytes(),
        );
    }
    let pin_ok = {
        let Ok(mut s) = shared.lock() else {
            return Ok(());
        };
        let given = req
            .headers
            .get("x-pin")
            .filter(|p| !p.is_empty())
            .or_else(|| req.query.get("pin"))
            .map(String::as_str)
            .unwrap_or("");
        let ok = s.pin.is_empty() || given == s.pin;
        if ok {
            if req.query.get("view").is_some_and(|v| v == "stage") {
                s.stage_clients.insert(peer.ip(), Instant::now());
                s.stage_clients.retain(|_, t| t.elapsed() < SEEN * 4);
            } else {
                s.clients.insert(peer.ip(), Instant::now());
                s.clients.retain(|_, t| t.elapsed() < SEEN * 4);
            }
        }
        ok
    };
    if !pin_ok {
        // Only a wrong one waits; a page asking for the first time gets its answer at once.
        if req.headers.get("x-pin").is_some_and(|p| !p.is_empty()) || req.query.contains_key("pin")
        {
            let _one = WRONG.lock().unwrap_or_else(|e| e.into_inner());
            std::thread::sleep(WRONG_PIN);
        }
        return respond(&mut stream, "403 Forbidden", "text/plain", b"PIN");
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/state") => {
            let state = shared.lock().map(|s| s.state.clone()).unwrap_or_default();
            respond(&mut stream, "200 OK", "application/json", state.as_bytes())
        }
        ("GET", p) if p == "/img/now" || p == "/img/next" => {
            let which = if p == "/img/now" { 0 } else { 1 };
            // Encode once per picture (outside the lock: it takes a moment).
            let todo = shared.lock().ok().and_then(|s| {
                s.pics[which].as_ref().map(|p| match &p.jpeg {
                    Some(j) => Ok(j.clone()),
                    None => Err((p.id, p.image.clone())),
                })
            });
            let jpeg = match todo {
                None => return respond(&mut stream, "404 Not Found", "text/plain", b"none"),
                Some(Ok(j)) => j,
                Some(Err((id, img))) => {
                    let j = Arc::new(jpeg(&img).unwrap_or_default());
                    if let Ok(mut s) = shared.lock() {
                        if let Some(p) = s.pics[which].as_mut().filter(|p| p.id == id) {
                            p.jpeg = Some(j.clone());
                        }
                    }
                    j
                }
            };
            respond(&mut stream, "200 OK", "image/jpeg", &jpeg)
        }
        ("POST", _) if from_elsewhere(&req.headers) => {
            respond(&mut stream, "403 Forbidden", "text/plain", b"other page")
        }
        ("POST", p) => match p
            .strip_prefix("/api/")
            .and_then(|a| command_for(a, &req.body))
        {
            Some(c) => {
                let _ = tx.send(c);
                wake();
                respond(&mut stream, "200 OK", "text/plain", b"ok")
            }
            None => respond(&mut stream, "404 Not Found", "text/plain", b"unknown"),
        },
        _ => respond(&mut stream, "404 Not Found", "text/plain", b"not found"),
    }
}

/// A JPEG of at most 960 pixels across.
fn jpeg(img: &Image) -> Option<Vec<u8>> {
    let rgba = image::RgbaImage::from_raw(img.w, img.h, img.rgba.to_vec())?;
    let scale = (960.0 / img.w.max(1) as f32).min(1.0);
    let (w, h) = (
        ((img.w as f32 * scale) as u32).max(1),
        ((img.h as f32 * scale) as u32).max(1),
    );
    let small = if scale < 1.0 {
        image::imageops::thumbnail(&rgba, w, h)
    } else {
        rgba
    };
    let rgb = image::DynamicImage::ImageRgba8(small).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80)
        .encode_image(&rgb)
        .ok()?;
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn http(port: u16, method: &str, path: &str, pin: &str, body: &str) -> (u16, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: x\r\nX-Pin: {pin}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        let end = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let head = String::from_utf8_lossy(&out[..end]).to_string();
        let code = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        (code, out[end..].to_vec())
    }

    /// The pages draw the program's symbols: the same numbers as in `ui_buttons.rs`, every symbol
    /// used is there, and every element the script asks for exists.
    #[test]
    fn the_pages_are_whole_and_use_the_same_symbols() {
        let numbers = |t: &str| {
            let mut n: Vec<f32> = t
                .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
                .filter_map(|x| x.parse().ok())
                .collect();
            n.sort_by(f32::total_cmp);
            n
        };
        let buttons = include_str!("ui_buttons.rs").replace("\r\n", "\n");
        for page in [PAGE, STAGE_PAGE] {
            let mut names = Vec::new();
            for part in page.split("<symbol id=\"i-").skip(1) {
                let (name, rest) = part.split_once('"').unwrap();
                let shape = rest.split_once('>').unwrap().1;
                let shape = shape.split_once("</symbol>").unwrap().0;
                let from = buttons.find(&format!("    {name} => [")).unwrap();
                let there = &buttons[from..];
                let there = &there[..there.find("],\n").unwrap()];
                assert_eq!(numbers(shape), numbers(there), "{name}");
                names.push(name);
            }
            assert!(names.len() > 1);
            for part in page.split("#i-").skip(1) {
                let used = part.split(['"', '\'']).next().unwrap();
                assert!(names.contains(&used), "symbol {used}");
            }
            for part in page.split("$(\"").skip(1) {
                let id = part.split('"').next().unwrap();
                assert!(page.contains(&format!("id=\"{id}\"")), "element {id}");
            }
        }
    }

    #[test]
    fn the_pin_holds_from_the_first_request_on() {
        let (tx, rx) = channel();
        let srv = Server::start(0, "4711", tx, || {}).unwrap();
        assert_eq!(http(srv.port, "POST", "/api/go", "", "").0, 403);
        let t = Instant::now();
        assert_eq!(http(srv.port, "POST", "/api/go", "1234", "").0, 403);
        assert!(t.elapsed() >= WRONG_PIN, "guessing takes time");
        assert!(rx.try_recv().is_err());
        assert_eq!(http(srv.port, "POST", "/api/go", "4711", "").0, 200);
        assert_eq!(rx.try_recv().unwrap(), Command::Go);
    }

    #[test]
    fn other_web_pages_cannot_press_buttons() {
        let (tx, rx) = channel();
        let srv = Server::start(0, "", tx, || {}).unwrap();
        let post = |origin: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
            write!(
                s,
                "POST /api/go HTTP/1.1\r\nHost: 10.0.0.5:8090\r\nOrigin: {origin}\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out.split_whitespace().nth(1).unwrap().to_string()
        };
        assert_eq!(post("https://evil.example"), "403");
        assert_eq!(post("null"), "403");
        assert!(rx.try_recv().is_err());
        assert_eq!(post("http://10.0.0.5:8090"), "200", "the page itself");
        assert_eq!(rx.try_recv().unwrap(), Command::Go);
    }

    /// Connections that never send anything, or break off, must not keep the others out.
    #[test]
    fn idle_connections_do_not_block_the_remote() {
        let (tx, rx) = channel();
        let srv = Server::start(0, "", tx, || {}).unwrap();
        let idle: Vec<TcpStream> = (0..MAX_PER_DEVICE + 5)
            .map(|_| TcpStream::connect(("127.0.0.1", srv.port)).unwrap())
            .collect();
        std::thread::sleep(Duration::from_millis(600));
        // At most that many are kept; the rest were closed again.
        assert!(srv.shared.lock().unwrap().active.values().sum::<usize>() <= MAX_PER_DEVICE);
        drop(idle);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(http(srv.port, "POST", "/api/go", "", "").0, 200);
        assert_eq!(rx.try_recv().unwrap(), Command::Go);
    }

    #[test]
    fn several_phones_at_once() {
        let (tx, rx) = channel();
        let srv = Server::start(0, "", tx, || {}).unwrap();
        srv.set_state(r#"{"slide":3}"#.into());
        let port = srv.port;
        let phones: Vec<_> = (0..6)
            .map(|_| {
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        assert_eq!(http(port, "GET", "/api/state", "", "").1, br#"{"slide":3}"#);
                        assert_eq!(http(port, "POST", "/api/blackout", "", "1").0, 200);
                    }
                })
            })
            .collect();
        for p in phones {
            p.join().unwrap();
        }
        let all: Vec<Command> = rx.try_iter().collect();
        assert_eq!(all.len(), 120);
        assert!(all.iter().all(|c| *c == Command::Blackout(Some(true))));
        assert_eq!(
            command_for("blackout", "0"),
            Some(Command::Blackout(Some(false)))
        );
        assert_eq!(command_for("blackout", ""), Some(Command::Blackout(None)));
    }

    #[test]
    fn odd_characters_in_an_address_are_answered() {
        let (tx, _rx) = channel();
        let srv = Server::start(0, "", tx, || {}).unwrap();
        for q in ["%", "%2", "%zz", "%é1", "%€", "é%c3%a9"] {
            let (code, _) = http(srv.port, "GET", &format!("/api/state?x={q}"), "", "");
            assert_eq!(code, 200, "{q}");
        }
        assert_eq!(unescape("a%20b+c%C3%A9"), "a b cé");
    }

    #[test]
    fn serves_the_page_state_pictures_and_commands() {
        let (tx, rx) = channel();
        let srv = Server::start(0, "", tx, || {}).unwrap();
        let port = srv.port;
        let (code, page) = http(port, "GET", "/", "", "");
        assert_eq!(code, 200);
        assert!(String::from_utf8_lossy(&page).contains("Lantern"));

        srv.set_state(r#"{"slide":1}"#.into());
        assert_eq!(http(port, "GET", "/api/state", "", "").1, br#"{"slide":1}"#);
        assert_eq!(srv.clients(), 1, "the phone counts");

        assert_eq!(
            http(port, "GET", "/img/now", "", "").0,
            404,
            "no picture yet"
        );
        let img = Image {
            w: 4,
            h: 2,
            rgba: Arc::new(vec![200; 32]),
        };
        srv.set_pic(Which::Now, 1, Some(&img));
        let (code, jpg) = http(port, "GET", "/img/now?v=1", "", "");
        assert_eq!(code, 200);
        assert_eq!(&jpg[..2], &[0xFF, 0xD8], "a JPEG");

        assert_eq!(http(port, "POST", "/api/go", "", "").0, 200);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            Command::Go
        );
        http(port, "POST", "/api/message", "", "Wrap up, please");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            Command::Stage(StageCmd::Message("Wrap up, please".into()))
        );
        assert_eq!(http(port, "POST", "/api/explode", "", "").0, 404);

        // The stage page: its own page, its viewers counted apart.
        let (code, page) = http(port, "GET", "/stage", "", "");
        assert_eq!(code, 200);
        assert!(String::from_utf8_lossy(&page).contains("Lantern Stage"));
        assert_eq!(http(port, "GET", "/api/state?view=stage", "", "").0, 200);
        assert_eq!(srv.stage_clients(), 1);

        // With a PIN: nothing without it, everything with it.
        srv.set_pin("4711");
        assert_eq!(
            http(port, "GET", "/", "", "").0,
            200,
            "the page asks for it"
        );
        assert_eq!(http(port, "GET", "/api/state", "", "").0, 403);
        assert_eq!(http(port, "POST", "/api/go", "1234", "").0, 403);
        assert!(rx.try_recv().is_err(), "no GO with a wrong PIN");
        assert_eq!(http(port, "POST", "/api/blackout", "4711", "").0, 200);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            Command::Blackout(None)
        );
        assert_eq!(http(port, "GET", "/img/now?pin=4711", "", "").0, 200);
    }

    #[test]
    fn a_taken_port_is_said() {
        let (tx, _rx) = channel();
        let a = Server::start(0, "", tx.clone(), || {}).unwrap();
        let e = Server::start(a.port, "", tx, || {}).err().unwrap();
        assert!(e.contains("taken"), "{e}");
    }

    #[test]
    fn query_values() {
        assert_eq!(unescape("a%20b+c"), "a b c");
        assert_eq!(unescape("100%"), "100%");
    }
}
