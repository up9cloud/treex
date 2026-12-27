//! The browser view. Same tree, same selection, same live updates — reachable
//! from a phone or tablet that has no terminal worth using.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio_tungstenite::tungstenite::protocol::{Message, Role};
use tokio_tungstenite::WebSocketStream;

use http::{Body, Handled, Request, Response};

pub mod http;

use crate::highlight::Run;
use crate::preview::{Preview, PreviewOptions};
use crate::state::{Command, OpenFile, Session};

/// Chosen to be memorable and well clear of anything else that squats on a
/// developer machine.
pub const DEFAULT_PORT: u16 = 11711;

#[derive(Debug, Clone)]
pub struct WebOptions {
    pub addr: SocketAddr,
    /// Consecutive ports to try when the first one is taken. A second treex
    /// should just come up next door rather than refuse to start.
    pub port_attempts: u16,
    /// `None` refuses to serve file contents at all.
    pub preview: Option<PreviewOptions>,
    /// Color file contents by asking `bat`, when there is one.
    pub highlight: bool,
}

impl Default for WebOptions {
    fn default() -> Self {
        Self {
            addr: ([127, 0, 0, 1], DEFAULT_PORT).into(),
            port_attempts: 20,
            preview: Some(PreviewOptions::default()),
            highlight: true,
        }
    }
}

/// Binds `addr`, stepping the port forward while it is in use.
///
/// Port 0 already means "any free port", so it is never stepped.
pub async fn bind(addr: SocketAddr, attempts: u16) -> std::io::Result<tokio::net::TcpListener> {
    let base = addr.port();
    let attempts = if base == 0 { 1 } else { attempts.max(1) };

    let mut in_use = None;
    for step in 0..attempts {
        let Some(port) = base.checked_add(step) else {
            break;
        };
        let mut candidate = addr;
        candidate.set_port(port);
        match tokio::net::TcpListener::bind(candidate).await {
            Ok(listener) => return Ok(listener),
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => in_use = Some(err),
            Err(err) => return Err(err),
        }
    }

    Err(in_use.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            format!(
                "ports {base}..={} are all in use",
                base.saturating_add(attempts - 1)
            ),
        )
    }))
}

/// The address the default route would leave from, which is the one a phone on
/// the same network or VPN can actually reach.
///
/// `connect` on a UDP socket sends no packets; it only asks the kernel to pick
/// a route, so this costs nothing and talks to no one.
fn outbound_ip() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.0.2.1", 80)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// Every URL this listener can be reached on, most useful first.
///
/// Binding `0.0.0.0` is something people do precisely because they want to
/// reach treex from another device, so printing `localhost` and nothing else
/// would answer the wrong question.
pub fn display_urls(addr: SocketAddr) -> Vec<String> {
    let port = addr.port();
    let local = format!("http://localhost:{port}");

    if addr.ip().is_unspecified() {
        match outbound_ip() {
            Some(ip) => vec![format!("http://{ip}:{port}"), local],
            None => vec![local],
        }
    } else if addr.ip().is_loopback() {
        vec![local]
    } else {
        vec![format!("http://{addr}")]
    }
}

/// The single URL worth putting in a status bar.
pub fn display_url(addr: SocketAddr) -> String {
    display_urls(addr).swap_remove(0)
}

#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum ServerMsg<'a> {
    Snapshot {
        #[serde(flatten)]
        snapshot: &'a crate::state::Snapshot,
        #[serde(skip_serializing_if = "Option::is_none")]
        away: Option<OpenFile>,
        /// Byte limit for file previews; absent when previews are off.
        preview_limit: Option<u64>,
        /// The build on this end of the socket.
        version: &'static str,
    },
    /// The tree is unchanged; only the cursor moved. Sent instead of a whole
    /// snapshot because a keypress must not cost a megabyte.
    Cursor {
        #[serde(flatten)]
        cursor: crate::state::Cursor,
        /// The file on display when `viewing` has no row to point at.
        #[serde(skip_serializing_if = "Option::is_none")]
        away: Option<OpenFile>,
    },
    /// Nothing to report. A WebSocket ping would not do: browsers answer those
    /// without telling the page, so only a frame the script can see proves the
    /// connection is still real.
    Alive,
}

#[derive(Clone)]
struct AppState {
    session: Arc<Session>,
    preview: Option<PreviewOptions>,
    highlight: bool,
}

