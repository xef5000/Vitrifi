use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_vitrifi");

fn fixture() -> TempDir {
    let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    fs::write(
        root.path().join("shop.vitrifi"),
        r#"feature Shop {
        purpose "Review </pre></script><b>orders & refunds</b>";
        requirement Receipts "Provide receipts";
    }"#,
    )
    .unwrap();
    root
}

#[test]
fn report_preserves_text_without_turning_it_into_markup() {
    let root = fixture();
    let report = Command::new(BIN)
        .args(["report", "--root"])
        .arg(root.path())
        .output()
        .unwrap();
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    let html = String::from_utf8(report.stdout).unwrap();
    assert!(html.contains("&lt;/pre&gt;&lt;/script&gt;&lt;b&gt;orders &amp; refunds"));
    assert_eq!(html.matches("</script>").count(), 1);
    assert!(!html.contains("fetch("));
    assert!(html.contains("connect-src 'none'"));
    assert!(Command::new(BIN)
        .args(["report", "--out", "view.html", "--root"])
        .arg(root.path())
        .status()
        .unwrap()
        .success());
    assert_eq!(
        fs::read_to_string(root.path().join("view.html")).unwrap(),
        html
    );
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn serve_refreshes_disk_data_only_on_local_routes() {
    let root = fixture();
    let mut server = Server(
        Command::new(BIN)
            .args(["serve", "--port", "0", "--root"])
            .arg(root.path())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut url = String::new();
    BufReader::new(server.0.stdout.take().unwrap())
        .read_line(&mut url)
        .unwrap();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    let address = url
        .trim()
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let send = |path: &str, headers: &str| {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\n{headers}\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    };
    let host = format!("Host: {address}");
    let request = |path: &str| send(path, &host);
    assert!(request("/shop.vitrifi").starts_with("HTTP/1.1 404"));
    assert!(request("/snapshot.json?path=shop.vitrifi").starts_with("HTTP/1.1 404"));
    for headers in [
        "Host: example.org",
        "Accept: */*",
        &format!("{host}\r\n{host}"),
    ] {
        assert!(send("/snapshot.json", headers).starts_with("HTTP/1.1 400"));
    }
    let response = request("/");
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.contains("orders &amp; refunds"));
    assert!(response.contains("connect-src 'self'"));
    fs::write(root.path().join("shop.vitrifi"), "feature Changed {}").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    let response = request("/snapshot.json");
    let (headers, data) = response.split_once("\r\n\r\n").unwrap();
    assert!(headers.contains("Content-Type: application/json"));
    let data: serde_json::Value = serde_json::from_str(data).unwrap();
    assert_eq!(data["features"][0]["name"], "Changed");
    assert!(!request("/").contains("orders &amp; refunds"));
}

#[test]
fn report_validates_focus_and_comparison() {
    let root = fixture();
    let report = |args: &[&str]| {
        Command::new(BIN)
            .args(["report", "--root"])
            .arg(root.path())
            .args(args)
            .output()
            .unwrap()
    };
    let out = report(&["--feature", "Shop"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let html = String::from_utf8(out.stdout).unwrap();
    let text = html
        .split_once(r#"<pre id="data">"#)
        .unwrap()
        .1
        .split_once("</pre>")
        .unwrap()
        .0;
    let data: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(data["focus"], "Shop");
    assert_eq!(data["ladder"][0]["id"], "Shop::Receipts");
    assert_eq!(data["ladder"][0]["status"], "missing");
    assert!(!report(&["--feature", "Sho"]).status.success());
    assert!(!report(&["--base", "missing-revision"]).status.success());
}
