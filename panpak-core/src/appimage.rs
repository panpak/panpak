// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where the image of an AppImage is (PANPAK-FORMAT.md §7.9, "The image of the AppImage"). An AppImage of type 2 is an ELF program, the runtime, followed by the image of
//! the files: the image starts where the ELF ends, after its table of section headers, as the runtime itself computes it
//! (`e_shoff + e_shnum * e_shentsize`). `panpak convert` looks for the image there, so a string in the runtime that looks like an
//! image is never taken. The image is a squashfs 4 (most AppImages) or a DwarFS (some made with uruntime). The file is untrusted input:
//! nothing here runs it.
//!
//! The runtime uruntime starts the second of two images when the first one is in its slot for a description: a squashfs, zeros up to 128 KiB, then a DwarFS
//! (`payload_offset_after_metadata` in its src/main.rs, commit e025236c). The same rule holds here; nothing else is searched for, and another layout is refused.

/// Bytes that must be readable after the start of the image to tell its kind.
pub const HEAD_AFTER: usize = 96;

/// How much of the file `panpak convert` reads to find the image: the whole runtime, which is 1 to 2 MB in a usual AppImage.
pub const HEAD_MAX: u64 = 64 << 20;

/// The slot of uruntime for a small squashfs with the icon and the desktop file, for programs that draw thumbnails. The app is the DwarFS right after it.
const SLOT: u64 = 128 << 10;

/// The kind of image, and where it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Image {
    Squashfs(u64),
    Dwarfs(u64),
}

/// Why no image was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoImage {
    /// The file does not start with a little-endian ELF of 32 or 64 bits.
    NotElf,
    /// The end of the ELF, with the bytes that tell the kind of image, is past the end of the file: the file is cut short.
    PastEnd(u64),
    /// The end of the ELF is inside the file but past the bytes that were read (`HEAD_MAX`).
    PastHead(u64),
    /// At the end of the ELF there is neither a squashfs 4 nor a DwarFS image.
    Unknown(u64),
    /// A squashfs with more data after it than it has itself, and not in the layout of uruntime: which part is the app cannot be told.
    Two(u64),
}

impl std::fmt::Display for NoImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoImage::NotElf => write!(f, "not an AppImage of type 2: the file does not start with an ELF runtime"),
            NoImage::PastEnd(o) => write!(f, "the AppImage runtime ends at {o}, past the end of the file (truncated?)"),
            NoImage::PastHead(o) => write!(
                f,
                "the AppImage runtime ends at {o}, past the {} MiB that convert reads: not a usual AppImage runtime",
                HEAD_MAX >> 20
            ),
            NoImage::Unknown(o) => write!(
                f,
                "no squashfs 4 or DwarFS image at the end of the runtime of the AppImage (offset {o})"
            ),
            NoImage::Two(o) => write!(
                f,
                "the AppImage has a small image at {o} and more data after it, in a form that convert does not know: it cannot tell which one is the app"
            ),
        }
    }
}

/// The offset where the ELF at the start of `head` ends: the end of its table of section headers. `None` for a file that is not a
/// little-endian ELF of 32 or 64 bits.
pub fn runtime_end(head: &[u8]) -> Option<u64> {
    if head.len() < 64 || &head[0..4] != b"\x7fELF" || head[5] != 1 {
        return None;
    }
    let u16_at = |o: usize| u16::from_le_bytes([head[o], head[o + 1]]) as u64;
    let (shoff, shentsize, shnum) = match head[4] {
        2 => (
            u64::from_le_bytes(head[0x28..0x30].try_into().expect("8 bytes")),
            u16_at(0x3a),
            u16_at(0x3c),
        ),
        1 => (
            u32::from_le_bytes(head[0x20..0x24].try_into().expect("4 bytes")) as u64,
            u16_at(0x2e),
            u16_at(0x30),
        ),
        _ => return None,
    };
    shoff.checked_add(shentsize * shnum)
}

