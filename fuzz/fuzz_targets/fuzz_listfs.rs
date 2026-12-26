#![no_main]
// SPDX-License-Identifier: MIT OR Apache-2.0
use libfuzzer_sys::fuzz_target;

// The links of a tree that is only a list of names are followed as the kernel follows them: the same tree is made in a folder of its own, and every answer is
// compared.
fuzz_target!(|data: &[u8]| {
    let dir = std::env::temp_dir().join(format!("panpak-fuzz-listfs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).expect("a folder");
    let r = panpak_core::listfs::same_as_the_kernel(data, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = r {
        panic!("{e}");
    }
});
