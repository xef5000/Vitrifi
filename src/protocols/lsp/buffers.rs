use std::{
    borrow::Cow,
    collections::BTreeMap,
    fmt::Write,
    path::{Component, Path},
};
use vitrifi::compiler;

pub(super) type Buffers = BTreeMap<String, String>;

// Keep URI paths and repository keys slash-separated. Canonical Windows
// paths can have a verbatim prefix, which belongs only on filesystem calls.
fn uri_root(root: &str, windows: bool) -> Option<String> {
    if !windows {
        return root
            .starts_with('/')
            .then(|| root.trim_end_matches('/').to_owned());
    }
    let root = root
        .strip_prefix(r"\\?\")
        .unwrap_or(root)
        .replace('\\', "/");
    let drive = root.as_bytes().first()?;
    if !drive.is_ascii_alphabetic() || !root[1..].starts_with(":/") {
        return None;
    }
    Some(format!(
        "/{}{}",
        drive.to_ascii_uppercase() as char,
        root[1..].trim_end_matches('/')
    ))
}

fn valid_key(path: &str, windows: bool) -> bool {
    !path.contains(['\\', '\0'])
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && (!windows || (!part.contains(':') && !part.ends_with(['.', ' '])))
        })
}

fn decode(root: &str, uri: &str, windows: bool) -> Option<String> {
    let encoded = uri.strip_prefix("file://")?;
    if !encoded.starts_with('/') || encoded.contains(['?', '#']) {
        return None;
    }
    let mut decoded = Vec::new();
    let mut bytes = encoded.bytes();
    while let Some(b) = bytes.next() {
        decoded.push(if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else {
            b
        });
    }
    let mut path = String::from_utf8(decoded).ok()?;
    if windows {
        path.get_mut(1..2)?.make_ascii_uppercase();
    }
    let root = uri_root(root, windows)?;
    let key = path.strip_prefix(&root)?.strip_prefix('/')?;
    valid_key(key, windows).then(|| key.to_owned())
}

pub(super) fn relative(root: &Path, uri: &str) -> Option<String> {
    let path = decode(root.to_str()?, uri, cfg!(windows))?;
    inside(root, &path).then_some(path)
}

// Check ancestors even for new, unsaved files; a buffer must not bypass the
// compiler's prohibition on symlinked sources.
fn inside(root: &Path, path: &str) -> bool {
    if !valid_key(path, cfg!(windows)) {
        return false;
    }
    let mut full = root.to_owned();
    for part in Path::new(path).components() {
        let Component::Normal(part) = part else {
            return false;
        };
        full.push(part);
        match full.symlink_metadata() {
            Ok(meta) if meta.is_file() || meta.is_dir() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return false,
        }
    }
    !full.is_dir()
}

pub(super) fn uri(root: &Path, path: &str) -> Option<String> {
    encode(root.to_str()?, path, cfg!(windows))
}

fn encode(root: &str, path: &str, windows: bool) -> Option<String> {
    let path = if windows {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    };
    if !valid_key(&path, windows) {
        return None;
    }
    let root = uri_root(root, windows)?;
    let mut result = String::from("file://");
    for (i, byte) in format!("{root}/{path}").bytes().enumerate() {
        if byte.is_ascii_alphanumeric()
            || b"/-._~".contains(&byte)
            || (windows && i == 2 && byte == b':')
        {
            result.push(byte as char);
        } else {
            write!(result, "%{byte:02X}").ok()?;
        }
    }
    Some(result)
}

pub(super) struct Workspace<'a> {
    pub root: &'a Path,
    pub buffers: &'a Buffers,
}

impl Workspace<'_> {
    pub fn read(&self, path: &str) -> Option<Cow<'_, str>> {
        if !inside(self.root, path) {
            return None;
        }
        match self.buffers.get(path) {
            Some(text) => Some(Cow::Borrowed(text)),
            None => compiler::read_inside(self.root, path).ok().map(Cow::Owned),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    #[test]
    fn local_drive_paths_round_trip_without_native_or_verbatim_separators() {
        for root in [r"C:\project", r"\\?\C:\project", r"c:\project\"] {
            let path = "src/cart 🛒.vitrifi";
            let uri = "file:///C:/project/src/cart%20%F0%9F%9B%92.vitrifi";
            assert_eq!(encode(root, path, true).as_deref(), Some(uri));
            assert_eq!(
                encode(root, r"src\cart 🛒.vitrifi", true).as_deref(),
                Some(uri)
            );
            assert_eq!(decode(root, uri, true).as_deref(), Some(path));
            assert_eq!(
                decode(root, "file:///c%3A/project/cart.vitrifi", true).as_deref(),
                Some("cart.vitrifi")
            );
        }
        assert_eq!(
            encode(r"C:\", "cart.vitrifi", true).as_deref(),
            Some("file:///C:/cart.vitrifi")
        );
        assert_eq!(
            encode("/", "cart.vitrifi", false).as_deref(),
            Some("file:///cart.vitrifi")
        );
    }

    #[test]
    fn drive_and_directory_boundaries_are_not_uri_prefixes() {
        for uri in [
            "file:///D:/project/cart.vitrifi",
            "file:///C:/project2/cart.vitrifi",
            "file:///C:/project/%2e%2e/cart.vitrifi",
            "file:///C:/project/src/%5C..%5Ccart.vitrifi",
            "file:///C:/project/src/D:/cart.vitrifi",
            "file://server/C:/project/cart.vitrifi",
        ] {
            assert!(decode(r"\\?\C:\project", uri, true).is_none(), "{uri}");
        }
        assert!(encode(r"\\server\share", "cart.vitrifi", true).is_none());
    }
}
