// SPDX-License-Identifier: MIT OR Apache-2.0
//! The build image: a Debian or Ubuntu root file system made without root. The base is the image of the registry at the digest of `panpak.lock`
//! (the manifest digest and every layer digest are checked); the packages come from the dated snapshot of the lock (the main archive and
//! the security archive of that day), so that two builds a year apart use the same packages. The result is kept in the cache, one folder
//! per (digest, snapshot, packages).
use super::{lock::Lock, sandbox};
use anyhow::{bail, ensure, Context, Result};
use panpak_core::safefs::Dir;
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// An image name that the tool knows, and what it takes to make it.
#[derive(Debug)]
pub struct Known {
    pub name: &'static str,
    /// The repository on Docker Hub.
    pub repo: &'static str,
    /// The suite of the archive.
    pub suite: &'static str,
    /// Where its dated packages come from.
    pub archive: Archive,
    /// A package gets the glibc of this image, and its programs start through it, which only the isolated view gives (PANPAK-FORMAT.md §7.4, §7.7). Without it the programs use
    /// the glibc of the computer, so they also run outside the view.
    pub own_glibc: bool,
    /// What a new lock gets today.
    pub manifest_digest: &'static str,
    pub snapshot: &'static str,
    /// The SHA-256 of the signed list (`InRelease`) of each source of that day, in the order of `Archive::sources`. A new date needs them anew,
    /// each compared with a second source: the archive of Debian is on plain http.
    pub signed: &'static [&'static str],
    /// Patches to source packages of the image, applied by rebuilding those packages once per image (see `patched_debs`).
    pub patches: &'static [Patch],
}

/// The dated archive of a distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Archive {
    Debian,
    Ubuntu,
}

impl Archive {
    /// What follows `deb ` in the package sources, one line for each: the archive with its updates of that day.
    fn sources(self, snapshot: &str, suite: &str) -> Vec<String> {
        match self {
            Archive::Debian => vec![
                format!("http://snapshot.debian.org/archive/debian/{snapshot}/ {suite} main"),
                format!("http://snapshot.debian.org/archive/debian-security/{snapshot}/ {suite}-security main"),
            ],
            Archive::Ubuntu => ["", "-updates", "-security"]
                .iter()
                .map(|s| format!("https://snapshot.ubuntu.com/ubuntu/{snapshot}/ {suite}{s} main universe"))
                .collect(),
        }
    }
}

/// A patch to a source package.
#[derive(Debug)]
pub struct Patch {
    pub package: &'static str,
    pub name: &'static str,
    pub text: &'static str,
}

impl Patch {
    /// How the lock names it: the package, the file name and the hash of the text.
    pub fn entry(&self) -> String {
        format!(
            "{} {} sha256:{}",
            self.package,
            self.name,
            hex(&Sha256::digest(self.text.as_bytes()))
        )
    }
}

pub const KNOWN: &[Known] = &[
    Known {
        name: "debian-13",
        repo: "library/debian",
        suite: "trixie",
        archive: Archive::Debian,
        own_glibc: true,
        // debian:trixie-slim for linux/amd64, 2026-11-05.
        manifest_digest: "sha256:7378260c0a098d27ac206225db5e7d92b8c7c84ea7afccc86eeb513756bbd392",
        snapshot: "20261107T000000Z",
        signed: &[
            "0584fba32e13e0ab8285fb16c27adea1ec03a73669c18702821094fd6ca86675",
            "478e896e696eab873d40f0a31937edeec37192f2a35a26f97a04744805fd1521",
        ],
        // GTK 4.18 crashes at the start on a compositor that offers zwp_linux_dmabuf_v1 version 6 (KWin 6.8): defect 54, docs/PRIVATE-BUS.md.
        patches: &[Patch {
            package: "gtk4",
            name: "gtk4-dmabuf-v5.patch",
            text: include_str!("../../data/patches/gtk4-dmabuf-v5.patch"),
        }],
    },
    Known {
        name: "debian-14",
        repo: "library/debian",
        suite: "forky",
        archive: Archive::Debian,
        own_glibc: true,
        // debian:forky-slim for linux/amd64, 2026-11-20 (debian:forky-slim is the testing suite of Debian: this image is for apps that need what trixie does not have yet,
        // GTK 4.19.4 or later and libadwaita 1.8 or later: GNOME Text Editor 51; the snapshot has GTK 4.24.1, libadwaita 1.10, glibc 2.43 and Qt 6.11).
        manifest_digest: "sha256:27b88700aef98dd3dd0b32538f8e5d662a88237ec8fbf969254c8d3c93dfdab1",
        snapshot: "20261119T000000Z",
        signed: &[
            "68bd1ea8cbafba0925718e1a1c204fb054662874ee0ab2cd85d671515616b5b1",
            "fad1a601ee0347b9b576d93804931bc7c7395366244c7a802077222e3ad42459",
        ],
        // No patch: the one of debian-13 is for GTK 4.18.6 (defect 54). Whether GTK 4.24 still needs something for a compositor with zwp_linux_dmabuf_v1 version 6 is not tested.
        patches: &[],
    },
    Known {
        name: "ubuntu-24.04",
        repo: "library/ubuntu",
        suite: "noble",
        archive: Archive::Ubuntu,
        own_glibc: false,
        // ubuntu:24.04 for linux/amd64, 2026-12-14 (glibc 2.39, GTK 4.14, Qt 6.4): for apps that can run outside the view, as a terminal.
        manifest_digest: "sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a",
        snapshot: "20261220T000000Z",
        signed: &[
            "cdb2f31d809f589719a53c6ad15f255b27569c4059542ada282aaa21b8e164b0",
            "fb74d71086d44004e674c679a1a5f14689fd30691e72180e531421e2ba4a7384",
            "2c3ed39ade6742a68a7c7d470bf100fe073a58d27fdaee0decd5d9b978a42701",
        ],
        // GTK 4.14 has no code for version 6 of zwp_linux_dmabuf_v1 to patch (defect 54): not tested.
        patches: &[],
    },
];

/// The tools every build image has (the compilers and the things a source package asks for first).
/// The seven libraries of libglvnd are among them: a package that asks for one carries all seven (PANPAK-FORMAT.md §7, addition 1b), and without
/// `libgles1` and `libgles2` an image of Debian 13 has neither `libGLESv1_CM` nor `libGLESv2`.
pub const BASE_PACKAGES: &[&str] = &[
    "ca-certificates",
    "curl",
    "git",
    "build-essential",
    "pkg-config",
    "xz-utils",
    "python3",
    "gettext",
    "desktop-file-utils",
    "file",
    "binutils",
    "librsvg2-bin",
    "libglib2.0-dev-bin",
    "gtk-update-icon-cache",
    "libglvnd0",
    "libgl1",
    "libglx0",
    "libopengl0",
    "libegl1",
    "libgles1",
    "libgles2",
];

/// The tools of an image: with those of every image, `patchelf` where the files say by themselves where their libraries are (`collect::run_paths`).
fn base_packages(name: &str) -> impl Iterator<Item = &'static str> {
    let own_glibc = known(name).map_or(true, |k| k.own_glibc);
    BASE_PACKAGES
        .iter()
        .copied()
        .chain((!own_glibc).then_some("patchelf"))
}

pub fn known(name: &str) -> Result<&'static Known> {
    KNOWN.iter().find(|k| k.name == name).with_context(|| {
        format!(
            "unknown build image {name:?}; this panpak knows: {}",
            KNOWN.iter().map(|k| k.name).collect::<Vec<_>>().join(", ")
        )
    })
}

fn http() -> ureq::Agent {
    // The addresses of a host are tried the way Happy Eyeballs does it (see `happy`): an unreachable IPv6 address does not stall a download.
    crate::happy::agent(900)
}