/// A squashfs 4 superblock at the start of `b`: the magic, version 4, a block size that is a power of two from 4 KiB to 1 MiB and agrees
/// with its logarithm, and a sane count of inodes.
pub fn squashfs_superblock_ok(b: &[u8]) -> bool {
    if b.len() < 32 || &b[0..4] != b"hsqs" {
        return false;
    }
    let u16le = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
    let u32le = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let (inodes, block, block_log) = (u32le(4), u32le(12), u16le(22));
    u16le(28) == 4
        && (12..=20).contains(&block_log)
        && block == 1u32 << block_log
        && inodes > 0
        && inodes < 100_000_000
}

/// The image of the AppImage whose first bytes are `head` (the runtime and what follows it: `HEAD_AFTER` bytes tell the kind of image, `SLOT` and a few more
/// whether it is only a description), and `len` the size of the file.
pub fn image_of(head: &[u8], len: u64) -> Result<Image, NoImage> {
    let end = runtime_end(head).ok_or(NoImage::NotElf)?;
    if end.checked_add(HEAD_AFTER as u64).is_none_or(|e| e > len) {
        return Err(NoImage::PastEnd(end));
    }
    let at = usize::try_from(end)
        .ok()
        .filter(|&a| a.checked_add(HEAD_AFTER).is_some_and(|e| e <= head.len()))
        .ok_or(NoImage::PastHead(end))?;
    let b = &head[at..at + HEAD_AFTER];
    if squashfs_superblock_ok(b) {
        // The bytes that the squashfs says it takes.
        let used = u64::from_le_bytes(b[40..48].try_into().expect("8 bytes"));
        let slot = &head[at..head.len().min(at + SLOT as usize)];
        let rest = usize::try_from(used).ok().and_then(|n| slot.get(n..));
        let app = head.get(at + SLOT as usize..).unwrap_or_default();
        if used >= HEAD_AFTER as u64
            && rest.is_some_and(|r| r.iter().all(|b| *b == 0))
            && app.starts_with(b"DWARFS\x02")
        {
            return Ok(Image::Dwarfs(end + SLOT));
        }
        // Else it is the only image. What may follow is small: Electron's builder puts a list of about a thousandth of the image after it.
        if (len - end).saturating_sub(used) <= used.max(SLOT) {
            Ok(Image::Squashfs(end))
        } else {
            Err(NoImage::Two(end))
        }
    } else if b.starts_with(b"DWARFS") {
        Ok(Image::Dwarfs(end))
    } else {
        Err(NoImage::Unknown(end))
    }
}

/// The image of an AppImage read as a file of its own: `inner` from `base` on. Every position is checked, so that a position that the image
/// gives cannot wrap around: backhand 0.25 adds its offset to a position read from the superblock without a check (an overflow that the fuzz
/// target `fuzz_squash` found); with this window it reads at offset 0.
pub struct Window<R> {
    inner: R,
    base: u64,
}

impl<R: std::io::Seek> Window<R> {
    /// `inner`, read from `base` on; its position is the start of the image.
    pub fn new(mut inner: R, base: u64) -> std::io::Result<Window<R>> {
        inner.seek(std::io::SeekFrom::Start(base))?;
        Ok(Window { inner, base })
    }
}

