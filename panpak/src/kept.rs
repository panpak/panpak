// SPDX-License-Identifier: MIT OR Apache-2.0
//! One more try for a request that a kept connection lost.
//!
//! A server may close a connection that it kept open just while the next request is on its way. `ureq` looks at a kept connection before it uses it, and that is a moment too
//! early: the request fails with no answer, and nothing is wrong with the network or the file. Such a request is made once more, on a new connection, and only when no byte of an
//! answer came. What comes back goes through the same checks as every answer.
use std::cell::Cell;
use std::io::ErrorKind;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, DefaultConnector, NextTimeout, Transport,
};
use ureq::Error;

thread_local! {
    /// The last request of this thread left on a kept connection, and no byte of its answer came. Each address of a redirect is a request.
    static UNANSWERED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Debug)]
pub struct Watch;

#[derive(Debug)]
pub struct Watched<T> {
    of: T,
    /// An answer came on this connection before.
    kept: bool,
}

/// The connector of the downloads.
pub fn connector() -> impl Connector {
    DefaultConnector::default().chain(Watch)
}

impl<In: Transport> Connector<In> for Watch {
    type Out = Watched<In>;
    fn connect(&self, _: &ConnectionDetails, open: Option<In>) -> Result<Option<Self::Out>, Error> {
        Ok(open.map(|of| Watched { of, kept: false }))
    }
}

impl<T: Transport> Transport for Watched<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.of.buffers()
    }
    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        let sent = self.of.transmit_output(amount, timeout);
        // Last: under this one there may be the connection to a proxy, which sets its own.
        UNANSWERED.set(self.kept);
        sent
    }
    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let came = self.of.await_input(timeout)?;
        if came {
            self.kept = true;
            UNANSWERED.set(false);
        }
        Ok(came)
    }
    fn is_open(&mut self) -> bool {
        self.of.is_open()
    }
    fn is_tls(&self) -> bool {
        self.of.is_tls()
    }
}

/// GET with this `Range`.
pub fn get(
    agent: &ureq::Agent,
    url: &str,
    range: &str,
) -> Result<ureq::http::Response<ureq::Body>, Error> {
    UNANSWERED.set(false);
    match agent.get(url).header("Range", range).call() {
        Err(Error::Io(e)) if closed(e.kind()) && UNANSWERED.get() => agent
            .get(url)
            .config()
            // No kept connection is young enough: a new one is opened.
            .max_idle_age(std::time::Duration::ZERO)
            .build()
            .header("Range", range)
            .call(),
        r => r,
    }
}

fn closed(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
    )
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    fn request(s: &mut TcpStream) {
        let (mut got, mut b) = (Vec::new(), [0; 512]);
        while !got.ends_with(b"\r\n\r\n") {
            let n = s.read(&mut b).unwrap();
            assert!(n > 0, "a whole request");
            got.extend_from_slice(&b[..n]);
        }
    }

    /// What two requests give when the server answers the first, and `then` to the second on the same connection before it closes it; and whether it saw a second connection.
    /// With `moved` the address is of another server, which sends each request on to this one.
    fn two_requests(then: &'static [u8], moved: bool) -> ([bool; 2], bool) {
        const WHOLE: &[u8] = b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/9\r\nContent-Length: 1\r\n\r\nx";
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut url = format!("http://{}/f", l.local_addr().unwrap());
        // It ends when the test does.
        if moved {
            let first = TcpListener::bind("127.0.0.1:0").unwrap();
            let on = format!("HTTP/1.1 302 Found\r\nLocation: {url}\r\nContent-Length: 0\r\n\r\n");
            url = format!("http://{}/f", first.local_addr().unwrap());
            std::thread::spawn(move || {
                for s in first.incoming() {
                    let (mut s, on) = (s.unwrap(), on.clone());
                    std::thread::spawn(move || loop {
                        request(&mut s);
                        s.write_all(on.as_bytes()).unwrap();
                    });
                }
            });
        }
        let (done, ended) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            request(&mut s);
            s.write_all(WHOLE).unwrap();
            request(&mut s);
            s.write_all(then).unwrap();
            drop(s);
            l.set_nonblocking(true).unwrap();
            // Until the client has both its answers.
            loop {
                let over = ended.try_recv().is_ok();
                if let Ok((mut s, _)) = l.accept() {
                    s.set_nonblocking(false).unwrap();
                    request(&mut s);
                    s.write_all(WHOLE).unwrap();
                    return true;
                }
                if over {
                    return false;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        });
        // Without TLS the agent of the downloads follows no redirect: this one is made as the other one is.
        let config = ureq::Agent::config_builder().max_redirects(3).build();
        let resolver = ureq::unversioned::resolver::DefaultResolver::default();
        let agent = ureq::Agent::with_parts(config, super::connector(), resolver);
        let ok = [(); 2].map(|()| {
            super::get(&agent, &url, "bytes=0-0")
                .and_then(|mut r| r.body_mut().read_to_vec())
                .is_ok()
        });
        // The server would wait for it without end.
        assert!(ok[0], "the first request");
        let _ = done.send(());
        (ok, server.join().unwrap())
    }

    #[test]
    fn a_request_that_a_kept_connection_lost_is_made_once_more() {
        for moved in [false, true] {
            assert_eq!(two_requests(b"", moved), ([true, true], true), "{moved}");
        }
    }

    #[test]
    fn a_request_with_the_beginning_of_an_answer_is_not_made_again() {
        assert_eq!(two_requests(b"HTTP/1.1 2", false), ([true, false], false));
    }

    #[test]
    fn a_new_connection_that_closes_is_an_error_at_once() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", l.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            request(&mut l.accept().unwrap().0);
            l.set_nonblocking(true).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            l.accept().is_err()
        });
        let agent = crate::agent_for(&url, true, 10).unwrap();
        assert!(crate::http_range(&agent, &url, 0, 0).is_err());
        assert!(server.join().unwrap(), "no second request");
    }
}