/// Download `url` into `dest`, checking the SHA-256 on the way. `headers` are added to the request.
pub fn download(
    url: &str,
    headers: &[(&str, String)],
    sha256: Option<&str>,
    dest: &Path,
    max: u64,
) -> Result<String> {
    let mut req = http().get(url);
    for (k, v) in headers {
        req = req.header(*k, v);
    }
    let resp = req
        .call()
        .map_err(|e| anyhow::anyhow!("GET {url} failed ({e}): check the connection, then retry"))?;
    let mut body = resp.into_body().into_reader().take(max + 1);
    let tmp = dest.with_extension("part");
    let mut f = std::fs::File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
    let mut h = Sha256::new();
    let (mut buf, mut n) = (vec![0u8; 1 << 16], 0u64);
    loop {
        let k = body.read(&mut buf).context("read the download")?;
        if k == 0 {
            break;
        }
        h.update(&buf[..k]);
        f.write_all(&buf[..k])?;
        n += k as u64;
    }
    drop(f);
    let got = hex(&h.finalize());
    ensure!(n <= max, "{url} is larger than {max} bytes: refused");
    if let Some(want) = sha256 {
        if got != want {
            let _ = std::fs::remove_file(&tmp);
            bail!("{url}: SHA-256 is {got}, the recipe or the lock says {want}: refused");
        }
    }
    std::fs::rename(&tmp, dest)?;
    Ok(got)
}

/// The string values of a key in a JSON text (`"key":"value"`), in order. The files read this way are small, and their bytes are checked
/// against a digest before they are read (the manifest) or come from the registry over HTTPS with a token for one repository.
fn json_strings(text: &str, key: &str) -> Vec<String> {
    let pat = format!("\"{key}\"");
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(&pat) {
        rest = &rest[i + pat.len()..];
        let t = rest.trim_start();
        if let Some(t) = t.strip_prefix(':') {
            if let Some(t) = t.trim_start().strip_prefix('"') {
                if let Some(end) = t.find('"') {
                    out.push(t[..end].to_string());
                    rest = &t[end..];
                }
            }
        }
    }
    out
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Unpack the base image into `root`: manifest and layers checked against their digests. Device nodes are skipped (the sandbox has its own
/// `/dev`), owners are not set (one user id), and every folder stays writable by us.
fn pull_base(lock: &Lock, k: &Known, root: &Path, scratch: &Path) -> Result<()> {
    let repo = k.repo;
    let mut tok = Vec::new();
    http()
        .get(&format!(
            "https://auth.docker.io/token?service=registry.docker.io&scope=repository:{repo}:pull"
        ))
        .call()
        .map_err(|e| anyhow::anyhow!("registry token: {e}"))?
        .into_body()
        .into_reader()
        .take(1 << 20)
        .read_to_end(&mut tok)?;
    let token = json_strings(&String::from_utf8_lossy(&tok), "token")
        .into_iter()
        .next()
        .context("registry token")?;
    let auth = format!("Bearer {token}");
    let mpath = scratch.join("manifest.json");
    let digest = &lock.image.manifest_digest;
    let want = digest.strip_prefix("sha256:").unwrap();
    download(&format!("https://registry-1.docker.io/v2/{repo}/manifests/{digest}"), &[("Authorization", auth.clone()), ("Accept", "application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json".into())], Some(want), &mpath, 1 << 20)?;
    // The manifest bytes are checked against the digest above; the layers are the digests after `"layers"`.
    let text = String::from_utf8(std::fs::read(&mpath)?).context("image manifest")?;
    let from = text
        .find("\"layers\"")
        .context("the image manifest has no layers")?;
    let layers = json_strings(&text[from..], "digest");
    ensure!(
        !layers.is_empty() && layers.len() <= 16,
        "unexpected number of layers: {}",
        layers.len()
    );
    std::fs::create_dir_all(root)?;
    for d in &layers {
        ensure!(
            d.len() == 71
                && d.starts_with("sha256:")
                && d[7..].bytes().all(|b| b.is_ascii_hexdigit()),
            "layer digest {d:?} is not sha256:<hex>"
        );
        let lp = scratch.join("layer.tar.gz");
        download(
            &format!("https://registry-1.docker.io/v2/{repo}/blobs/{d}"),
            &[("Authorization", auth.clone())],
            d.strip_prefix("sha256:"),
            &lp,
            1 << 30,
        )?;
        unpack_layer(&lp, root)?;
        let _ = std::fs::remove_file(&lp);
    }
    Ok(())
}

/// Unpack a gzip tar layer: regular files, folders, links; nothing else.
fn unpack_layer(layer: &Path, root: &Path) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let f = std::fs::File::open(layer)?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(f));
    ar.set_preserve_permissions(true);
    ar.set_preserve_ownerships(false);
    ar.set_unpack_xattrs(false);
    for e in ar.entries()? {
        let mut e = e?;
        let t = e.header().entry_type();
        if !(t.is_file() || t.is_dir() || t.is_symlink() || t.is_hard_link()) {
            continue; // device nodes, fifos
        }
        let path = e.path()?.into_owned();
        ensure!(
            !path.is_absolute()
                && !path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir)),
            "a layer entry leaves the image: {}",
            path.display()
        );
        // `unpack_in` refuses what would land outside `root`, links included.
        e.unpack_in(root)
            .with_context(|| format!("unpack {}", path.display()))?;
    }
    make_owner_writable(root);
    Ok(())
}

/// Folders and files of the image that the owner could not write (the owner is us): make them so, so that `apt` can replace them.
fn make_owner_writable(root: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(m) = e.path().symlink_metadata() else {
                continue;
            };
            if m.is_dir() {
                let mode = m.permissions().mode();
                if mode & 0o700 != 0o700 {
                    let _ = std::fs::set_permissions(
                        e.path(),
                        std::fs::Permissions::from_mode(mode | 0o700),
                    );
                }
                stack.push(e.path());
            } else if m.is_file() && m.permissions().mode() & 0o200 == 0 {
                let _ = std::fs::set_permissions(
                    e.path(),
                    std::fs::Permissions::from_mode(m.permissions().mode() | 0o200),
                );
            }
        }
    }
}

/// The key of an image in the cache: the lock and the packages (the base tools and the recipe's).
pub fn image_key(lock: &Lock, packages: &[String]) -> String {
    let mut p: Vec<&str> = base_packages(&lock.image.name).collect();
    p.extend(packages.iter().map(String::as_str));
    p.sort();
    p.dedup();
    let mut h = Sha256::new();
    h.update(format!(
        "panpak-image-v2\n{}\n{}\n{}\n{}\n",
        lock.image.name,
        lock.image.manifest_digest,
        lock.image.snapshot,
        p.join(" ")
    ));
    // Only an image with patches has this line, so that the key of an image without them does not change.
    if !lock.image.patches.is_empty() {
        h.update(format!("patches {}\n", lock.image.patches.join(";")));
    }
    hex(&h.finalize())[..20].to_string()
}

/// The root file system for a recipe, made if it is not in the cache yet. Returns its folder.
/// What `ensure` made and how long the patched packages took (zero when the image was in the cache, or the lock has no patch).
pub struct Ensured {
    pub root: PathBuf,
    pub kept: bool,
    pub patch: std::time::Duration,
    pub patch_kept: bool,
}

