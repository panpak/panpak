#![no_main]
// SPDX-License-Identifier: MIT OR Apache-2.0
use libfuzzer_sys::fuzz_target;
use panpak_core::pulsefilter::{Filter, NOT_A_COMMAND, REFUSED};

// The sound filter, fed with what an app can write to its sound socket, cut in pieces of a length that the first byte gives. It must never panic, and what goes to the server,
// read whole as PipeWire reads it, must be what the app sent with only the numbers of the refused commands changed.
fuzz_target!(|data: &[u8]| {
    let Some((&cut, rest)) = data.split_first() else {
        return;
    };
    let (mut f, mut up) = (Filter::default(), rest.to_vec());
    let ok = up
        .chunks_mut(usize::from(cut) + 1)
        .all(|p| f.pass(p).is_ok());
    let word = |b: &[u8], at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    let (mut want, mut at, mut good) = (rest.to_vec(), 0, true);
    while at + 20 <= want.len() {
        let length = word(&want, at) as usize;
        if word(&want, at + 4) == u32::MAX {
            if length < 5 || want.get(at + 20).is_some_and(|b| *b != b'L') {
                good = false;
                break;
            }
            if at + 25 <= want.len() && REFUSED.contains(&word(&want, at + 21)) {
                want[at + 21..at + 25].copy_from_slice(&NOT_A_COMMAND.to_be_bytes());
            }
        }
        at += 20 + length;
    }
    assert_eq!(ok, good);
    assert!(!ok || up == want);
});
