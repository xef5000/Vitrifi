use std::{
    fs,
    io::{self, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

pub fn run(
    command: &str,
    root: &Path,
    out: Option<&Path>,
    port: u16,
    base: Option<&str>,
    feature: Option<&str>,
) -> Result<u8, String> {
    if command == "serve" && out.is_some() {
        return Err("serve does not accept --out".into());
    }
    let load = |initial: bool| {
        let mut data = crate::workspace::snapshot(root, None)?;
        if let Some(name) = feature {
            if initial
                && !data["features"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row["name"] == name))
            {
                return Err(format!("Unknown feature: {name}"));
            }
            data["focus"] = name.into();
        }
        if let Some(base) = base {
            data["review"] = crate::trust::diff(root, base)?;
        }
        let json = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
        if command == "serve" && json.len() > 16 * 1024 * 1024 {
            return Err("Live snapshot exceeds 16 MiB; use report or a smaller root".into());
        }
        Ok(json)
    };
    match command {
        "report" => {
            let html = page(&load(true)?, false);
            match out {
                Some(path) => {
                    let path = root.join(path);
                    fs::write(&path, html).map_err(|e| format!("{}: {e}", path.display()))?;
                }
                None => io::stdout()
                    .write_all(html.as_bytes())
                    .map_err(|e| e.to_string())?,
            }
        }
        "serve" => {
            load(true)?;
            serve(port, || load(false)).map_err(|e| format!("serve: {e}"))?;
        }
        _ => return Err(format!("Unknown workbench command: {command}")),
    }
    Ok(0)
}

fn page(data: &str, live: bool) -> String {
    // Insert untrusted text last; never interpret it as a template or script.
    let escaped = data
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    include_str!("workbench/index.html")
        .replace("/* styles */", include_str!("workbench/style.css"))
        .replace("/* logic */", include_str!("workbench/app.js"))
        .replace(
            "/* refresh */",
            if live {
                include_str!("workbench/live.js")
            } else {
                ""
            },
        )
        .replace(
            "connect-src 'none'",
            if live {
                "connect-src 'self'"
            } else {
                "connect-src 'none'"
            },
        )
        .replace("<!-- snapshot -->", &escaped)
}

fn serve(port: u16, load: impl Fn() -> Result<String, String>) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let address = listener.local_addr()?.to_string();
    writeln!(io::stdout(), "http://{address}/")?;
    // One scan at a time, shared across tabs. Cache failures too, but never
    // present a stale snapshot as a successful refresh.
    let mut refreshed: Option<Instant> = None;
    let mut cache = None;
    for stream in listener.incoming() {
        let mut stream = stream?;
        let Ok(route) = request(&mut stream, &address) else {
            continue;
        };
        if refreshed.is_none_or(|time| time.elapsed() >= Duration::from_secs(1)) {
            cache = load()
                .map_err(|message| eprintln!("Refresh failed: {message}"))
                .ok();
            refreshed = Some(Instant::now());
        }
        let _ = match &cache {
            None => respond(
                &mut stream,
                "503 Service Unavailable",
                "text/plain",
                "Refresh failed",
            ),
            Some(data) => match route {
                Route::Page => respond(&mut stream, "200 OK", "text/html", &page(data, true)),
                Route::Snapshot => respond(&mut stream, "200 OK", "application/json", data),
            },
        };
    }
    Ok(())
}

enum Route {
    Page,
    Snapshot,
}

fn request(stream: &mut TcpStream, address: &str) -> io::Result<Route> {
    let timeout = Duration::from_secs(2);
    stream.set_write_timeout(Some(timeout))?;
    let deadline = Instant::now() + timeout;
    let mut buffer = [0; 16384];
    let mut used = 0;
    let header = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() || used == buffer.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        stream.set_read_timeout(Some(remaining))?;
        let n = stream.read(&mut buffer[used..])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let start = used.saturating_sub(3);
        used += n;
        if let Some(end) = buffer[start..used]
            .windows(4)
            .position(|s| s == b"\r\n\r\n")
        {
            break std::str::from_utf8(&buffer[..start + end])
                .map_err(|_| io::ErrorKind::InvalidData)?;
        }
    };
    let mut lines = header.split("\r\n");
    let route = lines.next();
    let mut host = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return reject(stream);
        };
        if name.trim() != name || line.contains(['\n', '\r']) {
            return reject(stream);
        }
        if name.eq_ignore_ascii_case("Host") {
            if host || value.trim_matches([' ', '\t']) != address {
                return reject(stream);
            }
            host = true;
        }
    }
    if !host {
        return reject(stream);
    }
    match route {
        Some("GET / HTTP/1.1" | "GET / HTTP/1.0") => Ok(Route::Page),
        Some("GET /snapshot.json HTTP/1.1" | "GET /snapshot.json HTTP/1.0") => Ok(Route::Snapshot),
        _ => {
            respond(stream, "404 Not Found", "text/plain", "Not found")?;
            Err(io::ErrorKind::NotFound.into())
        }
    }
}

fn reject(stream: &mut TcpStream) -> io::Result<Route> {
    respond(stream, "400 Bad Request", "text/plain", "Invalid request")?;
    Err(io::ErrorKind::InvalidData.into())
}

fn respond(stream: &mut TcpStream, status: &str, mime: &str, body: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\n\
         Content-Type: {mime}; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\n\
         X-Frame-Options: DENY\r\n\
         Connection: close\r\n\r\n",
        body.len()
    )?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut bytes = body.as_bytes();
    while !bytes.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        stream.set_write_timeout(Some(remaining))?;
        let sent = stream.write(bytes)?;
        if sent == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[sent..];
    }
    Ok(())
}
