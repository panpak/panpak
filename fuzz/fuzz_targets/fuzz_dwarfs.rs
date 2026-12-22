#![no_main]
// SPDX-License-Identifier: MIT OR Apache-2.0
use libfuzzer_sys::fuzz_target;

// The DwarFS image of an AppImage, read as `panpak convert` reads it (panpak/src/image.rs): the pinned reader of third_party/dwarfs with the same
// limits, a walk of every folder (each one once), every name checked, every file read in full. `convert` turns a panic of the reader into an
// error; here a panic is a finding.
fn walk(image: &[u8]) {
    let mut config = dwarfs::archive::Config::default();
    config
        .metadata_size_limit(64 << 20)
        .block_cache_size_limit(256 << 20);
    let Ok((index, mut archive)) = dwarfs::Archive::new_with_config(image, &config) else {
        return;
    };
    let root = index.root();
    let mut seen = std::collections::HashSet::new();
    seen.insert(dwarfs::archive::IsInode::inode_num(&root));
    let mut stack = vec![root];
    let mut read = 0u64;
    while let Some(dir) = stack.pop() {
        for entry in dir.entries() {
            let _ = entry.name().len();
            let inode = entry.inode();
            let _ = dwarfs::archive::IsInode::metadata(&inode)
                .file_type_mode()
                .mode_bits();
            match inode.classify() {
                dwarfs::InodeKind::Directory(d) => {
                    if seen.insert(dwarfs::archive::IsInode::inode_num(&inode)) {
                        stack.push(d);
                    }
                }
                dwarfs::InodeKind::File(f) => {
                    let chunks = dwarfs::AsChunks::as_chunks(&f);
                    let _ = chunks.clone().next().map(|c| (c.section_idx(), c.offset()));
                    let len = chunks.total_size();
                    // Read what a small image can hold, so that one input does not take the time of many.
                    if read.saturating_add(len) <= 16 << 20 {
                        read += len;
                        let mut r = dwarfs::AsChunks::as_reader(&f, &mut archive);
                        let mut sink = Vec::new();
                        let _ = std::io::Read::read_to_end(&mut r, &mut sink);
                    }
                }
                dwarfs::InodeKind::Symlink(s) => {
                    let _ = s.target().len();
                }
                _ => {}
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    // An AppImage: the image at the end of the runtime, as `convert` finds it.
    if let Ok(panpak_core::appimage::Image::Dwarfs(off)) =
        panpak_core::appimage::image_of(data, data.len() as u64)
    {
        if let Some(image) = usize::try_from(off).ok().and_then(|o| data.get(o..)) {
            walk(image);
        }
    }
    // A bare image.
    walk(data);
});
