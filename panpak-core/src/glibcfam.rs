// SPDX-License-Identifier: MIT OR Apache-2.0
//! Prototype (local branch, not for a pull request): the loader in the farm (designs/glibc-alternative.md §4 F).
//!
//! The build carries the glibc family of its image in `.panpak/glibc/` and the Wayland family in `.panpak/wayland/`, and rewrites the interpreter of
//! every program to `/t/.farm/loader`. At the resolution the farm gets a link `loader` to the loader of the side that wins: the family when the system's
//! glibc is older than the one carried, the system otherwise. The members of a family that wins stand for the system's in the inventory, so the farm
//! links them like any library of the system. Wayland: the side whose `libwayland-client` exports every symbol of the other and at least one more; the
//! system when they are equal. No mount, no cache.
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

/// Where the glibc family is in the tree.
pub const DIR: &str = ".panpak/glibc";
/// Where the Wayland family is in the tree.
pub const WAYLAND_DIR: &str = ".panpak/wayland";
/// The interpreter of the programs of a built package: the link of the farm, through the link of the view to the tree.
pub const FARM_LOADER: &str = "/t/.farm/loader";
/// The name of the loader's link in the farm.
pub const LOADER_LINK: &str = "loader";
/// The loader of the family, and the interpreter that the programs of the image name, by architecture.
#[cfg(target_arch = "x86_64")]
pub const LOADER: &str = "ld-linux-x86-64.so.2";
#[cfg(target_arch = "x86_64")]
pub const SYSTEM_LOADER: &str = "/lib64/ld-linux-x86-64.so.2";
#[cfg(target_arch = "aarch64")]
pub const LOADER: &str = "ld-linux-aarch64.so.1";
#[cfg(target_arch = "aarch64")]
pub const SYSTEM_LOADER: &str = "/lib/ld-linux-aarch64.so.1";
/// The libraries of the glibc family that the build copies when the image has them.
pub const NAMES: &[&str] = &[
    "libc.so.6",
    "libm.so.6",
    "libmvec.so.1",
    "libpthread.so.0",
    "libdl.so.2",
    "librt.so.1",
    "libresolv.so.2",
    "libutil.so.1",
    "libanl.so.1",
    "libBrokenLocale.so.1",
    "libthread_db.so.1",
    "libc_malloc_debug.so.0",
    "libnss_files.so.2",
    "libnss_dns.so.2",
    "libnss_compat.so.2",
    "libnss_hesiod.so.2",
];
/// The Wayland family: one side for all four.
pub const WAYLAND: &[&str] = &[
    "libwayland-client.so.0",
    "libwayland-egl.so.1",
    "libwayland-cursor.so.0",
    "libwayland-server.so.0",
];

/// True for a path of the tree that is part of a carried family.
pub fn in_family(rel: &Path) -> bool {
    rel.starts_with(DIR) || rel.starts_with(WAYLAND_DIR)
}

/// The highest `GLIBC_x.y` that a `libc.so.6` defines (its `.gnu.version_d`), read without running anything.
pub fn defined_version(libc: &Path) -> Option<Vec<u32>> {
    crate::read_elf_info(libc)
        .ok()?
        .syms
        .verdef
        .iter()
        .filter_map(|v| crate::glibc_version_number(v))
        .max()
}

/// The symbols that a library defines (their hashes, with and without the version).
fn exported(lib: &Path) -> Option<HashSet<u64>> {
    Some(
        crate::read_elf_info(lib)
            .ok()?
            .syms
            .defined
            .into_iter()
            .collect(),
    )
}

/// What the start uses: for each carried family that wins, the names it gives. The loader's side is `loader` (a path).
pub struct Choice {
    pub glibc: bool,
    pub wayland: bool,
    /// The loader that the farm's link names: the family's in the tree, or the system's.
    pub loader: PathBuf,
}

/// The rules, from the files: the inventory of the system (name -> path) and the tree.
pub fn choose(tree: &Path, host: &HashMap<String, PathBuf>) -> Choice {
    let fam = tree.join(DIR);
    let glibc = match (
        defined_version(&fam.join("libc.so.6")),
        host.get("libc.so.6"),
    ) {
        (Some(carried), Some(sys)) => defined_version(sys).is_none_or(|s| s < carried),
        (Some(_), None) => true,
        _ => false,
    };
    let way = tree.join(WAYLAND_DIR).join(WAYLAND[0]);
    let wayland = match (
        exported(&way),
        host.get(WAYLAND[0]).and_then(|p| exported(p)),
    ) {
        (Some(pkg), Some(sys)) => pkg.len() > sys.len() && pkg.is_superset(&sys),
        (Some(_), None) => true,
        _ => false,
    };
    let loader = if glibc {
        fam.join(LOADER)
    } else {
        PathBuf::from(SYSTEM_LOADER)
    };
    Choice {
        glibc,
        wayland,
        loader,
    }
}

/// The inventory of the system with the members of the families that win in place of the system's, and the names to add to the farm (every member,
/// asked for or not: a `dlopen` must find the same side).
pub fn apply(tree: &Path, c: &Choice, host: &mut HashMap<String, PathBuf>) -> Vec<String> {
    let mut added = Vec::new();
    for (wins, dir, names) in [(c.glibc, DIR, NAMES), (c.wayland, WAYLAND_DIR, WAYLAND)] {
        if !wins {
            continue;
        }
        for n in names {
            let p = tree.join(dir).join(n);
            if p.is_file() {
                host.insert(n.to_string(), p);
                added.push(n.to_string());
            }
        }
    }
    added
}

/// Did the family win at the last resolution? The target of the farm's `loader` link is in the tree.
pub fn family_won(farm: &Path) -> bool {
    std::fs::read_link(farm.join(LOADER_LINK))
        .is_ok_and(|t| t.is_relative() && t.ends_with(Path::new(DIR).join(LOADER)))
}

/// The gconv folder compiled in a `libc.so.6` (the strings of the file that start with `/usr/` and end with `/gconv`; the first one).
pub fn gconv_dir(libc_bytes: &[u8]) -> Option<String> {
    libc_bytes
        .split(|b| *b == 0)
        .filter_map(|s| std::str::from_utf8(s).ok())
        .find(|s| {
            s.starts_with("/usr/")
                && s.ends_with("/gconv")
                && s.len() < 256
                && !s.contains("/gconv/")
        })
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_without_families_keeps_the_system() {
        let c = choose(Path::new("/nonexistent"), &HashMap::new());
        assert!(!c.glibc && !c.wayland);
        assert_eq!(c.loader, PathBuf::from(SYSTEM_LOADER));
        assert!(in_family(Path::new(
            ".panpak/wayland/libwayland-client.so.0"
        )));
        assert!(!in_family(Path::new("lib/libc.so.6")));
    }

    #[test]
    fn the_gconv_folder_is_read_from_the_strings_of_the_library() {
        let b =
            b"x\0/usr/lib/x86_64-linux-gnu/gconv/gconv-modules\0/usr/lib/x86_64-linux-gnu/gconv\0";
        assert_eq!(
            gconv_dir(b).as_deref(),
            Some("/usr/lib/x86_64-linux-gnu/gconv")
        );
    }
}
