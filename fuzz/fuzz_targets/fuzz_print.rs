#![no_main]
// SPDX-License-Identifier: MIT OR Apache-2.0
use libfuzzer_sys::fuzz_target;
use panpak_core::printfilter::{allowed_op, Filter, Forwarded};

// The print filter of the router (docs/PRINTING.md), fed with what an app can write to its print socket, in pieces of any size. The first
// byte says how the rest is cut. It must never panic, and:
// - every POST that goes to cupsd is an allowed operation;
// - what goes to cupsd is in the filter's own form: a new filter fed with it refuses nothing and gives back the same bytes and requests;
// - a refusal is an HTTP answer, and nothing more is read after it.
// Both filters put the same user name in the requests (the router's rewrite of `requesting-user-name`), so the second gives back the
// same bytes only if the rewrite is stable.
fuzz_target!(|data: &[u8]| {
    let Some((&cut, rest)) = data.split_first() else {
        return;
    };
    let step = usize::from(cut % 64) + 1;
    let mut f = Filter::for_user(Some("fuzz-user"));
    let (mut up, mut forwarded): (Vec<u8>, Vec<Forwarded>) = (Vec::new(), Vec::new());
    let mut refused = false;
    for piece in rest.chunks(step) {
        let fed = f.feed(piece);
        if refused {
            assert!(fed.up.is_empty() && fed.app.is_empty() && fed.refusal.is_none());
        }
        up.extend_from_slice(&fed.up);
        forwarded.extend(fed.forwarded);
        if let Some(r) = fed.refusal {
            assert!(r.answer.starts_with(b"HTTP/1.1 "));
            refused = true;
        }
    }
    for fw in &forwarded {
        match fw.method {
            "POST" => assert!(fw.op.is_some_and(|o| allowed_op(o).is_some())),
            "GET" => assert!(fw.op.is_none() && fw.path.ends_with(".ppd")),
            m => panic!("method {m}"),
        }
    }
    let mut g = Filter::for_user(Some("fuzz-user"));
    let again = g.feed(&up);
    assert!(again.refusal.is_none());
    assert_eq!(again.up, up);
    assert_eq!(again.forwarded, forwarded);
});