/// Binds and serves until the process ends. Returns the bound address first via
/// `on_bind`, because port 0 means the caller cannot know it in advance.
pub async fn serve(
    session: Arc<Session>,
    opts: WebOptions,
    on_bind: impl FnOnce(SocketAddr),
) -> anyhow::Result<()> {
    let listener = bind(opts.addr, opts.port_attempts).await?;
    on_bind(listener.local_addr()?);

    let state = AppState {
        session,
        preview: opts.preview,
        highlight: opts.highlight,
    };
    let for_ws = state.clone();

    http::serve(
        listener,
        move |request| {
            let state = state.clone();
            async move { route(request, state).await }
        },
        move |socket| {
            let state = for_ws.clone();
            async move {
                let socket = WebSocketStream::from_raw_socket(socket, Role::Server, None).await;
                client(socket, state).await;
            }
        },
    )
    .await;
    Ok(())
}

async fn route(request: Request, state: AppState) -> Handled {
    if request.path == "/ws" && request.is_websocket_upgrade() {
        let key = request.header("sec-websocket-key").unwrap_or_default();
        return Handled::Upgrade(
            tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes()),
        );
    }

    let response = match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => Response::new(200, "text/html; charset=utf-8", PAGE.clone()),
        ("GET", "/favicon.svg") => Response::new(
            200,
            "image/svg+xml",
            include_str!("../../assets/logo.svg").into(),
        ),
        ("POST", "/rpc") => rpc(&request, &state).await,
        ("GET", path) if path.starts_with("/f/") => return raw_file(&request, &state),
        ("GET", _) | ("POST", _) => Response::text(404, "no such route"),
        _ => Response::text(405, "method not allowed"),
    };
    Handled::Reply(response)
}

/// The one HTTP entry point for asking treex something.
///
/// Commands already travel over the WebSocket, so there is no reason for the
/// request side to grow a second vocabulary of paths and verbs. Everything that
/// is a question rather than a file is a method here.
#[derive(Deserialize)]
#[serde(tag = "method", rename_all = "camelCase")]
enum Rpc {
    /// The current tree, for a client that has not opened a socket.
    Tree,
    /// A file's contents, subject to the preview limit. `known` is the stamp
    /// the caller already holds; matching it gets `unchanged` back instead of
    /// the file all over again.
    Preview {
        path: PathBuf,
        #[serde(default)]
        known: Option<crate::preview::Stamp>,
    },
}

async fn rpc(request: &Request, state: &AppState) -> Response {
    let Ok(call) = serde_json::from_slice::<Rpc>(&request.body) else {
        return Response::text(400, "unknown method");
    };

    match call {
        Rpc::Tree => json_response(&state.session.snapshot(), request),
        Rpc::Preview { path, known } => {
            let Some(opts) = state.preview else {
                return Response::text(403, "file preview is disabled");
            };
            let Some(path) = state.session.visible_file(&path) else {
                return Response::text(404, "no such file in this tree");
            };

            // Reading is blocking and coloring is another process, so neither
            // belongs on a runtime worker — the same rule the commands follow.
            let highlight = state.highlight;
            let read = tokio::task::spawn_blocking(move || {
                let preview = crate::preview::read(&path, &opts, known);
                let paint = match (&preview, highlight) {
                    (Preview::Ok { content, .. }, true) => {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        paint(&name, content)
                    }
                    _ => None,
                };
                (preview, paint)
            })
            .await;

            let Ok((preview, paint)) = read else {
                return Response::text(500, "could not read that file");
            };
            json_response(&PreviewReply { preview, paint }, request)
        }
    }
}

/// A preview and, when there is one, what color each part of it is.
#[derive(Serialize)]
struct PreviewReply {
    #[serde(flatten)]
    preview: Preview,
    #[serde(skip_serializing_if = "Option::is_none")]
    paint: Option<Paint>,
}

/// Coloring, as a palette and a list of runs over the content already being
/// sent. The text is not repeated: a run is `[how many UTF-16 units, which
/// style]`, which is what the browser measures strings in, and the runs are in
/// order and cover the file. Distinct styles are few — a file is a dozen
/// colors — so naming them once and pointing at them is most of the size.
#[derive(Serialize)]
struct Paint {
    styles: Vec<PaintStyle>,
    runs: Vec<[u32; 2]>,
}