pub fn ensure(cache: &Path, lock: &Lock, packages: &[String]) -> Result<Ensured> {
    let k = known(&lock.image.name)?;
    let key = image_key(lock, packages);
    let dir = cache.join("images").join(&key);
    let root = dir.join("rootfs");
    if dir.join(".complete").exists() {
        return Ok(Ensured {
            root,
            kept: true,
            patch: std::time::Duration::ZERO,
            patch_kept: true,
        });
    }
    if k.archive == Archive::Ubuntu {
        certificates(CERTIFICATES)?; // Said before any download.
    }
    super::say(&format!(
        "making the build image {} (digest {}…, snapshot {}): the first time takes a few minutes",
        lock.image.name,
        &lock.image.manifest_digest[7..19],
        lock.image.snapshot
    ));
    let _ = chmod_all(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let scratch = dir.join("scratch");
    std::fs::create_dir_all(&scratch)?;
    pull_base(lock, k, &root, &scratch)?;
    let shim = sandbox::shim_in(cache)?;
    // The package sources: the archives of the same day (`write_sources`). They are signed (apt checks them with the keyring of the base image). One archive that does not answer stops the build: a part of the packages would be older than the lock says.
    let etc = root.join("etc/apt");
    let _ = std::fs::remove_dir_all(etc.join("sources.list.d"));
    std::fs::create_dir_all(etc.join("sources.list.d"))?;
    write_sources(&etc, lock, k, false)?;
    std::fs::create_dir_all(etc.join("apt.conf.d"))?;
    std::fs::write(etc.join("apt.conf.d/99panpak"), apt_conf(k))?;
    // The translations of the packages: the base image leaves `/usr/share/locale` out (`path-exclude` in `dpkg.cfg.d`); the build copies the
    // `.mo` files that the programs and libraries of a tree name (collect.rs, `translations_to_tree`). A later file of the folder wins.
    std::fs::create_dir_all(root.join("etc/dpkg/dpkg.cfg.d"))?;
    std::fs::write(
        root.join("etc/dpkg/dpkg.cfg.d/zz-panpak-locale"),
        "path-include /usr/share/locale/*\n",
    )?;
    std::fs::create_dir_all(root.join("opt"))?;
    let mut pk: Vec<String> = base_packages(k.name).map(str::to_string).collect();
    for p in packages {
        if !pk.contains(p) {
            pk.push(p.clone());
        }
    }
    let log = scratch.join("apt.log");
    let apt = Apt {
        root: &root,
        shim: &shim,
        k,
        log: &log,
        patched: None,
    };
    let keeps = std::env::var_os(KEPT)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    match &keeps {
        // A lock of another day: this panpak does not know its lists, so they are not kept.
        Some(dir) if lock.image.snapshot == k.snapshot => {
            // The date is in the name: the lists of another day are never these.
            let name = format!("lists-{}-{}", lock.image.name, lock.image.snapshot);
            update_with_kept(&apt, &dir.join(name), lock)?;
        }
        _ => apt.update()?,
    }
    let mut argv: Vec<&str> = vec!["apt-get", "install", "-y", "-q"];
    argv.extend(pk.iter().map(String::as_str));
    let kept = match &keeps {
        Some(dir) => Some(KeptDebs::bring(dir, &root, &shim, &argv)?),
        None => None,
    };
    // Kept before they are installed: the base images take the packages away as soon as they are. Those that arrived whole are kept also when the download stopped.
    let downloaded = apt.download(&argv, sandbox::STOPPED);
    let kept = kept.map_or(Ok(()), |k| k.keep());
    downloaded?;
    kept?;
    apt.install(&argv)?;
    // Record what is in the image (name and version), so that a build can say which version of an image dependency it found.
    let mut tsv = installed(&root, &shim)?;
    // Patched packages: the ones the image has are replaced by the rebuilt ones (built once for all images of this lock).
    let (mut patch, mut patch_kept) = (std::time::Duration::ZERO, true);
    if !lock.image.patches.is_empty() {
        let t = std::time::Instant::now();
        patch_kept = cache
            .join("patched")
            .join(patched_id(lock))
            .join(".complete")
            .exists();
        let debs = patched_debs(cache, lock, k)?;
        let have: Vec<&str> = tsv.lines().filter_map(|l| l.split('\t').next()).collect();
        let mut names: Vec<String> = Vec::new();
        for e in std::fs::read_dir(&debs)? {
            let f = e?.file_name().to_string_lossy().into_owned();
            if f.ends_with(".deb") && f.split('_').next().is_some_and(|n| have.contains(&n)) {
                names.push(f);
            }
        }
        names.sort();
        if !names.is_empty() {
            super::say(&format!(
                "installing the patched packages: {}",
                names.join(" ")
            ));
            let paths: Vec<String> = names.iter().map(|n| format!("/opt/patched/{n}")).collect();
            let mut argv: Vec<&str> = vec!["apt-get", "install", "-y", "-q", "--allow-downgrades"];
            argv.extend(paths.iter().map(String::as_str));
            Apt {
                patched: Some(&debs),
                ..apt
            }
            .get(&argv)?;
            tsv = installed(&root, &shim)?;
        }
        patch = t.elapsed();
    }
    std::fs::write(dir.join("packages.tsv"), &tsv)?;
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::write(
        dir.join(".complete"),
        format!("{}\n", lock.image.manifest_digest),
    )?;
    Ok(Ensured {
        root,
        kept: false,
        patch,
        patch_kept,
    })
}

/// A folder where the packages of the images are kept for the next image that is made from nothing, by their SHA-256 (the CI, docs/CI.md). apt takes a package that is in its own folder
/// already when it has the right size, and does not look at what is in it, so every one is checked here against the lists of the archive, which apt verified by their signature.
const KEPT: &str = "PANPAK_BUILD_DEBS";

/// Writes the lists that apt has just checked as an archive in `/mnt`, without the packages. apt reads its own compression.
const KEEP_LISTS: &str = r#"set -e
cd /var/lib/apt/lists
for f in *_dists_*; do
  to=/mnt/dists/$(printf %s "${f#*_dists_}" | tr _ /)
  mkdir -p "${to%/*}"
  case $f in
    *_InRelease) cp "$f" "$to" ;;
    *) /usr/lib/apt/apt-helper cat-file "$f" > "$(printf %s "$to" | sed 's/\.[a-z0-9]*$//')" ;;
  esac
done"#;

/// The names that apt gives to the lists of an address and a suite begin with this.
fn list_prefix(address: &str, suite: &str) -> String {
    let at = address.split_once("://").map_or(address, |a| a.1);
    format!(
        "{}_dists_{suite}_",
        at.trim_end_matches('/').replace('/', "_")
    )
}

/// Whether the signed lists that apt took, whose names begin with `prefixes`, are the ones of the day. apt checks who signed them, and does not stop for another day or suite.
fn of_the_day(lists: &Path, prefixes: &[String], k: &Known) -> Result<()> {
    ensure!(
        prefixes.len() == k.signed.len(),
        "a source without its hash"
    );
    for (prefix, want) in prefixes.iter().zip(k.signed) {
        let file = lists.join(format!("{prefix}InRelease"));
        let is = hex(&Sha256::digest(
            std::fs::read(&file).with_context(|| file.display().to_string())?,
        ));
        ensure!(
            is == *want,
            "{prefix}InRelease is not the one of {}: sha256 {is}",
            k.snapshot
        );
    }
    Ok(())
}