impl<R: std::io::Read> std::io::Read for Window<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl<R: std::io::Seek> std::io::Seek for Window<R> {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        let bad = |what: &str| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("a position {what} the image"),
            )
        };
        let pos = match pos {
            std::io::SeekFrom::Start(s) => {
                std::io::SeekFrom::Start(self.base.checked_add(s).ok_or_else(|| bad("past"))?)
            }
            other => other,
        };
        let at = self.inner.seek(pos)?;
        at.checked_sub(self.base).ok_or_else(|| bad("before"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ELF64 header whose section table is `shnum` entries of 64 bytes at `shoff`, then zeros up to `len`.
    fn elf64(shoff: u64, shnum: u16, len: usize) -> Vec<u8> {
        let mut h = vec![0u8; len];
        h[0..4].copy_from_slice(b"\x7fELF");
        h[4] = 2;
        h[5] = 1;
        h[0x28..0x30].copy_from_slice(&shoff.to_le_bytes());
        h[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
        h[0x3c..0x3e].copy_from_slice(&shnum.to_le_bytes());
        h
    }

    fn superblock(block_log: u16) -> Vec<u8> {
        let mut b = vec![0u8; HEAD_AFTER];
        b[0..4].copy_from_slice(b"hsqs");
        b[4..8].copy_from_slice(&10u32.to_le_bytes());
        b[12..16].copy_from_slice(&(1u32 << block_log).to_le_bytes());
        b[22..24].copy_from_slice(&block_log.to_le_bytes());
        b[28..30].copy_from_slice(&4u16.to_le_bytes());
        b[40..48].copy_from_slice(&(2u64 << 20).to_le_bytes());
        b
    }

    #[test]
    fn the_image_is_read_at_the_end_of_the_runtime_only() {
        // The runtime ends at 200 + 3 * 64 = 392; a string that looks like an image earlier in the runtime is not taken.
        let mut f = elf64(200, 3, 392);
        f[100..100 + HEAD_AFTER].copy_from_slice(&superblock(17));
        f.extend_from_slice(&superblock(17));
        assert_eq!(
            image_of(&f, f.len() as u64 + 1000),
            Ok(Image::Squashfs(392))
        );
        // Blocks of 1 MiB (PrismLauncher 10) and of 4 KiB.
        for log in [20, 12] {
            let mut g = elf64(200, 3, 392);
            g.extend_from_slice(&superblock(log));
            assert_eq!(image_of(&g, 10_000), Ok(Image::Squashfs(392)), "{log}");
        }
        // DwarFS (VSCodium 1.143, RPCS3 0.0.44).
        let mut d = elf64(200, 3, 392);
        d.extend_from_slice(b"DWARFS\x02\x05");
        d.resize(392 + HEAD_AFTER, 0);
        assert_eq!(image_of(&d, 10_000), Ok(Image::Dwarfs(392)));
        // Only the earlier string: nothing at the end.
        let mut n = elf64(200, 3, 392);
        n[100..100 + HEAD_AFTER].copy_from_slice(&superblock(17));
        n.resize(392 + HEAD_AFTER, 0);
        assert_eq!(image_of(&n, 10_000), Err(NoImage::Unknown(392)));
    }

    /// The layout of uruntime 0.8: a squashfs of `used` bytes in a slot of 128 KiB, then a DwarFS.
    #[test]
    fn the_image_after_the_slot_of_a_description_is_the_app() {
        const S: usize = SLOT as usize;
        // `dirt`: a byte of the slot that is not zero. `more`: bytes of the file after the ones that were read.
        let file = |used: u64, dirt: Option<usize>, after: &[u8], more: u64| {
            let mut f = elf64(200, 3, 392);
            let mut slot = superblock(17);
            slot[40..48].copy_from_slice(&used.to_le_bytes());
            slot.resize(S, 0);
            slot[HEAD_AFTER..(used as usize).clamp(HEAD_AFTER, S)].fill(7);
            if let Some(d) = dirt {
                slot[d] = 1;
            }
            f.extend_from_slice(&slot);
            f.extend_from_slice(after);
            image_of(&f, f.len() as u64 + more)
        };
        let (dwarfs, large) = (&b"DWARFS\x02\x05"[..], 10 << 20);
        for used in [3745, SLOT] {
            assert_eq!(
                file(used, None, dwarfs, large),
                Ok(Image::Dwarfs(392 + SLOT))
            );
        }
        // Also an app that is smaller than its description, or ends where it was read.
        for used in [100_000, SLOT] {
            assert_eq!(file(used, None, dwarfs, 0), Ok(Image::Dwarfs(392 + SLOT)));
        }
        // Another form is refused: something between the two, no size, another place for the second image, or data that is no image.
        for f in [
            file(3745, Some(5000), dwarfs, large),
            file(3745, Some(S - 1), dwarfs, large),
            file(0, None, dwarfs, large),
            file(SLOT + 1, None, dwarfs, large),
            file(3745, None, b"\0\0\0\0DWARFS\x02\x05", large),
            file(3745, None, b"DWARFS\x03\x00", large),
            file(3745, None, b"", large),
        ] {
            assert_eq!(f, Err(NoImage::Two(392)));
        }
        assert!(NoImage::Two(392).to_string().contains("cannot tell"));
        // One image: alone, with a little after it, or larger than what follows. What looks like a DwarFS in the middle of it is a piece of it.
        for (used, after, more) in [
            (3745, &b""[..], 0),
            (3745, b"a list of blocks", 1000),
            (200 << 20, dwarfs, 200 << 20),
            (u64::MAX, dwarfs, large),
        ] {
            assert_eq!(file(used, None, after, more), Ok(Image::Squashfs(392)));
        }
    }

    #[test]
    fn a_superblock_out_of_the_rules_is_no_image() {
        for (log, block) in [
            (11u16, 1u32 << 11),
            (21, 1 << 21),
            (17, 1 << 16),
            (17, 3 << 15),
        ] {
            let mut b = superblock(17);
            b[12..16].copy_from_slice(&block.to_le_bytes());
            b[22..24].copy_from_slice(&log.to_le_bytes());
            assert!(!squashfs_superblock_ok(&b), "{log} {block}");
        }
        let mut b = superblock(17);
        b[28] = 3;
        assert!(!squashfs_superblock_ok(&b));
        let mut b = superblock(17);
        b[4..8].copy_from_slice(&0u32.to_le_bytes());
        assert!(!squashfs_superblock_ok(&b));
        assert!(!squashfs_superblock_ok(b"hsqs"));
    }

    #[test]
    fn an_end_past_the_head_or_the_file_or_a_file_that_is_not_elf_is_refused() {
        assert_eq!(image_of(b"#!/bin/sh\n", 10), Err(NoImage::NotElf));
        let mut big_endian = elf64(200, 3, 392);
        big_endian[5] = 2;
        assert_eq!(image_of(&big_endian, 10_000), Err(NoImage::NotElf));
        // The section table ends past what was read, past the file, or overflows.
        let f = elf64(200, 3, 400);
        assert_eq!(image_of(&f, 10_000), Err(NoImage::PastHead(392)));
        let mut g = elf64(200, 3, 392);
        g.extend_from_slice(&superblock(17));
        assert_eq!(image_of(&g, 392), Err(NoImage::PastEnd(392)));
        assert_eq!(image_of(&g, 392 + 95), Err(NoImage::PastEnd(392)));
        assert_eq!(
            NoImage::PastEnd(392).to_string(),
            "the AppImage runtime ends at 392, past the end of the file (truncated?)"
        );
        assert_eq!(
            NoImage::PastHead(392).to_string(),
            "the AppImage runtime ends at 392, past the 64 MiB that convert reads: not a usual AppImage runtime"
        );
        let h = elf64(u64::MAX - 10, 3, 392);
        assert_eq!(image_of(&h, u64::MAX), Err(NoImage::NotElf));
        // ELF32: the fields are at other offsets.
        let mut e = vec![0u8; 300];
        e[0..4].copy_from_slice(b"\x7fELF");
        e[4] = 1;
        e[5] = 1;
        e[0x20..0x24].copy_from_slice(&100u32.to_le_bytes());
        e[0x2e..0x30].copy_from_slice(&40u16.to_le_bytes());
        e[0x30..0x32].copy_from_slice(&5u16.to_le_bytes());
        assert_eq!(runtime_end(&e), Some(300));
        e.extend_from_slice(&superblock(17));
        assert_eq!(image_of(&e, 1_000_000), Ok(Image::Squashfs(300)));
    }

    #[test]
    fn the_window_reads_from_its_base_and_refuses_a_position_that_wraps() {
        use std::io::{Read, Seek, SeekFrom};
        let mut w = Window::new(std::io::Cursor::new(b"runtimeIMAGE".to_vec()), 7).unwrap();
        let mut b = [0u8; 5];
        w.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"IMAGE");
        assert_eq!(w.seek(SeekFrom::Start(1)).unwrap(), 1);
        assert!(w.seek(SeekFrom::Start(u64::MAX - 3)).is_err());
        assert!(w.seek(SeekFrom::Current(-5)).is_err());
        assert_eq!(w.seek(SeekFrom::End(0)).unwrap(), 5);
    }
}
