//! Read-only JSON-RPC servers. Only framed protocol messages go to stdout.
mod lsp;
mod mcp;

use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
};

const MAX_MESSAGE: usize = 8 * 1024 * 1024;
const INVALID_PARAMS: (i32, &str) = (-32602, "Invalid params");
const METHOD_NOT_FOUND: (i32, &str) = (-32601, "Method not found");
type Reply = Result<Value, (i32, &'static str)>;

pub fn run(command: &str, root: &Path) -> Result<u8, String> {
    let lsp = match command {
        "lsp" => true,
        "mcp" => false,
        _ => return Err(format!("Unknown protocol {command}")),
    };
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if !root.is_dir() {
        return Err("Expected a workspace directory".into());
    }
    serve(&root, lsp, io::stdin().lock(), io::stdout().lock()).map_err(|e| e.to_string())
}

fn serve(
    root: &Path,
    lsp: bool,
    mut input: impl BufRead,
    mut output: impl Write,
) -> io::Result<u8> {
    let mut initialized = false;
    let mut shutdown = false;
    while let Some(bytes) = read_message(&mut input, lsp)? {
        let request: Value = match serde_json::from_slice(&bytes) {
            Ok(request) => request,
            Err(_) => {
                send(&mut output, lsp, error(&Value::Null, -32700, "Parse error"))?;
                continue;
            }
        };
        let id = &request["id"];
        if request["jsonrpc"] != "2.0"
            || !request["method"].is_string()
            || !(id.is_number() || id.is_string() || id.is_null())
        {
            send(
                &mut output,
                lsp,
                error(&Value::Null, -32600, "Invalid Request"),
            )?;
            continue;
        }
        let method = request["method"].as_str().unwrap();
        let params = &request["params"];
        if request.get("id").is_none() {
            if lsp && method == "exit" {
                return Ok(u8::from(!shutdown));
            }
            if lsp && initialized && !shutdown {
                if let Some(notification) = lsp::notification(root, method, params) {
                    send(&mut output, lsp, notification)?;
                }
            }
            continue;
        }
        let reply = match method {
            _ if shutdown => Err((-32600, "Server shut down")),
            "initialize" if initialized => Err((-32600, "Already initialized")),
            "initialize" => {
                initialized = true;
                Ok(if lsp {
                    lsp::initialize()
                } else {
                    mcp::initialize(params)
                })
            }
            "ping" if !lsp => Ok(json!({})),
            _ if !initialized => Err((-32002, "Server not initialized")),
            "shutdown" if lsp => {
                shutdown = true;
                Ok(Value::Null)
            }
            _ if lsp => lsp::request(root, method, params),
            _ => mcp::request(root, method, params),
        };
        let message = match reply {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err((code, message)) => error(id, code, message),
        };
        send(&mut output, lsp, message)?;
    }
    Ok(0)
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn send(out: &mut impl Write, lsp: bool, message: Value) -> io::Result<()> {
    let body = message.to_string();
    if lsp {
        write!(out, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    } else {
        writeln!(out, "{body}")?;
    }
    out.flush()
}

fn read_message(input: &mut impl BufRead, lsp: bool) -> io::Result<Option<Vec<u8>>> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid or oversized protocol frame",
        )
    };
    let mut body = Vec::new();
    if lsp {
        let mut headers = input.by_ref().take(8192);
        let mut length = None;
        let mut line = String::new();
        loop {
            line.clear();
            if headers.read_line(&mut line)? == 0 && headers.limit() == 8192 {
                return Ok(None);
            }
            if line == "\r\n" {
                break;
            }
            let (key, value) = line.split_once(':').ok_or_else(invalid)?;
            if key.eq_ignore_ascii_case("Content-Length") {
                if length.is_some() {
                    return Err(invalid());
                }
                length = Some(value.trim().parse::<usize>().map_err(|_| invalid())?);
            }
        }
        body.resize(length.filter(|n| *n <= MAX_MESSAGE).ok_or_else(invalid)?, 0);
        input.read_exact(&mut body)?;
    } else {
        let size = input
            .take(MAX_MESSAGE as u64 + 1)
            .read_until(b'\n', &mut body)?;
        if size == 0 {
            return Ok(None);
        }
        if size > MAX_MESSAGE {
            return Err(invalid());
        }
    }
    Ok(Some(body))
}

enum Query<'a> {
    Map,
    Contract(&'a str),
    Impact(&'a str),
}

impl Query<'_> {
    fn run(self, root: &Path) -> Result<Value, String> {
        match self {
            Self::Map => crate::workspace::snapshot(root, None),
            Self::Contract(path) => {
                crate::workspace::snapshot(root, Some(workspace_file(root, path)?))
            }
            Self::Impact(path) => crate::impact::report(root, workspace_file(root, path)?),
        }
    }
}

fn workspace_file<'a>(root: &Path, entry: &'a str) -> Result<&'a Path, String> {
    let path = Path::new(entry);
    if path.components().any(|part| {
        !matches!(
            part,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    }) || !root
        .join(path)
        .canonicalize()
        .is_ok_and(|file| file.starts_with(root) && file.is_file())
    {
        return Err("Expected a repository-relative file inside the workspace".into());
    }
    Ok(path)
}