/// `apt-get update` for the day of `apt.k`, with the lists in the folder `at` when they are there: apt gets them as an archive on the disk, without the network, and checks everything as it does
/// with one that it downloads, the signature with the keyring of the base image and the hash of each list in what is signed. Any trouble is an error: a list that was changed is never downloaded
/// again in silence. The archive of a date does not change, so neither do they. Without the folder it downloads them, and makes it.
fn update_with_kept(apt: &Apt, at: &Path, lock: &Lock) -> Result<()> {
    let etc = apt.root.join("etc/apt");
    let lists = apt.root.join("var/lib/apt/lists");
    let sources = apt.k.archive.sources(&lock.image.snapshot, apt.k.suite);
    // (`<address> <suite> <components>`)
    let mut parts = Vec::new();
    for s in &sources {
        let (address, rest) = s.split_once(' ').context("a source without a suite")?;
        parts.push((address, rest.split(' ').next().unwrap_or(""), rest));
    }
    let real: Vec<String> = parts.iter().map(|p| list_prefix(p.0, p.1)).collect();
    if !at.is_dir() {
        apt.update()?;
        of_the_day(&lists, &real, apt.k)
            .context("if the date in image.rs was changed, `signed` has to change too")?;
        let mut part = at.as_os_str().to_owned();
        part.push(format!(".{}.part", std::process::id()));
        let part = PathBuf::from(part);
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part)?;
        let mut run = sandbox::Run::new(apt.root, apt.shim, &["sh", "-c", KEEP_LISTS])
            .bind(&part, "/mnt", true);
        run.net = false;
        if let Err(e) = run.run_logged(apt.log, "keeping the lists of the archive") {
            let _ = std::fs::remove_dir_all(&part);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&part, at) {
            let _ = std::fs::remove_dir_all(&part);
            // Another build kept them meanwhile.
            ensure!(at.is_dir(), "make {}: {e}", at.display());
        }
        return Ok(());
    }
    let here = parts.iter().map(|p| format!("deb copy:/mnt/ {}\n", p.2));
    std::fs::write(etc.join("sources.list"), here.collect::<String>())?;
    let argv = [
        "apt-get",
        "update",
        "-q",
        "--error-on=any",
        "-o",
        "Acquire::By-Hash=no",
    ];
    let kept: Vec<String> = parts
        .iter()
        .map(|p| format!("_mnt_dists_{}_", p.1))
        .collect();
    let mut run = sandbox::Run::new(apt.root, apt.shim, &argv).bind(at, "/mnt", false);
    run.net = false;
    run.run_logged(apt.log, "apt-get update with the kept lists")
        .and_then(|()| of_the_day(&lists, &kept, apt.k))
        .with_context(|| {
            format!(
                "the lists of the archive that were kept in {} cannot be used; without that folder they are downloaded again",
                at.display()
            )
        })?;
    // Checked: from here on they are the lists of the real archive, where the packages come from. apt finds them by the name that the address gives.
    write_sources(&etc, lock, apt.k, false)?;
    for e in std::fs::read_dir(&lists)? {
        let f = e?.file_name().to_string_lossy().into_owned();
        for (from, to) in kept.iter().zip(&real) {
            if let Some(rest) = f.strip_prefix(from.as_str()) {
                std::fs::rename(lists.join(&f), lists.join(format!("{to}{rest}")))?;
            }
        }
    }
    super::say("the lists of the archive were kept from before");
    Ok(())
}

struct KeptDebs {
    kept: Dir,
    /// The folder of apt in the image, opened one folder after the other: a link in the image leads nowhere.
    archives: Dir,
    list: Vec<Deb>,
}

/// A package that apt needs: its file name, its size and its SHA-256 in the lists of the archive.
#[derive(Debug, PartialEq)]
struct Deb {
    name: String,
    size: u64,
    sha: String,
}

impl KeptDebs {
    /// Puts the packages that `install` (a command line of apt-get) needs, and that are kept, in the folder of apt.
    fn bring(dir: &Path, root: &Path, shim: &Path, install: &[&str]) -> Result<Self> {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        let hash = ["--print-uris", "-o", "Acquire::ForceHash=SHA256"];
        let mut ask = sandbox::Run::new(root, shim, &[install, &hash].concat());
        ask.net = false;
        let out = ask.output()?;
        ensure!(
            out.status.success(),
            "apt-get --print-uris failed in the image: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let kept = Self {
            kept: Dir::open_path(dir)?,
            archives: archives_of(root)?,
            list: needed(&String::from_utf8_lossy(&out.stdout))?,
        };
        let n = kept.copy_in()?;
        super::say(&format!(
            "{n} of {} packages were kept from before",
            kept.list.len()
        ));
        Ok(kept)
    }

    fn copy_in(&self) -> Result<usize> {
        let mut n = 0;
        for deb in &self.list {
            let of_kept = format!("{}.deb", deb.sha);
            if self.kept.lstat(OsStr::new(&of_kept))?.is_none() {
                continue;
            }
            if copy_checked(deb, &self.kept, &of_kept, &self.archives, &deb.name)? {
                n += 1;
            } else {
                super::say(&format!(
                    "a kept package is not what the archive lists, and is downloaded again: {}",
                    deb.name
                ));
            }
        }
        Ok(n)
    }

    /// Keeps the packages of this image. One that is there already is replaced, so a wrong one does not stay.
    fn keep(&self) -> Result<()> {
        for deb in &self.list {
            let of_kept = format!("{}.deb", deb.sha);
            let part = format!("{}.part", deb.sha);
            if copy_checked(deb, &self.archives, &deb.name, &self.kept, &part)? {
                self.kept
                    .rename_over(OsStr::new(&part), &self.kept, OsStr::new(&of_kept))?;
            }
        }
        Ok(())
    }
}

/// The folder of apt in the image, made when the base image does not have it (Debian 14).
fn archives_of(root: &Path) -> Result<Dir> {
    let mut dir = Dir::open_path(root)?;
    for d in ["var", "cache", "apt", "archives"] {
        let d = OsStr::new(d);
        dir = match dir.open_dir_opt(d) {
            Ok(Some(next)) => next,
            Ok(None) => dir.create_dir(d)?,
            Err(e) => return Err(e).context("var/cache/apt/archives of the image is not a folder"),
        };
    }
    Ok(dir)
}

/// Copies the file `name` of `from` to `new_name` in `to`, when it is the package `deb`: a regular file, with that size and that hash. What was written is what is hashed.
fn copy_checked(deb: &Deb, from: &Dir, name: &str, to: &Dir, new_name: &str) -> Result<bool> {
    let Ok(file) = from.open_file(OsStr::new(name)) else {
        return Ok(false);
    };
    if file.metadata()?.len() != deb.size {
        return Ok(false);
    }
    let new_name = OsStr::new(new_name);
    if to.lstat(new_name)?.is_some() {
        to.unlink(new_name)?;
    }
    let mut out = to.create_new_file(new_name, 0o644)?;
    let (mut h, mut file) = (Sha256::new(), file.take(deb.size));
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    let same = hex(&h.finalize()) == deb.sha;
    if !same {
        to.unlink(new_name)?;
    }
    Ok(same)
}

/// What `apt-get --print-uris` lists: `'<address>' <file name> <size> SHA256:<hash>`, one package on each line, among other lines.
fn needed(text: &str) -> Result<Vec<Deb>> {
    let mut list = Vec::new();
    for l in text.lines().filter(|l| l.starts_with('\'')) {
        let words: Vec<&str> = l.split(' ').collect();
        let deb = match words[..] {
            [_, name, size, hash] => (hash.strip_prefix("SHA256:"))
                .zip(size.parse().ok())
                .map(|(sha, size)| (name, size, sha)),
            _ => None,
        };
        let good = deb.filter(|(name, _, sha)| {
            name.ends_with(".deb")
                && !name.contains('/')
                && sha.len() == 64
                && sha.bytes().all(|b| b.is_ascii_hexdigit())
        });
        let (name, size, sha) = good.with_context(|| {
            format!("apt-get --print-uris names no package with its size and its SHA-256: {l}")
        })?;
        list.push(Deb {
            name: name.to_string(),
            size,
            sha: sha.to_ascii_lowercase(),
        });
    }
    Ok(list)
}

/// `name<TAB>version` for every installed package of the image.
fn installed(root: &Path, shim: &Path) -> Result<String> {
    let mut dpkg = sandbox::Run::new(
        root,
        shim,
        &["dpkg-query", "-W", "-f", "${Package}\\t${Version}\\n"],
    );
    dpkg.net = false;
    let out = dpkg.output()?;
    ensure!(out.status.success(), "dpkg-query failed in the image");
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Where distributions keep the certificates of the system: Debian, Ubuntu and Arch; Fedora; openSUSE.
const CERTIFICATES: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/ssl/ca-bundle.pem",
];