#[derive(Serialize, PartialEq)]
struct PaintStyle {
    /// RGB, resolved here: the browser has no palette to look an index up in.
    #[serde(skip_serializing_if = "Option::is_none")]
    c: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "is_false")]
    b: bool,
    #[serde(skip_serializing_if = "is_false")]
    i: bool,
    #[serde(skip_serializing_if = "is_false")]
    u: bool,
    #[serde(skip_serializing_if = "is_false")]
    d: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl From<crate::highlight::Style> for PaintStyle {
    fn from(style: crate::highlight::Style) -> Self {
        Self {
            c: style.fg.map(|color| {
                let (r, g, b) = color.rgb();
                [r, g, b]
            }),
            b: style.bold,
            i: style.italic,
            u: style.underline,
            d: style.dim,
        }
    }
}

fn paint(name: &str, content: &str) -> Option<Paint> {
    let runs = crate::highlight::paint(name, content)?;

    // Index 0 is the plain style, which is what any stretch the runs do not
    // cover gets — the page walks them end to end, so there can be no holes.
    let mut styles = vec![PaintStyle::from(crate::highlight::Style::default())];
    let mut wire: Vec<[u32; 2]> = Vec::new();
    let mut at = 0;

    let units = |s: &str| s.encode_utf16().count() as u32;
    let push = |slice: &str, style: u32, wire: &mut Vec<[u32; 2]>| {
        if !slice.is_empty() {
            wire.push([units(slice), style]);
        }
    };

    for Run { start, end, style } in runs {
        push(&content[at..start], 0, &mut wire);
        let style = PaintStyle::from(style);
        let index = match styles.iter().position(|known| *known == style) {
            Some(index) => index,
            None => {
                styles.push(style);
                styles.len() - 1
            }
        };
        push(&content[start..end], index as u32, &mut wire);
        at = end;
    }
    push(&content[at..], 0, &mut wire);

    Some(Paint { styles, runs: wire })
}

/// Serves JSON, gzipped when it is worth it and the caller said it could.
fn json_response<T: Serialize>(value: &T, request: &Request) -> Response {
    let Ok(body) = serde_json::to_vec(value) else {
        return Response::text(500, "cannot serialize");
    };

    if body.len() > COMPRESS_ABOVE && request.header_has("accept-encoding", "gzip") {
        if let Ok(packed) = gzip(&body) {
            return Response::new(200, "application/json; charset=utf-8", packed)
                .with("content-encoding", "gzip");
        }
    }
    Response::new(200, "application/json; charset=utf-8", body)
}

/// Below this a message is not worth compressing: deflate has a floor of a few
/// bytes and the cursor messages are under a hundred to begin with.
const COMPRESS_ABOVE: usize = 4096;

/// Baked into the page and repeated on every connect: a reconnect can land on
/// a server that was rebuilt in between, and the corner has to follow.
const VERSION: &str = env!("CARGO_PKG_VERSION");

static PAGE: LazyLock<Vec<u8>> = LazyLock::new(|| {
    include_str!("assets/index.html")
        .replace("{{version}}", VERSION)
        .into_bytes()
});

/// How long the server stays silent before reassuring the page it is there.
const HEARTBEAT: Duration = Duration::from_secs(10);

/// Raw deflate, which is what the browser's `DecompressionStream("deflate-raw")`
/// expects. tungstenite has no permessage-deflate, so this is done a layer up —
/// which also means only the messages worth it get compressed.
fn deflate_raw(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    read_all(flate2::read::DeflateEncoder::new(bytes, LEVEL))
}

/// gzip, for HTTP, where `deflate` means something browsers disagree about.
fn gzip(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    read_all(flate2::read::GzEncoder::new(bytes, LEVEL))
}

const LEVEL: flate2::Compression = flate2::Compression::new(6);

