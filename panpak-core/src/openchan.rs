// SPDX-License-Identifier: MIT OR Apache-2.0
//! The part of the address-opening channel that decides: the shape of a request and the answer. No socket, no process: the stub's `opener` module does those, and the fuzz target
//! feeds this module with arbitrary bytes. Rules: PANPAK-FORMAT.md §9.3.
use crate::openurl::{check_url, MAX_URL};

/// The longest request: `OPEN `, an address, a line break.
pub const MAX_REQUEST: usize = MAX_URL + "OPEN ".len() + 1;

/// Where addresses go after the checks.
pub trait Target: Send + 'static {
    fn open(&mut self, url: &str) -> Result<(), String>;
}

/// Answer one request, as bytes read from the socket: exactly `OPEN <address>` and one line break, at
/// most `MAX_REQUEST` bytes, UTF-8. The reply is `OK` or `ERR <reason>`. The target gets an address only if `check_url` accepts it.
pub fn handle(request: &[u8], target: &mut dyn Target) -> String {
    let Some(line) = request
        .strip_suffix(b"\n")
        .filter(|_| request.len() <= MAX_REQUEST)
    else {
        return "ERR bad request".into();
    };
    let Some(url) = std::str::from_utf8(line)
        .ok()
        .and_then(|l| l.strip_prefix("OPEN "))
    else {
        return "ERR bad request".into();
    };
    if let Err(e) = check_url(url) {
        return format!("ERR {}", e.to_string().replace(['\n', '\r'], " "));
    }
    match target.open(url) {
        Ok(()) => "OK".into(),
        Err(e) => format!(
            "ERR cannot open: {}",
            e.replace(['\n', '\r'], " ")
                .chars()
                .take(160)
                .collect::<String>()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Vec<String>);
    impl Target for Fake {
        fn open(&mut self, url: &str) -> Result<(), String> {
            self.0.push(url.to_string());
            Ok(())
        }
    }

    #[test]
    fn only_good_addresses_reach_the_target() {
        let mut f = Fake(Vec::new());
        let mut run = |req: &[u8]| handle(req, &mut f);
        assert_eq!(run(b"OPEN https://example.org/\n"), "OK");
        for bad in [
            &b"OPEN file:///etc/passwd\n"[..],
            b"OPEN mailto:a@b.org?attach=/etc/passwd\n",
            b"OPEN -x\n",
            b"hello\n",
            b"OPEN  https://example.org/\n",
            b"OPEN https://example.org/",
            b"OPEN https://example.org/\n\n",
            b"OPEN https://example.org/\nOPEN https://example.org/\n",
            b"OPEN https://example.org/\r\n",
            b"open https://example.org/\n",
            b"OPEN https://example.org/\xff\n",
            b"\n",
            b"",
        ] {
            assert!(run(bad).starts_with("ERR"), "{bad:?}");
        }
        let long = [
            b"OPEN https://e.org/".as_slice(),
            &vec![b'a'; MAX_REQUEST],
            b"\n",
        ]
        .concat();
        assert!(run(&long).starts_with("ERR"));
        assert_eq!(f.0, ["https://example.org/"]);
    }
}
