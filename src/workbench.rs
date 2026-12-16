use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    time::Duration,
};

pub fn run(command: &str, root: &Path, out: Option<&Path>, port: u16) -> Result<u8, String> {
    if command == "serve" && out.is_some() {
        return Err("serve does not accept --out".into());
    }
    let snapshot = crate::workspace::snapshot(root, None)?;
    // Data goes into a text node, never an executable script or HTML attribute.
    let data = serde_json::to_string_pretty(&snapshot)
        .map_err(|e| e.to_string())?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let html = include_str!("workbench/index.html")
        .replace("/* styles */", include_str!("workbench/style.css"))
        .replace("/* logic */", include_str!("workbench/app.js"))
        .replace("<!-- snapshot -->", &data);
    match command {
        "report" => match out {
            Some(path) => {
                let path = root.join(path);
                fs::write(&path, html).map_err(|e| format!("{}: {e}", path.display()))?;
            }
            None => io::stdout()
                .write_all(html.as_bytes())
                .map_err(|e| e.to_string())?,
        },
        "serve" => serve(port, &html).map_err(|e| format!("serve: {e}"))?,
        _ => return Err(format!("Unknown workbench command: {command}")),
    }
    Ok(0)
}

fn serve(port: u16, html: &str) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let address = listener.local_addr()?.to_string();
    writeln!(io::stdout(), "http://{address}/")?;
    for stream in listener.incoming() {
        let stream = stream?;
        // A disconnected browser must not end the session.
        let _ = respond(stream, &address, html);
    }
    Ok(())
}

fn respond(mut stream: TcpStream, address: &str, html: &str) -> io::Result<()> {
    let timeout = Some(Duration::from_secs(2));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    let mut request = BufReader::new((&stream).take(16384));
    let mut line = String::new();
    request.read_line(&mut line)?;
    let get = matches!(line.trim_end(), "GET / HTTP/1.1" | "GET / HTTP/1.0");
    let mut host = false;
    loop {
        line.clear();
        request.read_line(&mut line)?;
        if line == "\r\n" {
            break;
        }
        if line.is_empty() {
            return Ok(());
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("Host") {
                if host || value.trim() != address {
                    return write_response(&mut stream, "400 Bad Request", "Invalid host");
                }
                host = true;
            }
        }
    }
    if get && host {
        write_response(&mut stream, "200 OK", html)
    } else {
        write_response(&mut stream, "404 Not Found", "Not found")
    }
}

fn write_response(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\n\
         Content-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\
         Connection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body.as_bytes())
}