fn read_all(mut from: impl std::io::Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    from.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Guessed from the extension, defaulting to plain text so source files render
/// in the tab instead of prompting a download.
fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        // Structured text gets its registered type and the browser decides what
        // to do with it. Reading it as plain text is what the preview pane is
        // for; this route is the one that hands the file over honestly.
        "json" | "map" => "application/json",
        "jsonl" | "ndjson" => "application/x-ndjson",
        "md" | "markdown" => "text/markdown; charset=utf-8",
        "toml" => "application/toml",
        "yaml" | "yml" => "application/yaml",
        "csv" => "text/csv; charset=utf-8",
        "tsv" => "text/tab-separated-values; charset=utf-8",
        "xml" => "application/xml",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",

        "html" | "htm" => "text/html; charset=utf-8",
        "svg" => "image/svg+xml",

        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "jxl" => "image/jxl",

        "pdf" => "application/pdf",
        // Content usually decides these first; the names cover a file too
        // short or too odd for `media::sniff`.
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "wmv" | "asf" => "video/x-ms-asf",
        "3gp" => "video/3gpp",
        "3g2" => "video/3gpp2",
        // Not `.ts`: that is TypeScript far more often, and a real transport
        // stream is caught by its content.
        "m2ts" | "mts" => "video/mp2t",
        "mpg" | "mpeg" => "video/mpeg",
        "flv" => "video/x-flv",
        "ogv" => "video/ogg",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "aif" | "aiff" => "audio/aiff",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wma" => "audio/x-ms-asf",

        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",

        "wasm" => "application/wasm",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        "bz2" => "application/x-bzip2",
        "xz" => "application/x-xz",
        "tar" => "application/x-tar",
        "bin" | "exe" | "so" | "dylib" | "o" | "a" => "application/octet-stream",

        // Source code, logs and extensionless files have no registered type of
        // their own, so plain text is the accurate answer rather than a
        // fallback — and it is the one that renders in a tab.
        _ => "text/plain; charset=utf-8",
    }
}

/// Serves a file under `/f/<path>`, so the browser can open it in a tab.
///
/// Same gate as the preview: it has to be a file the tree is showing. Unlike
/// the preview there is no size limit — the browser streams it, and refusing to
/// open a large file behind a plain link would be surprising.
fn raw_file(request: &Request, state: &AppState) -> Handled {
    let reply = |r: Response| Handled::Reply(r);

    if state.preview.is_none() {
        return reply(Response::text(403, "file contents are disabled"));
    }

    // Built segment by segment: a URL always separates with `/`, and pushing
    // the whole thing as one string would leave a Windows path holding a
    // separator the platform does not read as one.
    let mut relative = PathBuf::new();
    for segment in request.path.trim_start_matches("/f/").split('/') {
        relative.push(segment);
    }
    if relative
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return reply(Response::text(400, "bad path"));
    }

    let Some(path) = state
        .session
        .visible_file(&state.session.root().join(relative))
    else {
        return reply(Response::text(404, "no such file in this tree"));
    };
    let Ok(meta) = std::fs::metadata(&path) else {
        return reply(Response::text(404, "cannot open it"));
    };
    let Ok(mut file) = std::fs::File::open(&path) else {
        return reply(Response::text(404, "cannot open it"));
    };
    let size = meta.len();
    // What the file is beats what it is called, for anything `media` knows:
    // a browser told `text/plain` about a video shows its bytes.
    let kind = {
        use std::io::{Read, Seek};
        let mut head = Vec::with_capacity(crate::media::HEAD);
        let sniffed = (&file)
            .take(crate::media::HEAD as u64)
            .read_to_end(&mut head)
            .ok()
            .and_then(|_| crate::media::sniff(&head));
        if file.rewind().is_err() {
            return reply(Response::text(500, "cannot read it"));
        }
        sniffed.unwrap_or_else(|| content_type(&path))
    };

    let mut headers = vec![
        ("content-type".into(), kind.into()),
        ("content-disposition".into(), "inline".into()),
        ("accept-ranges".into(), "bytes".into()),
        // A `text/plain` file that looks like HTML must stay text.
        ("x-content-type-options".into(), "nosniff".into()),
    ];
    // HTML, SVG and XML run scripts when opened as a top-level document, and
    // they would run against treex's own origin — able to drive the tree and
    // read every visible file. `sandbox` drops them into an opaque origin with
    // scripting off, which keeps the rendering without the reach. Only them:
    // it also stops the browser's own video and PDF viewers, which are pages
    // with scripts of their own, and `default-src 'none'` blocks the media.
    if scriptable(kind) {
        headers.push((
            "content-security-policy".into(),
            "sandbox; default-src 'none'; img-src 'self' data:; style-src 'unsafe-inline'".into(),
        ));
    }

    // One range, which is what a video element asks for to seek — and what
    // Safari insists on before it will play one at all.
    let (status, start, length) = match request.header("range").map(|r| byte_range(r, size)) {
        None | Some(Range::Ignored) => (200, 0, size),
        Some(Range::Bytes(start, end)) => {
            headers.push((
                "content-range".into(),
                format!("bytes {start}-{end}/{size}"),
            ));
            (206, start, end - start + 1)
        }
        Some(Range::Unsatisfiable) => {
            return reply(
                Response::text(416, "range not satisfiable")
                    .with("content-range", &format!("bytes */{size}")),
            );
        }
    };
    if start > 0 {
        use std::io::Seek;
        if file.seek(std::io::SeekFrom::Start(start)).is_err() {
            return reply(Response::text(500, "cannot seek it"));
        }
    }

    Handled::Reply(Response {
        status,
        headers,
        body: Body::File(tokio::fs::File::from_std(file), length),
    })
}