fn certificates(files: &[&'static str]) -> Result<&'static Path> {
    let full = |f: &&&str| std::fs::metadata(f).is_ok_and(|m| m.is_file() && m.len() > 0);
    let found = files.iter().find(full).with_context(|| format!("this computer has no certificates to check the server of the packages with (looked for {}): install the package ca-certificates, then retry", files.join(", ")))?;
    Ok(Path::new(*found))
}

/// A command of the image that uses the network. The base image has no certificates: for an archive on https it reads those of this computer.
fn online(mut run: sandbox::Run, k: &Known) -> Result<sandbox::Run> {
    run.net = true;
    if k.archive == Archive::Ubuntu {
        run = run.bind(certificates(CERTIFICATES)?, "/opt/certificates.pem", false);
    }
    Ok(run)
}

/// apt in an image. What it downloads and what it installs are two commands: only while it downloads, nothing that arrives means that it stopped.
struct Apt<'a> {
    root: &'a Path,
    shim: &'a Path,
    k: &'a Known,
    log: &'a Path,
    /// The folder of the rebuilt packages, for the command that installs them: it is `/opt/patched` in the image.
    patched: Option<&'a Path>,
}

impl Apt<'_> {
    fn run(&self, argv: &[&str]) -> Result<sandbox::Run> {
        let run = online(sandbox::Run::new(self.root, self.shim, argv), self.k)?;
        Ok(match self.patched {
            Some(debs) => run.bind(debs, "/opt/patched", false),
            None => run,
        })
    }

    fn update(&self) -> Result<()> {
        self.fetch(
            &["apt-get", "update", "-q", "--error-on=any"],
            sandbox::STOPPED,
        )
    }

    fn get(&self, argv: &[&str]) -> Result<()> {
        self.download(argv, sandbox::STOPPED)?;
        self.install(argv)
    }

    fn download(&self, argv: &[&str], rule: sandbox::Stopped) -> Result<()> {
        self.fetch(&[argv, &["--download-only"]].concat(), rule)
    }

    /// Installs what `download` brought, without the network: what is missing is an error, not a wait that nobody watches. (`--no-download` would refuse the rebuilt packages, local files.)
    fn install(&self, argv: &[&str]) -> Result<()> {
        let mut run = self.run(argv)?;
        run.net = false;
        run.run_logged(self.log, &argv[..2].join(" "))
    }

    fn fetch(&self, argv: &[&str], rule: sandbox::Stopped) -> Result<()> {
        let into = ["var/lib/apt/lists", "var/cache/apt/archives"].map(|d| self.root.join(d));
        self.run(argv)?.download_logged(
            self.log,
            &format!("{} (download)", argv[..2].join(" ")),
            &into,
            rule,
        )
    }
}

/// The settings of apt in the image. The Ubuntu snapshots answer only on https: apt checks the server with the certificates that `online` gives. It checks the signature of the
/// archive too, with the keyring of the base image, which is all that it has on plain http with Debian.
fn apt_conf(k: &Known) -> String {
    let mut t = "APT::Sandbox::User \"root\";\nAcquire::Check-Valid-Until \"false\";\nAPT::Install-Recommends \"false\";\nAcquire::Retries \"3\";\nDPkg::Options { \"--force-unsafe-io\"; };\n".to_string();
    if k.archive == Archive::Ubuntu {
        t += "Acquire::https::CaInfo \"/opt/certificates.pem\";\n";
    }
    t
}

/// The package sources: the archive and its updates of the snapshot's day, and with `with_src` the source packages too.
fn write_sources(etc: &Path, lock: &Lock, k: &Known, with_src: bool) -> Result<()> {
    let from = k.archive.sources(&lock.image.snapshot, k.suite);
    let mut t: String = from.iter().map(|l| format!("deb {l}\n")).collect();
    if with_src {
        t.extend(from.iter().map(|l| format!("deb-src {l}\n")));
    }
    std::fs::write(etc.join("sources.list"), t)?;
    Ok(())
}

/// Seconds since 1970 of a snapshot date `YYYYMMDDTHHMMSSZ` (for SOURCE_DATE_EPOCH).
pub fn snapshot_epoch(snapshot: &str) -> Result<i64> {
    let n = |a: usize, b: usize| -> Result<i64> {
        snapshot
            .get(a..b)
            .and_then(|t| t.parse::<i64>().ok())
            .context("snapshot date")
    };
    let (y, m, d) = (n(0, 4)?, n(4, 6)?, n(6, 8)?);
    let (hh, mm, ss) = (n(9, 11)?, n(11, 13)?, n(13, 15)?);
    // days from civil
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Ok(days * 86400 + hh * 3600 + mm * 60 + ss)
}

/// The name of the folder of the rebuilt packages: the base image, the snapshot and the patches give it.
fn patched_id(lock: &Lock) -> String {
    let mut h = Sha256::new();
    h.update(format!(
        "panpak-patched-v1\n{}\n{}\n{}\n{}\n",
        lock.image.name,
        lock.image.manifest_digest,
        lock.image.snapshot,
        lock.image.patches.join(";")
    ));
    hex(&h.finalize())[..20].to_string()
}

/// The rebuilt packages of the lock's patches, in a folder of the cache. They are built once for an image version (the base image, the snapshot and the
/// patches), not once per recipe: the first image that needs them builds them in a separate image with the build dependencies, and every later image
/// installs the same files. The build is deterministic as far as Debian's packaging is (fixed SOURCE_DATE_EPOCH, PYTHONHASHSEED=0 for the scripts that order a set, fixed changelog date, no tests, no
/// documentation); the hash of each file is written to `SHA256SUMS` next to them.
pub fn patched_debs(cache: &Path, lock: &Lock, k: &Known) -> Result<PathBuf> {
    let dir = cache.join("patched").join(patched_id(lock));
    let debs = dir.join("debs");
    if dir.join(".complete").exists() {
        return Ok(debs);
    }
    super::say("building the patched packages of the image once (the build dependencies and the compilation take a while, about half an hour for GTK)");
    let _ = chmod_all(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let (root, work, out, scratch) = (
        dir.join("builder"),
        dir.join("work"),
        dir.join("out"),
        dir.join("scratch"),
    );
    for d in [&work, &out, &scratch] {
        std::fs::create_dir_all(d)?;
    }
    pull_base(lock, k, &root, &scratch)?;
    let shim = sandbox::shim_in(cache)?;
    let etc = root.join("etc/apt");
    let _ = std::fs::remove_dir_all(etc.join("sources.list.d"));
    std::fs::create_dir_all(etc.join("sources.list.d"))?;
    write_sources(&etc, lock, k, true)?;
    std::fs::create_dir_all(etc.join("apt.conf.d"))?;
    std::fs::write(etc.join("apt.conf.d/99panpak"), apt_conf(k))?;
    let log = scratch.join("build.log");
    let apt = Apt {
        root: &root,
        shim: &shim,
        k,
        log: &log,
        patched: None,
    };
    let in_work = |argv: &[&str]| -> Result<sandbox::Run> {
        let mut r = online(sandbox::Run::new(&root, &shim, argv), k)?
            .bind(&work, "/work", true)
            .bind(&out, "/out", true);
        r.cwd = Some("/work".to_string());
        Ok(r)
    };
    apt.update()?;
    apt.get(&[
        "apt-get",
        "install",
        "-y",
        "-q",
        "ca-certificates",
        "build-essential",
        "dpkg-dev",
        "fakeroot",
        "patch",
    ])?;
    let jobs = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(8);
    let epoch = snapshot_epoch(&lock.image.snapshot)?.to_string();
    for entry in &lock.image.patches {
        let p = k
            .patches
            .iter()
            .find(|p| p.entry() == *entry)
            .with_context(|| {
                format!("panpak.lock names a patch this panpak does not have: {entry}")
            })?;
        std::fs::write(work.join(p.name), p.text)?;
        apt.get(&["apt-get", "build-dep", "-y", "-q", p.package])?;
        // The script below unpacks what is downloaded here.
        in_work(&["apt-get", "source", "-q", "--download-only", p.package])?.download_logged(
            &log,
            "apt-get source",
            std::slice::from_ref(&work),
            sandbox::STOPPED,
        )?;
        let script = format!(
            "set -e\ncd /work\napt-get source -q {pkg}\ncd {pkg}-*/\npatch -p1 < /work/{name}\nV=$(dpkg-parsechangelog -S Version)\n\
             {{ printf '{pkg} (%s+panpak1) {suite}; urgency=medium\\n\\n  * Patch {name}.\\n\\n -- Panpak <noreply@invalid>  %s\\n\\n' \"$V\" \"$(date -u -d @{epoch} -R)\"; cat debian/changelog; }} > /work/changelog.new\n\
             cp /work/changelog.new debian/changelog\n\
             SOURCE_DATE_EPOCH={epoch} PYTHONHASHSEED=0 TZ=UTC LC_ALL=C DEB_BUILD_OPTIONS='nocheck nodoc noautodbgsym parallel={jobs}' dpkg-buildpackage -b -uc -us\n\
             cp /work/*.deb /out/\n",
            pkg = p.package, name = p.name, suite = k.suite, epoch = epoch, jobs = jobs
        );
        std::fs::write(work.join("build.sh"), script)?;
        in_work(&["sh", "/work/build.sh"])?
            .run_logged(&log, &format!("build of {} with {}", p.package, p.name))?;
    }
    std::fs::create_dir_all(&debs)?;
    let mut sums = String::new();
    let mut files: Vec<_> = std::fs::read_dir(&out)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| f.ends_with(".deb"))
        .collect();
    files.sort();
    ensure!(!files.is_empty(), "the patched build produced no package");
    for f in &files {
        std::fs::copy(out.join(f), debs.join(f))?;
        sums.push_str(&format!(
            "{}  {}\n",
            hex(&Sha256::digest(std::fs::read(debs.join(f))?)),
            f
        ));
    }
    std::fs::write(dir.join("SHA256SUMS"), &sums)?;
    super::say(&format!("patched packages built:\n{sums}"));
    // The builder is large and not needed again.
    let _ = chmod_all(&root);
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&work);
    let _ = std::fs::remove_dir_all(&scratch);
    // `out` holds the same files as `debs`: it would double the size of what is kept (and of the CI cache).
    let _ = std::fs::remove_dir_all(&out);
    std::fs::write(
        dir.join(".complete"),
        format!("{}\n", lock.image.patches.join("\n")),
    )?;
    Ok(debs)
}

