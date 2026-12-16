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
fn serve_exposes_only_the_startup_snapshot_on_loopback() {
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
    let request = |path: &str| {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: {address}\r\n\r\n").unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    };
    fs::write(root.path().join("shop.vitrifi"), "feature Changed {}").unwrap();
    assert!(request("/shop.vitrifi").starts_with("HTTP/1.1 404"));
    let response = request("/");
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.contains("orders &amp; refunds"));
}