fn scriptable(content_type: &str) -> bool {
    [
        "text/html",
        "image/svg+xml",
        "application/xml",
        "application/xhtml+xml",
        "text/xml",
    ]
    .iter()
    .any(|kind| content_type.starts_with(kind))
}

#[derive(Debug, PartialEq)]
enum Range {
    /// Inclusive, as HTTP writes them.
    Bytes(u64, u64),
    Unsatisfiable,
    /// Not one this server answers; the whole file is.
    Ignored,
}

/// `bytes=0-99`, `bytes=100-` and `bytes=-100`. Several ranges at once get
/// the whole file, which the spec allows.
fn byte_range(header: &str, size: u64) -> Range {
    let Some(spec) = header.trim().strip_prefix("bytes=") else {
        return Range::Ignored;
    };
    if spec.contains(',') {
        return Range::Ignored;
    }
    let Some((from, to)) = spec.trim().split_once('-') else {
        return Range::Ignored;
    };
    let (from, to) = (from.trim(), to.trim());
    let parse = |s: &str| s.parse::<u64>().ok();
    let (start, end) = match (from.is_empty(), to.is_empty()) {
        (false, _) => match (
            parse(from),
            if to.is_empty() {
                Some(u64::MAX)
            } else {
                parse(to)
            },
        ) {
            (Some(start), Some(end)) if start <= end => (start, end.min(size.saturating_sub(1))),
            _ => return Range::Ignored,
        },
        (true, false) => match parse(to) {
            Some(0) => return Range::Unsatisfiable,
            Some(suffix) => (size.saturating_sub(suffix), size.saturating_sub(1)),
            None => return Range::Ignored,
        },
        (true, true) => return Range::Ignored,
    };
    if size == 0 || start >= size {
        return Range::Unsatisfiable;
    }
    Range::Bytes(start, end)
}

/// Reading a directory is blocking and its cost is set by the filesystem, not
/// by treex — a slow or hung network mount can take seconds. Doing that on a
/// runtime worker stalls every other request sharing it.
async fn apply_off_the_runtime(session: &Arc<Session>, cmd: Command) {
    if !cmd.may_block() {
        session.apply(cmd);
        return;
    }
    let session = session.clone();
    let _ = tokio::task::spawn_blocking(move || session.apply(cmd)).await;
}