/// The version of an image package, from the list written when the image was made.
pub fn package_version(root: &Path, package: &str) -> Option<String> {
    let t = std::fs::read_to_string(root.parent()?.join("packages.tsv")).ok()?;
    t.lines().find_map(|l| {
        l.split_once('\t')
            .filter(|(n, _)| *n == package)
            .map(|(_, v)| v.to_string())
    })
}

/// `chmod -R u+rwX`: the cache must be removable.
pub fn chmod_all(dir: &Path) -> Result<()> {
    if dir.exists() {
        let Some(mut chmod) = panpak_core::hostprog::command("chmod") else {
            anyhow::bail!("{}", panpak_core::hostprog::not_found("chmod"));
        };
        let _ = chmod.args(["-R", "u+rwX"]).arg(dir).status();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_package_enters_only_with_the_hash_that_the_archive_lists() {
        let dir = std::env::temp_dir().join(format!("panpak-debs-{}", std::process::id()));
        let (kept, archives) = (dir.join("kept"), dir.join("archives"));
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::create_dir_all(&archives).unwrap();
        let good = vec![7u8; 5000];
        let sha = hex(&Sha256::digest(&good));
        let said = format!("Reading package lists...\n'https://example.org/pool/a_1%3a2_amd64.deb' a_1%3a2_amd64.deb 5000 SHA256:{sha}\n");
        let debs = KeptDebs {
            kept: Dir::open_path(&kept).unwrap(),
            archives: Dir::open_path(&archives).unwrap(),
            list: needed(&said).unwrap(),
        };
        assert_eq!(debs.list.len(), 1);
        let (file, of_apt) = (
            kept.join(format!("{sha}.deb")),
            archives.join("a_1%3a2_amd64.deb"),
        );
        assert_eq!(debs.copy_in().unwrap(), 0, "nothing is kept yet");
        std::fs::write(&of_apt, &good).unwrap();
        debs.keep().unwrap();
        std::fs::remove_file(&of_apt).unwrap();
        assert_eq!(debs.copy_in().unwrap(), 1);
        assert_eq!(std::fs::read(&of_apt).unwrap(), good);
        std::fs::remove_file(&of_apt).unwrap();
        // One byte changed and the same size (apt would take it), a longer file, a link to a good one, a folder: none enters, and the download goes on.
        let mut changed = good.clone();
        changed[2500] ^= 1;
        std::fs::write(dir.join("good"), &good).unwrap();
        type Put<'a> = &'a dyn Fn();
        let wrong: [Put; 4] = [
            &|| std::fs::write(&file, &changed).unwrap(),
            &|| std::fs::write(&file, vec![7u8; 5001]).unwrap(),
            &|| {
                std::fs::remove_file(&file).unwrap();
                std::os::unix::fs::symlink(dir.join("good"), &file).unwrap();
            },
            &|| {
                std::fs::remove_file(&file).unwrap();
                std::fs::create_dir(&file).unwrap();
            },
        ];
        for (k, put) in wrong.iter().enumerate() {
            put();
            assert_eq!(debs.copy_in().unwrap(), 0, "{k}");
            assert!(!of_apt.exists(), "{k}");
        }
        std::fs::remove_dir(&file).unwrap();
        // What was downloaded wrong is not kept. A good one takes the place of a wrong one.
        std::fs::write(&of_apt, &changed).unwrap();
        debs.keep().unwrap();
        assert!(!file.exists());
        std::fs::write(&file, &changed).unwrap();
        std::fs::write(&of_apt, &good).unwrap();
        debs.keep().unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), good);
        // The folder of apt: made when it is not there, and never through a link.
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("var")).unwrap();
        archives_of(&root).unwrap();
        assert!(root.join("var/cache/apt/archives").is_dir());
        archives_of(&root).unwrap();
        std::fs::remove_dir(root.join("var/cache/apt/archives")).unwrap();
        std::os::unix::fs::symlink(&kept, root.join("var/cache/apt/archives")).unwrap();
        assert!(archives_of(&root).is_err());
        for bad in [
            "'u' a.deb 5",
            "'u' a.deb 5 MD5Sum:00",
            "'u' ../a.deb 5 SHA256:00",
        ] {
            assert!(needed(bad).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The apt of a real image against a slow server on https (tests/slow_archive.py), with a window of 6 seconds and 200 kB:
    /// `PANPAK_TEST_ROOTFS=<a copy of the rootfs of an image, that the test may change> cargo test -p panpak -- --ignored apt_and_a_server --nocapture`.
    #[test]
    #[ignore]
    fn apt_and_a_server_that_sends_nearly_nothing() {
        use std::io::BufRead;
        let root = PathBuf::from(std::env::var_os("PANPAK_TEST_ROOTFS").unwrap());
        let dir = std::env::temp_dir().join(format!("panpak-slow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut server = std::process::Command::new("python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../tests/slow_archive.py"
            ))
            .arg(&dir)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut port = String::new();
        std::io::BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut port)
            .unwrap();
        let etc = root.join("etc/apt");
        std::fs::copy(dir.join("ca.pem"), etc.join("test-ca.pem")).unwrap();
        let source = format!(
            "deb [trusted=yes] https://127.0.0.1:{}/ x main\n",
            port.trim()
        );
        std::fs::write(etc.join("sources.list"), source).unwrap();
        let ca = "Acquire::https::CaInfo \"/etc/apt/test-ca.pem\";\n";
        std::fs::write(etc.join("apt.conf.d/zz-test"), ca).unwrap();
        let (shim, log) = (sandbox::shim_in(&dir).unwrap(), dir.join("apt.log"));
        let apt = Apt {
            root: &root,
            shim: &shim,
            k: known("ubuntu-24.04").unwrap(),
            log: &log,
            patched: None,
        };
        let rule = sandbox::Stopped {
            window: std::time::Duration::from_secs(6),
            least: 200_000,
        };
        let big = ["apt-get", "install", "-y", "-q", "panpak-test-big"];
        let archives = root.join("var/cache/apt/archives");
        let whole = |n: &str| {
            let (got, sent) = (archives.join(n), dir.join(n));
            std::fs::read(got).is_ok_and(|b| b == std::fs::read(sent).unwrap())
        };
        let (small_deb, big_deb) = (
            "panpak-test-small_1_amd64.deb",
            "panpak-test-big_1_amd64.deb",
        );
        let programs = || {
            let all = std::fs::read_dir("/proc").unwrap().flatten();
            all.filter_map(|p| std::fs::read(p.path().join("cmdline")).ok())
                .filter(|c| c.windows(15).any(|w| w == b"panpak-test-big"))
                .count()
        };
        apt.update().unwrap();
        for mode in ["silent", "drip"] {
            std::fs::write(dir.join("mode"), mode).unwrap();
            let began = std::time::Instant::now();
            let e = apt.download(&big, rule).unwrap_err().to_string();
            eprintln!(
                "{mode}: ended after {:.1} s\n{e}",
                began.elapsed().as_secs_f32()
            );
            assert!(e.starts_with("The download of the packages stopped"), "{e}");
            // The end of what runs in the image is the work of the kernel, in a moment.
            let ended = std::time::Instant::now();
            while programs() > 0 && ended.elapsed().as_secs() < 5 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert_eq!(programs(), 0, "{mode}");
            assert!(whole(small_deb) && !whole(big_deb), "{mode}");
        }
        // Slow, for longer than two windows, but it goes on. The small one that arrived before is not asked for again.
        std::fs::write(dir.join("mode"), "slow").unwrap();
        std::fs::remove_file(dir.join("asked")).unwrap();
        let began = std::time::Instant::now();
        apt.download(&big, rule).unwrap();
        let took = began.elapsed();
        eprintln!("slow: done after {:.1} s", took.as_secs_f32());
        assert!(took > 2 * rule.window && whole(big_deb));
        let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
        assert!(!asked.contains("-small_"), "{asked}");
        // Everything is there: nothing to download is not a download that stopped; and the installation needs no server.
        apt.download(&big, rule).unwrap();
        server.kill().unwrap();
        server.wait().unwrap();
        apt.install(&big).unwrap();
        // The rebuilt packages are files of a folder: the same two commands, with the server off.
        let again = [
            "apt-get",
            "install",
            "-y",
            "-q",
            "--allow-downgrades",
            "--reinstall",
            "/opt/patched/panpak-test-big_1_amd64.deb",
        ];
        Apt {
            patched: Some(&dir),
            ..apt
        }
        .get(&again)
        .unwrap();
        let said = std::fs::read_to_string(&log).unwrap();
        assert!(said.contains("Unpacking panpak-test-big"), "{said}");
        assert!(installed(&root, &shim)
            .unwrap()
            .contains("panpak-test-big\t1"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Builds the patched GTK for real (network, bubblewrap, half an hour): `cargo test -- --ignored builds_the_patched_packages`, with
    /// XDG_CACHE_HOME pointing at a scratch folder. Prints the hashes of the packages.
    #[test]
    #[ignore]
    fn builds_the_patched_packages() {
        let cache = super::super::cache_dir().unwrap();
        let l = Lock::current_for("debian-13").unwrap();
        let debs = patched_debs(&cache, &l, known("debian-13").unwrap()).unwrap();
        let sums = std::fs::read_to_string(debs.parent().unwrap().join("SHA256SUMS")).unwrap();
        eprintln!("{sums}");
        assert!(sums.contains("libgtk-4-1_"));
    }

    /// apt for real, without the network, in a copy of an image that panpak build made: `PANPAK_TEST_IMAGE=ubuntu-24.04 PANPAK_TEST_ROOTFS=<its rootfs> cargo test -- --ignored kept_lists`.
    /// The CI has two in the floor job.
    #[test]
    #[ignore]
    fn kept_lists_are_checked_again_and_become_the_ones_of_the_archive() {
        let of = PathBuf::from(std::env::var_os("PANPAK_TEST_ROOTFS").expect("PANPAK_TEST_ROOTFS"));
        let name = std::env::var("PANPAK_TEST_IMAGE").expect("PANPAK_TEST_IMAGE");
        let dir = std::env::temp_dir().join(format!("panpak-lists-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.join("rootfs");
        assert!(std::process::Command::new("cp")
            .args(["-a", "--reflink=auto"])
            .args([&of, &root])
            .status()
            .unwrap()
            .success());
        let lock = Lock::current_for(&name).unwrap();
        let (shim, log) = (sandbox::shim_in(&dir).unwrap(), dir.join("apt.log"));
        let k = known(&name).unwrap();
        let apt = |k: &'static Known| Apt {
            root: &root,
            shim: &shim,
            k,
            log: &log,
            patched: None,
        };
        let lists = root.join("var/lib/apt/lists");
        let all = || -> std::collections::BTreeMap<String, Vec<u8>> {
            let of = std::fs::read_dir(&lists).unwrap().flatten();
            of.filter(|e| e.file_name().to_string_lossy().contains("_dists_"))
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        std::fs::read(e.path()).unwrap(),
                    )
                })
                .collect()
        };
        let empty = || {
            for f in all().keys() {
                std::fs::remove_file(lists.join(f)).unwrap();
            }
        };
        let before = all();
        let signed = before.keys().filter(|f| f.ends_with("_InRelease")).count();
        assert!(
            signed == k.signed.len() && before.len() > signed,
            "{:?}",
            before.keys()
        );
        // Kept as `update_with_kept` does after a download. (The builds of the CI go that way.)
        let kept = dir.join("kept");
        std::fs::create_dir(&kept).unwrap();
        let mut run =
            sandbox::Run::new(&root, &shim, &["sh", "-c", KEEP_LISTS]).bind(&kept, "/mnt", true);
        run.net = false;
        run.run_logged(&log, "keep").unwrap();
        // A file that nobody asked for stays where it is.
        std::fs::write(kept.join("dists/hostile_dists_x_Packages"), "x").unwrap();
        empty();
        update_with_kept(&apt(k), &kept, &lock).unwrap();
        assert!(all() == before, "they are not the lists of the download");
        // apt names the packages with the addresses of the archive, and still without the network.
        let ask = [
            "apt-get",
            "install",
            "--reinstall",
            "--print-uris",
            "-y",
            "base-files",
        ];
        let mut ask = sandbox::Run::new(&root, &shim, &ask);
        ask.net = false;
        let said = String::from_utf8(ask.output().unwrap().stdout).unwrap();
        let sources = k.archive.sources(k.snapshot, k.suite);
        let address = sources[0].split(' ').next().unwrap();
        assert!(said.contains(&format!("'{address}")), "{said}");

        let refused = |k: &'static Known, what: &str, why: &str| {
            empty();
            let e = format!("{:#}", update_with_kept(&apt(k), &kept, &lock).unwrap_err());
            assert!(
                e.contains("cannot be used") && e.contains(why),
                "{what}: {e}"
            );
            assert!(
                !all().keys().any(|f| f.starts_with("snapshot.")),
                "{what}: a list that was not checked is in its place"
            );
        };
        // One byte of a list, or of what is signed, or one of them that is not there. apt refuses them.
        let suite = |i: usize| {
            kept.join("dists")
                .join(sources[i].split(' ').nth(1).unwrap())
        };
        let packages = suite(0).join("main/binary-amd64/Packages");
        let release = suite(1).join("InRelease");
        for file in [&packages, &release] {
            let whole = std::fs::read(file).unwrap();
            let mut bad = whole.clone();
            let at = bad.len() / 2;
            bad[at] ^= 1;
            std::fs::write(file, bad).unwrap();
            refused(k, "a byte", "apt-get update");
            std::fs::remove_file(file).unwrap();
            refused(k, "gone", "apt-get update");
            std::fs::write(file, whole).unwrap();
        }
        // Good lists that the distribution signed, of another suite or of another day: apt takes them.
        let (one, aside) = (suite(1), dir.join("aside"));
        std::fs::rename(&one, &aside).unwrap();
        assert!(std::process::Command::new("cp")
            .arg("-a")
            .args([&suite(0), &one])
            .status()
            .unwrap()
            .success());
        refused(k, "another suite", "is not the one of");
        std::fs::remove_dir_all(&one).unwrap();
        std::fs::rename(&aside, &one).unwrap();
        static ANOTHER: [&str; 3] = ["0"; 3];
        let day = Box::leak(Box::new(Known {
            signed: &ANOTHER[..k.signed.len()],
            ..*k
        }));
        refused(day, "another day", "is not the one of");
        empty();
        update_with_kept(&apt(k), &kept, &lock).unwrap();
        assert!(all() == before);
        chmod_all(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_source_has_the_hash_of_what_is_signed() {
        for k in KNOWN {
            assert_eq!(
                k.signed.len(),
                k.archive.sources(k.snapshot, k.suite).len(),
                "{}",
                k.name
            );
            let hash = |h: &&str| {
                h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            };
            assert!(k.signed.iter().all(hash), "{}", k.name);
        }
    }

    #[test]
    fn the_sources_are_those_of_the_day() {
        let d = std::env::temp_dir().join(format!("panpak-sources-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let of = |name: &str, src: bool| {
            let l = Lock::current_for(name).unwrap();
            l.check().unwrap();
            write_sources(&d, &l, known(name).unwrap(), src).unwrap();
            std::fs::read_to_string(d.join("sources.list")).unwrap()
        };
        assert_eq!(of("debian-13", true), "deb http://snapshot.debian.org/archive/debian/20261107T000000Z/ trixie main\ndeb http://snapshot.debian.org/archive/debian-security/20261107T000000Z/ trixie-security main\ndeb-src http://snapshot.debian.org/archive/debian/20261107T000000Z/ trixie main\ndeb-src http://snapshot.debian.org/archive/debian-security/20261107T000000Z/ trixie-security main\n");
        assert_eq!(of("ubuntu-24.04", false), "deb https://snapshot.ubuntu.com/ubuntu/20261220T000000Z/ noble main universe\ndeb https://snapshot.ubuntu.com/ubuntu/20261220T000000Z/ noble-updates main universe\ndeb https://snapshot.ubuntu.com/ubuntu/20261220T000000Z/ noble-security main universe\n");
        std::fs::remove_dir_all(&d).unwrap();
        for k in KNOWN {
            let ubuntu = k.archive == Archive::Ubuntu;
            assert_eq!(apt_conf(k).contains("CaInfo"), ubuntu, "{}", k.name);
            assert!(!apt_conf(k).contains("Verify"), "{}", k.name);
        }
        let e = certificates(&["/nonexistent/a", "/dev/null"]).unwrap_err();
        assert!(e.to_string().contains("no certificates"), "{e}");
    }

    #[test]
    fn snapshot_dates_and_patches() {
        assert_eq!(snapshot_epoch("20261107T000000Z").unwrap(), 1794009600);
        assert_eq!(snapshot_epoch("19700101T000001Z").unwrap(), 1);
        assert!(snapshot_epoch("yesterday").is_err());
        // The patch of the image is in the lock a new build writes, and the key of an image with it differs from one without.
        let l = Lock::current_for("debian-13").unwrap();
        assert_eq!(l.image.patches.len(), 1);
        assert!(l.image.patches[0].starts_with("gtk4 gtk4-dmabuf-v5.patch sha256:"));
        let mut bare = l.clone();
        bare.image.patches.clear();
        assert_ne!(image_key(&l, &[]), image_key(&bare, &[]));
        let mut bad = l.clone();
        bad.image.patches = vec!["gtk4 other.patch sha256:0000000000000000000000000000000000000000000000000000000000000000".into()];
        assert!(bad.check().is_err());
    }

    #[test]
    fn known_images_and_keys() {
        assert!(known("debian-13").is_ok());
        assert!(known("debian-14").is_ok());
        assert!(known("arch")
            .unwrap_err()
            .to_string()
            .contains("debian-13, debian-14, ubuntu-24.04"));
        assert_eq!(
            KNOWN.iter().filter(|k| !k.own_glibc).count(),
            1,
            "the one for apps outside the view"
        );
        let l = Lock::current_for("debian-13").unwrap();
        l.check().unwrap();
        let a = image_key(&l, &["libgtk-4-dev".to_string()]);
        // The order of the packages and the base tools do not change the key; a package, the snapshot or the digest do.
        assert_eq!(
            a,
            image_key(&l, &["libgtk-4-dev".to_string(), "git".to_string()])
        );
        assert_ne!(
            a,
            image_key(&l, &["libgtk-4-dev".to_string(), "meson".to_string()])
        );
        let mut l2 = l.clone();
        l2.image.snapshot = "20250101T000000Z".into();
        assert_ne!(a, image_key(&l2, &["libgtk-4-dev".to_string()]));
    }

    /// Needs the network: `cargo test -p panpak registry -- --ignored`.
    #[test]
    #[ignore]
    fn registry_manifest_and_layer_download() {
        let d = std::env::temp_dir().join(format!("panpak-registry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let l = Lock::current_for("debian-13").unwrap();
        let t = std::time::Instant::now();
        pull_base(&l, known("debian-13").unwrap(), &d.join("root"), &d).unwrap();
        eprintln!("pulled in {:?}", t.elapsed());
        assert!(d.join("root/etc/debian_version").is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn json_values_by_key() {
        let t = r#"{"schemaVersion":2,"config":{"digest":"sha256:aa","size":1},"layers":[{"digest": "sha256:bb","size":2},{"digest":"sha256:cc"}]}"#;
        assert_eq!(
            json_strings(&t[t.find("\"layers\"").unwrap()..], "digest"),
            ["sha256:bb", "sha256:cc"]
        );
        assert_eq!(
            json_strings(r#"{"token":"abc.def","expires_in":300}"#, "token"),
            ["abc.def"]
        );
        assert!(json_strings("{}", "token").is_empty());
    }

    #[test]
    fn a_layer_cannot_leave_the_image() {
        let d = std::env::temp_dir().join(format!("panpak-layer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut b = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, "ok/file", &b"x"[..]).unwrap();
        let tgz = {
            let raw = b.into_inner().unwrap();
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            e.write_all(&raw).unwrap();
            e.finish().unwrap()
        };
        std::fs::write(d.join("l.tar.gz"), &tgz).unwrap();
        unpack_layer(&d.join("l.tar.gz"), &d.join("root")).unwrap();
        assert!(d.join("root/ok/file").is_file());
        // An entry with `..` is refused by the check before it is unpacked.
        let mut b = tar::Builder::new(Vec::new());
        let mut h = tar::Header::new_gnu();
        h.set_size(1);
        h.set_mode(0o644);
        h.as_gnu_mut().unwrap().name[..8].copy_from_slice(b"../evil\0");
        h.set_cksum();
        b.append(&h, &b"x"[..]).unwrap();
        let raw = b.into_inner().unwrap();
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(&raw).unwrap();
        std::fs::write(d.join("e.tar.gz"), e.finish().unwrap()).unwrap();
        assert!(unpack_layer(&d.join("e.tar.gz"), &d.join("root2")).is_err());
        assert!(!d.join("evil").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