async fn client(socket: WebSocketStream<tokio::net::TcpStream>, state: AppState) {
    let (mut tx, mut rx) = socket.split();
    let mut changed = state.session.subscribe();

    let send = {
        let session = state.session.clone();
        let preview = state.preview;
        tokio::spawn(async move {
            let mut sent_revision = u64::MAX;
            let mut sent_shape = u64::MAX;
            loop {
                // The cheap read first: it also answers whether the expensive
                // one is needed at all.
                let cursor = session.cursor();
                if cursor.revision != sent_revision {
                    let away = match cursor.viewing {
                        Some(_) => None,
                        None => session.open_file(),
                    };
                    let json = if cursor.shape == sent_shape {
                        serde_json::to_string(&ServerMsg::Cursor { cursor, away })
                    } else {
                        serde_json::to_string(&ServerMsg::Snapshot {
                            snapshot: &session.snapshot(),
                            away,
                            preview_limit: preview.map(|p| p.max_bytes),
                            version: VERSION,
                        })
                    };
                    let Ok(json) = json else { break };

                    // Text below the threshold, deflate above it. The client
                    // tells the two apart by frame type, so nothing has to be
                    // negotiated.
                    let frame = if json.len() > COMPRESS_ABOVE {
                        match deflate_raw(json.as_bytes()) {
                            Ok(packed) => Message::Binary(packed.into()),
                            Err(_) => Message::Text(json.into()),
                        }
                    } else {
                        Message::Text(json.into())
                    };
                    if tx.send(frame).await.is_err() {
                        break;
                    }
                    sent_revision = cursor.revision;
                    sent_shape = cursor.shape;
                }

                // Lagging only means we missed intermediate revisions; the next
                // snapshot is current either way, so it is not an error.
                match tokio::time::timeout(HEARTBEAT, changed.recv()).await {
                    // A quiet tree is indistinguishable from a wedged socket —
                    // a slept laptop or a dropped tunnel leaves one open with
                    // no close event — so say something on the way past.
                    Err(_) => {
                        let Ok(json) = serde_json::to_string(&ServerMsg::Alive) else {
                            break;
                        };
                        if tx.send(Message::Text(json.into())).await.is_err() {
                            break;
                        }
                        continue;
                    }
                    Ok(Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {}
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => break,
                }
                // A burst of filesystem events is one visible change; draining
                // it here means one snapshot rather than one per event.
                while changed.try_recv().is_ok() {}
            }
        })
    };

    while let Some(Ok(msg)) = rx.next().await {
        let Message::Text(text) = msg else { continue };
        let Ok(cmd) = serde_json::from_str::<Command>(&text) else {
            continue;
        };
        apply_off_the_runtime(&state.session, cmd).await;
    }
    send.abort();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cli_port_taken() {
        let held = bind(([127, 0, 0, 1], 0).into(), 1).await.unwrap();
        let taken = held.local_addr().unwrap();

        let next = bind(taken, 20).await.unwrap();
        let port = next.local_addr().unwrap().port();

        // Deliberately not `taken.port() + 1`: nothing promises the very next
        // port is free either, and on a busy machine it often is not. What is
        // promised is that it moves forward, within the attempts allowed, onto
        // something it could actually bind.
        assert_ne!(port, taken.port(), "it settled on a port already in use");
        assert!(
            (taken.port() + 1..=taken.port() + 20).contains(&port),
            "stepped from {} to {port}, past the twenty it was allowed",
            taken.port()
        );
    }

    #[test]
    fn web_range() {
        for row in crate::spec::table("web.range") {
            let header = row.get("Range header");
            let answer = match byte_range(header, row.number("file size")) {
                Range::Bytes(first, last) => format!("{first} to {last}"),
                Range::Unsatisfiable => "refused".into(),
                Range::Ignored => "whole file".into(),
            };
            assert_eq!(answer, row.get("=> answer"), "{header}");
        }
    }

    #[test]
    fn web_range_inside() {
        crate::spec::random(5000, |random| {
            let size = random.up_to(20) as u64;
            let mut end = || match random.up_to(9) {
                0 => String::new(),
                1 => u64::MAX.to_string(),
                _ => random.up_to(25).to_string(),
            };
            let header = format!("bytes={}-{}", end(), end());
            if let Range::Bytes(first, last) = byte_range(&header, size) {
                assert!(first <= last && last < size, "{header} of {size}");
            }
        });
    }

    #[tokio::test]
    async fn giving_up_reports_the_range_it_tried() {
        let held = bind(([127, 0, 0, 1], 0).into(), 1).await.unwrap();
        let addr = held.local_addr().unwrap();

        let err = bind(addr, 1).await.unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);
    }

    #[test]
    fn loopback_is_shown_as_localhost() {
        assert_eq!(
            display_urls(([127, 0, 0, 1], 11711).into()),
            ["http://localhost:11711"]
        );
        assert_eq!(
            display_url(([192, 168, 1, 4], 11711).into()),
            "http://192.168.1.4:11711"
        );
    }

    #[test]
    fn binding_all_interfaces_leads_with_a_reachable_address() {
        let urls = display_urls(([0, 0, 0, 0], 11711).into());
        assert!(urls.contains(&"http://localhost:11711".to_string()));

        // On a machine with a default route the LAN address must come first,
        // because that is the one another device can use.
        if let Some(ip) = outbound_ip() {
            assert_eq!(urls[0], format!("http://{ip}:11711"));
            assert_eq!(urls.len(), 2);
        }
    }
}
