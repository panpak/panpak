// SPDX-License-Identifier: MIT OR Apache-2.0
//! The seccomp filter of the inner stub: a deny list, installed as the last step before the app is executed.
//!
//! Landlock limits what the app can reach in the file system, the network and the other processes. It does not
//! limit system calls that are legal for the user but have a large kernel attack surface (`io_uring`, `bpf`,
//! `userfaultfd`, user namespaces ...). This filter refuses them and lets everything else through. A refused
//! call returns an error number; the process is never killed, so a program that probes for a feature goes on.
//!
//! The program is made here, without a library: a short list of comparisons in classic BPF. The numbers come from
//! `libc::SYS_*`, so one table serves x86_64 and aarch64. The table is data (`RULES`); the generator and the test
//! interpreter below are small enough to read in one sitting.
//!
//! Policy (the reason of each line is in `RULES`):
//! - a call that is not native (the 32-bit ABI, or x32 on x86_64) is refused as a whole with `EPERM`;
//! - `ENOSYS` for calls that have a fallback in every runtime library, so that the library uses it:
//!   `clone3` (glibc and musl go back to `clone` only on `ENOSYS`) and the families that a program may
//!   not have at all (`io_uring`, the new mount API);
//! - `EPERM` for the rest.
use crate::inner_sandbox::Profile;
use crate::{coded, ErrorCode};
use anyhow::Result;

// The classic BPF instruction set, the part that is used here.
const BPF_LD_W_ABS: u16 = 0x20;
const BPF_JEQ_K: u16 = 0x15;
const BPF_JSET_K: u16 = 0x45;
const BPF_RET_K: u16 = 0x06;
const BPF_ALU_AND_K: u16 = 0x54;

const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;
const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
const SECCOMP_RET_KILL_PROCESS: u32 = 0x8000_0000;

/// `struct seccomp_data`: `nr` at 0, `arch` at 4, the arguments (64 bits each) from 16.
const OFF_NR: u32 = 0;
const OFF_ARCH: u32 = 4;
const fn off_arg(i: u32) -> u32 {
    16 + 8 * i
}

#[cfg(target_arch = "x86_64")]
const NATIVE_ARCH: u32 = 0xC000_003E; // AUDIT_ARCH_X86_64
#[cfg(target_arch = "aarch64")]
const NATIVE_ARCH: u32 = 0xC000_00B7; // AUDIT_ARCH_AARCH64
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const NATIVE_ARCH: u32 = 0;

/// `__X32_SYSCALL_BIT`: a call with this bit set uses the x32 table, and arrives with the x86_64 architecture.
#[cfg(target_arch = "x86_64")]
const X32_BIT: u32 = 0x4000_0000;

/// `CLONE_NEW*` for `clone` and `unshare`: mount, cgroup, uts, ipc, user, pid, net (and time for `unshare`).
const NEW_NAMESPACES: u32 =
    0x0002_0000 | 0x0200_0000 | 0x0400_0000 | 0x0800_0000 | 0x1000_0000 | 0x2000_0000 | 0x4000_0000;
const CLONE_NEWTIME: u32 = 0x0000_0080;
/// The type of a socket without the flags `SOCK_NONBLOCK` and `SOCK_CLOEXEC` (`SOCK_TYPE_MASK` of the kernel), and the two types that an app with a
/// network namespace of its own does not get on IPv4 and IPv6: `SOCK_RAW`, and `SOCK_PACKET`, which the kernel turns into a packet socket.
const SOCK_TYPE_MASK: u32 = 0xf;
const SOCK_RAW: u32 = libc::SOCK_RAW as u32;
const SOCK_PACKET: u32 = 10; // `SOCK_PACKET` of the kernel headers (deprecated in libc, still taken by the kernel)
/// The administration options of netfilter that `setsockopt` takes at the level IP (0): iptables 64 and 65, arptables 96 and 97, ebtables 128 and 129
/// (`IPT_SO_SET_REPLACE`, `IPT_SO_SET_ADD_COUNTERS`, `ARPT_SO_SET_*`, `EBT_SO_SET_ENTRIES`, `EBT_SO_SET_COUNTERS` of the kernel headers). Not "every number
/// from 64": at the level IPv6 that would refuse `IPV6_RECVTCLASS` (66), `IPV6_TCLASS` (67) and `IPV6_TRANSPARENT` (75), which programs use.
/// IPVS, the load balancer of netfilter, has its own options at the same level: `IP_VS_SO_SET_*`, from `IP_VS_BASE_CTL` (64 + 1024 + 64 = 1152) to
/// `IP_VS_SO_SET_MAX` (1167) in `linux/ip_vs.h`. A browser uses none of them (owner decision of 2026-12-14: refused with the others, reopened only with a
/// reason).
const NETFILTER_SET_IP: &[u32] = &[
    64, 65, 96, 97, 128, 129, // iptables, arptables, ebtables
    1152, 1153, 1154, 1155, 1156, 1157, 1158, 1159, 1160, 1161, 1162, 1163, 1164, 1165, 1166,
    1167, // IPVS
];
/// The same at the level IPv6 (41): ip6tables 64 and 65.
const NETFILTER_SET_IPV6: &[u32] = &[64, 65];

const TIOCSTI: u32 = 0x5412;
const TIOCLINUX: u32 = 0x541C;

/// The values of `personality(2)` that remain allowed: Linux, Linux 32-bit, and both with UNAME26. Any other
/// value changes how the kernel lays out memory (no randomisation, executable stack by default, page zero).
const PERSONALITY_OK: &[u32] = &[0x0, 0x8, 0x0002_0000, 0x0002_0008, 0xffff_ffff];

/// The socket families that programs use: local sockets, IPv4, IPv6, and netlink, and of netlink only the protocol NETLINK_ROUTE (the list of interfaces and
/// routes that `getifaddrs` reads).
/// Every other family (vsock, alg, bluetooth, packet, key, xdp, nfc, tipc, rds, can ...) is a large kernel surface that no app of the desktop needs.
const SOCKET_FAMILIES_OK: &[u32] = &[
    libc::AF_UNIX as u32,
    libc::AF_INET as u32,
    libc::AF_INET6 as u32,
    libc::AF_NETLINK as u32,
];

const EPERM: u32 = libc::EPERM as u32;
const ENOSYS: u32 = libc::ENOSYS as u32;

/// `open_tree_attr` (Linux 6.15): `open_tree` that also sets the attributes of the copy, as `mount_setattr` does. The number is the same on
/// x86_64 and aarch64 (the shared table of new calls); the `libc` crate does not have it for these two yet.
const SYS_OPEN_TREE_ATTR: i64 = 467;

/// The eight calls of the new mount API: `open_tree`, `move_mount`, `fsopen`, `fsconfig`, `fsmount`, `fspick`, `mount_setattr` and
/// `open_tree_attr` (428 to 433, 442 and 467 on x86_64 and aarch64). One list for the two filters that refuse them: the filter of every app
/// (`RULES`, where each of them returns `ENOSYS`) and the filter of the sandbox helper ([`build_sandbox_helper`]). AppArmor does not mediate
/// these calls, so under a profile with `sys_admin` only a filter closes them (decision 0010).
pub const NEW_MOUNT_API: [i64; 8] = [
    libc::SYS_open_tree,
    libc::SYS_move_mount,
    libc::SYS_fsopen,
    libc::SYS_fsconfig,
    libc::SYS_fsmount,
    libc::SYS_fspick,
    libc::SYS_mount_setattr,
    SYS_OPEN_TREE_ATTR,
];

/// How a call is judged.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Check {
    /// Always refused with this error number.
    Deny(u32),
    /// `ioctl`: refused when the request is one of the terminal injection ones.
    Ioctl,
    /// `personality`: refused unless the value is in `PERSONALITY_OK`.
    Personality,
    /// `clone` and `unshare`: refused when the flags ask for a new namespace (`time` too for `unshare`).
    Namespaces { time: bool },
    /// `socket` and `socketpair`: refused with `EAFNOSUPPORT` unless the family (the first argument) is in `SOCKET_FAMILIES_OK`, and for netlink with
    /// `EPROTONOSUPPORT` unless the protocol (the third argument) is `NETLINK_ROUTE`.
    SocketFamily,
    /// `clone` and `unshare` of an app with its own sandbox: the bits of `mask` taken from the flags must be none, or exactly one of `allowed` (the shapes of
    /// its profile, `inner_sandbox::Profile`).
    Shapes { mask: u32, allowed: &'static [u32] },
    /// `socket` and `socketpair` of an app with a network namespace of its own: no raw IPv4 or IPv6 socket and no `SOCK_PACKET` (EPERM), then `SocketFamily`.
    SocketNoRaw,
    /// `setsockopt` of an app with a network namespace of its own: the administration options of netfilter are refused.
    SetsockoptNetfilter,
}

#[derive(Clone, Copy)]
struct Rule {
    nr: i64,
    name: &'static str,
    check: Check,
    why: &'static str,
}

macro_rules! rule {
    ($sys:ident, $check:expr, $why:expr) => {
        Rule {
            nr: libc::$sys as i64,
            name: stringify!($sys),
            check: $check,
            why: $why,
        }
    };
}

const DENY: Check = Check::Deny(EPERM);
const NOSYS: Check = Check::Deny(ENOSYS);
const EAFNOSUPPORT: u32 = libc::EAFNOSUPPORT as u32;
const EPROTONOSUPPORT: u32 = libc::EPROTONOSUPPORT as u32;

/// The deny list. The reason of each entry is part of the data so that a reader
/// can say why a call is on it.
const RULES: &[Rule] = &[
    // Large attack surface, reachable by any user: the usual starting point of kernel exploits.
    rule!(SYS_io_uring_setup, NOSYS, "io_uring: a large, fast-changing kernel surface that bypasses the other filters of file and network calls"),
    rule!(SYS_io_uring_enter, NOSYS, "io_uring"),
    rule!(SYS_io_uring_register, NOSYS, "io_uring"),
    rule!(SYS_bpf, DENY, "loads programs into the kernel"),
    rule!(SYS_userfaultfd, DENY, "lets an attacker stop the kernel in the middle of a copy; a tool of race exploits"),
    rule!(SYS_perf_event_open, DENY, "a large surface and a source of side-channel data"),
    rule!(SYS_keyctl, DENY, "the kernel key ring is shared by processes of the user, outside the file system"),
    rule!(SYS_add_key, DENY, "kernel key ring"),
    rule!(SYS_request_key, DENY, "kernel key ring"),
    // Other processes.
    rule!(SYS_ptrace, DENY, "reads and writes the memory of other processes of the user"),
    rule!(SYS_process_vm_readv, DENY, "reads the memory of another process"),
    rule!(SYS_process_vm_writev, DENY, "writes the memory of another process"),
    rule!(SYS_pidfd_getfd, DENY, "takes a file descriptor out of another process"),
    rule!(SYS_kcmp, DENY, "compares the descriptors of other processes (an information leak between processes)"),
    // Kernel and machine.
    rule!(SYS_kexec_load, DENY, "replaces the kernel"),
    rule!(SYS_kexec_file_load, DENY, "replaces the kernel"),
    rule!(SYS_init_module, DENY, "loads kernel code"),
    rule!(SYS_finit_module, DENY, "loads kernel code"),
    rule!(SYS_delete_module, DENY, "unloads kernel code"),
    rule!(SYS_syslog, DENY, "reads the kernel log (addresses and hardware data)"),
    rule!(SYS_acct, DENY, "process accounting writes a file as root"),
    rule!(SYS_swapon, DENY, "machine-wide"),
    rule!(SYS_swapoff, DENY, "machine-wide"),
    rule!(SYS_reboot, DENY, "machine-wide"),
    // Mounts: old and new API. The view of the app is fixed before it starts.
    rule!(SYS_mount, DENY, "the view of the app is fixed before it starts"),
    rule!(SYS_umount2, DENY, "mounts"),
    rule!(SYS_pivot_root, DENY, "mounts"),
    rule!(SYS_chroot, DENY, "a way to leave the paths that the view sets"),
    rule!(SYS_fsopen, NOSYS, "new mount API"),
    rule!(SYS_fsconfig, NOSYS, "new mount API"),
    rule!(SYS_fsmount, NOSYS, "new mount API"),
    rule!(SYS_fspick, NOSYS, "new mount API"),
    rule!(SYS_move_mount, NOSYS, "new mount API"),
    rule!(SYS_open_tree, NOSYS, "new mount API (also clones a mount tree)"),
    rule!(SYS_mount_setattr, NOSYS, "new mount API"),
    Rule {
        nr: SYS_OPEN_TREE_ATTR,
        name: "SYS_open_tree_attr",
        check: NOSYS,
        why: "new mount API (open_tree that also sets the attributes of the copy)",
    },
    // Namespaces and file handles.
    rule!(SYS_setns, DENY, "enters the namespaces of another process"),
    rule!(SYS_unshare, Check::Namespaces { time: true }, "a new user namespace gives a program the capabilities of its own that open the rest of the kernel"),
    rule!(SYS_clone, Check::Namespaces { time: false }, "the same, through clone"),
    rule!(SYS_clone3, NOSYS, "its flags are in memory that a filter cannot read; ENOSYS makes the C library use clone, which is filtered"),
    rule!(SYS_open_by_handle_at, DENY, "opens a file by a handle, outside every path rule"),
    // Terminal injection and dangerous process personality.
    rule!(SYS_ioctl, Check::Ioctl, "TIOCSTI and TIOCLINUX put keystrokes into the terminal of the user"),
    rule!(SYS_socket, Check::SocketFamily, "only the families that programs use: local, IPv4, IPv6, netlink; the others are kernel surface that nothing of the desktop needs"),
    rule!(SYS_socketpair, Check::SocketFamily, "the same family list"),
    rule!(SYS_personality, Check::Personality, "READ_IMPLIES_EXEC, no randomisation, page zero: they weaken the memory protections"),
];

/// Calls that exist on x86 only, and old calls that no program of today needs.
#[cfg(target_arch = "x86_64")]
const RULES_ARCH: &[Rule] = &[
    rule!(SYS_iopl, DENY, "direct access to the hardware ports"),
    rule!(SYS_ioperm, DENY, "direct access to the hardware ports"),
    rule!(
        SYS_uselib,
        DENY,
        "obsolete: loads a library by a path, outside the loader"
    ),
    rule!(SYS_ustat, DENY, "obsolete"),
    rule!(SYS_sysfs, DENY, "obsolete"),
    rule!(SYS__sysctl, DENY, "obsolete and removed from the kernel"),
    rule!(SYS_nfsservctl, DENY, "obsolete and removed from the kernel"),
];
#[cfg(not(target_arch = "x86_64"))]
const RULES_ARCH: &[Rule] = &[];

/// Every rule of this architecture.
fn all_rules() -> impl Iterator<Item = &'static Rule> {
    RULES.iter().chain(RULES_ARCH.iter())
}

/// One instruction (`struct sock_filter`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insn {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}

impl Insn {
    /// As `bwrap --seccomp` reads it.
    pub fn bytes(&self) -> [u8; 8] {
        let mut b = [0; 8];
        b[..2].copy_from_slice(&self.code.to_ne_bytes());
        (b[2], b[3]) = (self.jt, self.jf);
        b[4..].copy_from_slice(&self.k.to_ne_bytes());
        b
    }
}

const fn stmt(code: u16, k: u32) -> Insn {
    Insn {
        code,
        jt: 0,
        jf: 0,
        k,
    }
}

const fn jump(code: u16, k: u32, jt: u8, jf: u8) -> Insn {
    Insn { code, jt, jf, k }
}

fn ret_errno(e: u32) -> Insn {
    stmt(BPF_RET_K, SECCOMP_RET_ERRNO | (e & 0xffff))
}

/// The program, as a list of instructions. Layout:
/// 1. a different architecture: refused (this covers the 32-bit ABIs);
/// 2. x32 (x86_64 only): refused;
/// 3. for each rule: `jeq nr -> next rule`, then the rule's own block, which always ends in a `ret`.
///    Since each block returns, no block needs to load the number again.
/// 4. allow.
pub fn build() -> Result<Vec<Insn>> {
    build_with(false)
}

/// The program for an app that may open the uevent socket of netlink (`uevent`: the manifest has a `devices` list) or not.
pub fn build_with(uevent: bool) -> Result<Vec<Insn>> {
    build_options(uevent, true)
}

/// The program for an app, with the two choices: `uevent` (the uevent socket of netlink) and `inet` (sockets of the families IPv4 and IPv6; without it an
/// app that makes one gets `EAFNOSUPPORT`, so no datagram, no name lookup and no connection leaves the process, the loopback included). `inet` is
/// false only for an app in protected mode that has no view of its own with an empty network namespace (see `PANPAK-FORMAT.md` 3.1.10).
pub fn build_options(uevent: bool, inet: bool) -> Result<Vec<Insn>> {
    build_for(uevent, inet, None)
}

/// The program for an app, and with `profile` the shapes of its own sandbox (PANPAK-FORMAT.md §9.10): `clone` and `unshare` pass with the namespace bits of
/// the profile, `chroot` if the profile has it, and an app with network namespaces of its own loses raw sockets, `SOCK_PACKET` and the administration of
/// netfilter. Everything else is the program of `build_options`, which is this one without a profile. Only for an app in the isolated view.
pub fn build_for(uevent: bool, inet: bool, profile: Option<&'static Profile>) -> Result<Vec<Insn>> {
    // The jumps of a block of shapes are one byte long.
    if profile.is_some_and(|p| p.clone.len().max(p.unshare.len()) > 64) {
        return Err(coded(ErrorCode::E3002, "too many shapes in a profile"));
    }
    if NATIVE_ARCH == 0 {
        return Err(coded(
            ErrorCode::E3002,
            "the seccomp filter does not cover this architecture",
        ));
    }
    let mut p = vec![
        stmt(BPF_LD_W_ABS, OFF_ARCH),
        jump(BPF_JEQ_K, NATIVE_ARCH, 1, 0),
        ret_errno(EPERM),
        stmt(BPF_LD_W_ABS, OFF_NR),
    ];
    #[cfg(target_arch = "x86_64")]
    {
        // JSET: the bit is set -> the call is x32. The number stays in A for the rules.
        p.push(jump(BPF_JSET_K, X32_BIT, 0, 1));
        p.push(ret_errno(EPERM));
    }
    let mut rules: Vec<Rule> = Vec::new();
    for r in all_rules() {
        let check = match (profile, r.nr) {
            (Some(p), n) if n == libc::SYS_chroot && p.chroot => continue, // passes: the view and Landlock bound what it can see
            (Some(p), n) if n == libc::SYS_clone => Check::Shapes {
                mask: NEW_NAMESPACES,
                allowed: p.clone,
            },
            (Some(p), n) if n == libc::SYS_unshare => Check::Shapes {
                mask: NEW_NAMESPACES | CLONE_NEWTIME,
                allowed: p.unshare,
            },
            (Some(p), n)
                if p.own_network && (n == libc::SYS_socket || n == libc::SYS_socketpair) =>
            {
                Check::SocketNoRaw
            }
            _ => r.check,
        };
        rules.push(Rule { check, ..*r });
    }
    if profile.is_some_and(|p| p.own_network) {
        rules.push(rule!(
            SYS_setsockopt,
            Check::SetsockoptNetfilter,
            "the administration of netfilter, for an app that owns a network namespace"
        ));
    }
    for r in &rules {
        let nr = u32::try_from(r.nr).map_err(|_| {
            coded(
                ErrorCode::E3002,
                format!("bad system call number for {}", r.name),
            )
        })?;
        let block = block_of(r.check, uevent, inet);
        let skip = u8::try_from(block.len())
            .map_err(|_| coded(ErrorCode::E3002, "seccomp block too long"))?;
        p.push(jump(BPF_JEQ_K, nr, 0, skip));
        p.extend(block);
    }
    p.push(stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
    if p.len() > 4096 {
        return Err(coded(ErrorCode::E3002, "seccomp program too long"));
    }
    Ok(p)
}

/// The instructions that follow `jeq nr` for one rule. Always ends in a `ret`.
fn block_of(c: Check, uevent: bool, inet: bool) -> Vec<Insn> {
    match c {
        Check::Deny(e) => vec![ret_errno(e)],
        Check::Ioctl => vec![
            stmt(BPF_LD_W_ABS, off_arg(1)),
            jump(BPF_JEQ_K, TIOCSTI, 2, 0),
            jump(BPF_JEQ_K, TIOCLINUX, 1, 0),
            stmt(BPF_RET_K, SECCOMP_RET_ALLOW),
            ret_errno(EPERM),
        ],
        Check::Personality => {
            // One compare per allowed value: equal -> allow; at the end, refuse.
            let n = PERSONALITY_OK.len();
            let mut v = vec![stmt(BPF_LD_W_ABS, off_arg(0))];
            for (i, k) in PERSONALITY_OK.iter().enumerate() {
                // jump to the `ret allow` after the last compare
                v.push(jump(BPF_JEQ_K, *k, (n - i) as u8, 0));
            }
            v.push(ret_errno(EPERM));
            v.push(stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
            v
        }
        Check::SocketFamily => {
            // Layout: load the family; one compare for each allowed family (equal -> allow; AF_NETLINK -> look at the protocol); refuse with "family not supported";
            // load the protocol (the third argument); NETLINK_ROUTE (and, with `uevent`, NETLINK_KOBJECT_UEVENT) -> allow; refuse with "protocol not supported"; allow.
            let families: Vec<u32> = SOCKET_FAMILIES_OK
                .iter()
                .copied()
                .filter(|f| inet || (*f != libc::AF_INET as u32 && *f != libc::AF_INET6 as u32))
                .collect();
            let n = families.len();
            let protocols: Vec<u32> = if uevent {
                vec![
                    libc::NETLINK_ROUTE as u32,
                    libc::NETLINK_KOBJECT_UEVENT as u32,
                ]
            } else {
                vec![libc::NETLINK_ROUTE as u32]
            };
            let allow_at = n + 3 + protocols.len() + 1; // index of the final `ret allow` in the block
            let mut v = vec![stmt(BPF_LD_W_ABS, off_arg(0))];
            for (i, k) in families.iter().enumerate() {
                let at = 1 + i;
                let to = if *k == libc::AF_NETLINK as u32 {
                    n + 2
                } else {
                    allow_at
                };
                v.push(jump(BPF_JEQ_K, *k, (to - at - 1) as u8, 0));
            }
            v.push(ret_errno(EAFNOSUPPORT));
            v.push(stmt(BPF_LD_W_ABS, off_arg(2)));
            for (i, k) in protocols.iter().enumerate() {
                let at = n + 3 + i;
                v.push(jump(BPF_JEQ_K, *k, (allow_at - at - 1) as u8, 0));
            }
            v.push(ret_errno(EPROTONOSUPPORT));
            v.push(stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
            v
        }
        Check::Shapes { mask, allowed } => {
            // Load the flags, keep the namespace bits; none or exactly one of the shapes -> allow; anything else -> refuse.
            let n = allowed.len();
            let mut v = vec![
                stmt(BPF_LD_W_ABS, off_arg(0)),
                stmt(BPF_ALU_AND_K, mask),
                jump(BPF_JEQ_K, 0, n as u8 + 1, 0),
            ];
            for (i, k) in allowed.iter().enumerate() {
                v.push(jump(BPF_JEQ_K, *k, (n - i) as u8, 0));
            }
            v.push(ret_errno(EPERM));
            v.push(stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
            v
        }
        Check::SocketNoRaw => {
            // IPv4 or IPv6, and the type without its flags is SOCK_RAW or SOCK_PACKET -> refuse; then the families of every app.
            let mut v = vec![
                stmt(BPF_LD_W_ABS, off_arg(0)),
                jump(BPF_JEQ_K, libc::AF_INET as u32, 1, 0),
                jump(BPF_JEQ_K, libc::AF_INET6 as u32, 0, 5),
                stmt(BPF_LD_W_ABS, off_arg(1)),
                stmt(BPF_ALU_AND_K, SOCK_TYPE_MASK),
                jump(BPF_JEQ_K, SOCK_RAW, 1, 0),
                jump(BPF_JEQ_K, SOCK_PACKET, 0, 1),
                ret_errno(EPERM),
            ];
            v.extend(block_of(Check::SocketFamily, uevent, inet));
            v
        }
        Check::SetsockoptNetfilter => {
            // Level IP (0) -> the options of NETFILTER_SET_IP; level IPv6 (41) -> NETFILTER_SET_IPV6; any other level or option passes.
            let options = |list: &[u32]| -> Vec<Insn> {
                let n = list.len();
                let mut o = vec![stmt(BPF_LD_W_ABS, off_arg(2))];
                for (i, k) in list.iter().enumerate() {
                    o.push(jump(BPF_JEQ_K, *k, (n - i) as u8, 0));
                }
                o.push(stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
                o.push(ret_errno(EPERM));
                o
            };
            let (ip, ip6) = (options(NETFILTER_SET_IP), options(NETFILTER_SET_IPV6));
            let mut v = vec![
                stmt(BPF_LD_W_ABS, off_arg(1)),
                jump(BPF_JEQ_K, libc::IPPROTO_IP as u32, 2, 0),
                jump(
                    BPF_JEQ_K,
                    libc::IPPROTO_IPV6 as u32,
                    (1 + ip.len()) as u8,
                    0,
                ),
                stmt(BPF_RET_K, SECCOMP_RET_ALLOW),
            ];
            v.extend(ip);
            v.extend(ip6);
            v
        }
        Check::Namespaces { time } => {
            let mask = NEW_NAMESPACES | if time { CLONE_NEWTIME } else { 0 };
            vec![
                stmt(BPF_LD_W_ABS, off_arg(0)),
                jump(BPF_JSET_K, mask, 0, 1),
                ret_errno(EPERM),
                stmt(BPF_RET_K, SECCOMP_RET_ALLOW),
            ]
        }
    }
}

/// The list as text, for `panpak doctor`: one line per call, with the error it returns and the reason.
pub fn describe() -> Vec<String> {
    all_rules()
        .map(|r| {
            let how = match r.check {
                Check::Deny(e) if e == ENOSYS => "ENOSYS",
                Check::Deny(_) => "EPERM",
                Check::Ioctl => "EPERM for TIOCSTI, TIOCLINUX",
                Check::Personality => "EPERM unless the value is a plain Linux one",
                Check::Namespaces { .. } => "EPERM when a new namespace is asked",
                Check::SocketFamily => "EAFNOSUPPORT unless the family is local, IPv4, IPv6 or netlink (EPROTONOSUPPORT unless NETLINK_ROUTE)",
                Check::Shapes { .. } | Check::SocketNoRaw | Check::SetsockoptNetfilter => "only for an app with its own sandbox",
            };
            format!("{:<22} {:<10} {}", r.name.trim_start_matches("SYS_"), how, r.why)
        })
        .collect()
}

/// An allow list instead of a deny list, for the helper processes that do one small thing (the receiver): the
/// calls in `allowed` pass, anything else (and any other architecture, and x32) kills the process. A
/// helper that makes a call it should not is not trusted any more, and ends.
pub fn build_allowlist(allowed: &[i64]) -> Result<Vec<Insn>> {
    if NATIVE_ARCH == 0 {
        return Err(coded(
            ErrorCode::E3002,
            "the seccomp filter does not cover this architecture",
        ));
    }
    let kill = stmt(BPF_RET_K, SECCOMP_RET_KILL_PROCESS);
    let mut p = vec![
        stmt(BPF_LD_W_ABS, OFF_ARCH),
        jump(BPF_JEQ_K, NATIVE_ARCH, 1, 0),
        kill,
        stmt(BPF_LD_W_ABS, OFF_NR),
    ];
    #[cfg(target_arch = "x86_64")]
    {
        p.push(jump(BPF_JSET_K, X32_BIT, 0, 1));
        p.push(kill);
    }
    for nr in allowed {
        let nr = u32::try_from(*nr)
            .map_err(|_| coded(ErrorCode::E3002, "bad system call number in the allow list"))?;
        p.push(jump(BPF_JEQ_K, nr, 0, 1));
        p.push(stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
    }
    p.push(kill);
    if p.len() > 4096 {
        return Err(coded(ErrorCode::E3002, "seccomp program too long"));
    }
    Ok(p)
}

/// The filter of the sandbox helper (PANPAK-FORMAT.md §9.10), which stays on bubblewrap and on every process of the view below it, before the
/// filter of the app is added: a call of another architecture is refused with `EPERM`; the calls of [`NEW_MOUNT_API`] return `ENOSYS`, on
/// x86_64 also with the x32 bit; every other call passes. `ENOSYS` and not `EPERM`: bubblewrap 0.13 or later goes back to `mount(2)` only on
/// `ENOSYS`.
pub fn build_sandbox_helper() -> Result<Vec<Insn>> {
    if NATIVE_ARCH == 0 {
        return Err(coded(
            ErrorCode::E3002,
            "the seccomp filter does not cover this architecture",
        ));
    }
    let mut p = vec![
        stmt(BPF_LD_W_ABS, OFF_ARCH),
        jump(BPF_JEQ_K, NATIVE_ARCH, 1, 0),
        ret_errno(EPERM),
        stmt(BPF_LD_W_ABS, OFF_NR),
    ];
    // An x32 call arrives with the x86_64 architecture and the bit set in its number: without the bit it is compared as the native call.
    #[cfg(target_arch = "x86_64")]
    p.push(stmt(BPF_ALU_AND_K, !X32_BIT));
    let n = NEW_MOUNT_API.len();
    for (i, nr) in NEW_MOUNT_API.iter().enumerate() {
        let nr = u32::try_from(*nr)
            .map_err(|_| coded(ErrorCode::E3002, "bad system call number in the mount list"))?;
        // To the `ENOSYS` return: past the compares that follow and the `ret` of allow.
        p.push(jump(BPF_JEQ_K, nr, (n - i) as u8, 0));
    }
    p.push(stmt(BPF_RET_K, SECCOMP_RET_ALLOW));
    p.push(ret_errno(ENOSYS));
    Ok(p)
}

/// Set `no_new_privs` and install the filter of the sandbox helper on this process (see [`build_sandbox_helper`]).
pub fn install_sandbox_helper() -> Result<()> {
    install_program(&build_sandbox_helper()?)
}

/// Install an allow list on this process (see `build_allowlist`).
pub fn install_allowlist(allowed: &[i64]) -> Result<()> {
    install_program(&build_allowlist(allowed)?)
}

/// Install the filter on this process (all its threads). `no_new_privs` is set first: it is what lets a
/// process without privileges install a filter, and it stays for the app and every program it runs.
pub fn install() -> Result<()> {
    install_with(false)
}

/// The same for an app that may open the uevent socket (`devices` names a category).
pub fn install_with(uevent: bool) -> Result<()> {
    install_options(uevent, true)
}

/// The same with the choice of `build_options`.
pub fn install_options(uevent: bool, inet: bool) -> Result<()> {
    install_for(uevent, inet, None)
}

/// The same with the shapes of a profile (`build_for`).
pub fn install_for(uevent: bool, inet: bool, profile: Option<&'static Profile>) -> Result<()> {
    install_program(&build_for(uevent, inet, profile)?)
}

/// Install on this process a filter that answers `errno` to the system call `nr` and allows every other one (tests of what a filter around
/// panpak does to it; run them alone, see `testutil::alone`).
#[cfg(test)]
pub(crate) fn install_errno_for(nr: i64, errno: i32) -> Result<()> {
    let prog = vec![
        stmt(BPF_LD_W_ABS, OFF_NR),
        jump(BPF_JEQ_K, nr as u32, 0, 1),
        ret_errno(errno as u32),
        stmt(BPF_RET_K, SECCOMP_RET_ALLOW),
    ];
    install_program(&prog)
}

pub(crate) fn install_program(prog: &[Insn]) -> Result<()> {
    #[repr(C)]
    struct Fprog {
        len: u16,
        filter: *const Insn,
    }
    let fprog = Fprog {
        len: prog.len() as u16,
        filter: prog.as_ptr(),
    };
    // SAFETY: prctl with integer arguments only.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0, 0, 0) } != 0 {
        return Err(coded(
            ErrorCode::E3002,
            format!("no_new_privs: {}", std::io::Error::last_os_error()),
        ));
    }
    // SAFETY: `fprog` and the array it points to live to the end of the call; the kernel copies the program.
    let r = unsafe {
        libc::syscall(
            libc::SYS_seccomp,
            1, /* SET_MODE_FILTER */
            1, /* FLAG_TSYNC */
            &fprog as *const Fprog,
        )
    };
    if r != 0 {
        let e = std::io::Error::last_os_error();
        return Err(coded(
            ErrorCode::E3002,
            format!("cannot install the seccomp filter: {e}"),
        ));
    }
    Ok(())
}

/// The mode that `/proc/self/status` reports: `(NoNewPrivs, Seccomp)`. For `doctor` and the tests.
pub fn self_status() -> Option<(u32, u32)> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let get = |key: &str| {
        s.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.trim().parse::<u32>().ok())
    };
    Some((get("NoNewPrivs:")?, get("Seccomp:")?))
}

/// Whether the kernel can install a filter at all: a filter that is empty of effect (`getpid` allowed) is
/// installed in a child process and the result is read. For `doctor`.
pub fn kernel_supports() -> bool {
    // SAFETY: plain prctl query; `PR_GET_SECCOMP` returns the mode, or -1/EINVAL if the kernel has no seccomp.
    let mode = unsafe { libc::prctl(libc::PR_GET_SECCOMP) };
    if mode < 0 {
        return false;
    }
    // SAFETY: a query with a null program: EFAULT means the filter mode exists, EINVAL that it does not.
    let r = unsafe { libc::syscall(libc::SYS_seccomp, 1, 0, std::ptr::null::<u8>()) };
    r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EFAULT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A classic BPF interpreter for the instructions used here, to run the program on `seccomp_data`.
    fn run(prog: &[Insn], arch: u32, nr: u32, args: [u64; 6]) -> u32 {
        let load = |off: u32| -> u32 {
            match off {
                0 => nr,
                4 => arch,
                16..=63 if (off - 16).is_multiple_of(8) => args[((off - 16) / 8) as usize] as u32,
                _ => panic!("unexpected load at {off}"),
            }
        };
        let (mut a, mut pc) = (0u32, 0usize);
        for _ in 0..10_000 {
            let i = prog[pc];
            pc += 1;
            match i.code {
                BPF_LD_W_ABS => a = load(i.k),
                BPF_JEQ_K => pc += if a == i.k { i.jt } else { i.jf } as usize,
                BPF_JSET_K => pc += if a & i.k != 0 { i.jt } else { i.jf } as usize,
                BPF_RET_K => return i.k,
                BPF_ALU_AND_K => a &= i.k,
                c => panic!("unexpected instruction {c:#x}"),
            }
        }
        panic!("the program did not end");
    }

    fn judge(nr: i64, args: [u64; 6]) -> u32 {
        run(&build().unwrap(), NATIVE_ARCH, nr as u32, args)
    }

    fn errno(e: u32) -> u32 {
        SECCOMP_RET_ERRNO | e
    }

    /// Every combination of the seven `CLONE_NEW*` bits of `clone` (and `CLONE_NEWTIME` for `unshare`).
    fn every_namespace_set(time: bool) -> Vec<u32> {
        let bits: Vec<u32> = (0..32)
            .map(|i| 1u32 << i)
            .filter(|b| b & (NEW_NAMESPACES | if time { CLONE_NEWTIME } else { 0 }) != 0)
            .collect();
        (0u32..(1 << bits.len()))
            .map(|m| {
                bits.iter()
                    .enumerate()
                    .filter(|(i, _)| m & (1 << i) != 0)
                    .map(|(_, b)| b)
                    .fold(0, |a, b| a | b)
            })
            .collect()
    }

    #[test]
    fn without_a_profile_no_piece_of_a_profile_is_in_the_program() {
        // `build_options` is `build_for` without a profile; what it must not hold is checked here, what it refuses by the tests of every app.
        for (uevent, inet) in [(false, false), (false, true), (true, false), (true, true)] {
            let p = build_for(uevent, inet, None).unwrap();
            assert!(
                p.iter().all(|i| i.code != BPF_ALU_AND_K),
                "no masked compare (shapes, socket types)"
            );
            assert!(
                !p.iter()
                    .any(|i| i.code == BPF_JEQ_K && i.k == libc::SYS_setsockopt as u32),
                "no rule for setsockopt"
            );
            let with = build_for(uevent, inet, Some(&crate::inner_sandbox::CHROMIUM)).unwrap();
            assert!(with.iter().any(|i| i.code == BPF_ALU_AND_K) && with.len() > p.len());
        }
    }

    #[test]
    fn a_profile_opens_its_shapes_and_nothing_more() {
        let plain = build_options(false, true).unwrap();
        let sigchld = 17u64; // the low byte of the flags of clone is the exit signal
        for prof in crate::inner_sandbox::PROFILES {
            let p = build_for(false, true, Some(prof)).unwrap();
            let call = |prog: &[Insn], nr: i64, a: [u64; 3]| {
                run(prog, NATIVE_ARCH, nr as u32, [a[0], a[1], a[2], 0, 0, 0])
            };
            // clone: exactly the shapes of the profile, every other set of namespace bits refused; without the profile, none.
            for f in every_namespace_set(false) {
                let want = if f == 0 || prof.clone.contains(&f) {
                    SECCOMP_RET_ALLOW
                } else {
                    errno(EPERM)
                };
                for extra in [
                    sigchld,
                    sigchld | libc::CLONE_FS as u64,
                    (libc::CLONE_VM | libc::CLONE_THREAD | libc::CLONE_SETTLS) as u64,
                ] {
                    assert_eq!(
                        call(&p, libc::SYS_clone, [f as u64 | extra, 0, 0]),
                        want,
                        "{} clone {f:#x} {extra:#x}",
                        prof.name
                    );
                }
                let today = if f == 0 {
                    SECCOMP_RET_ALLOW
                } else {
                    errno(EPERM)
                };
                assert_eq!(
                    call(&plain, libc::SYS_clone, [f as u64 | sigchld, 0, 0]),
                    today,
                    "clone {f:#x} without a profile"
                );
                // Only the low 32 bits are read, as the kernel does: a high bit does not hide a refused set.
                assert_eq!(
                    call(&p, libc::SYS_clone, [(1u64 << 40) | f as u64, 0, 0]),
                    want,
                    "{} clone {f:#x} with a high bit",
                    prof.name
                );
            }
            // unshare: the same with its own list, CLONE_NEWTIME included in the bits looked at.
            for f in every_namespace_set(true) {
                let want = if f == 0 || prof.unshare.contains(&f) {
                    SECCOMP_RET_ALLOW
                } else {
                    errno(EPERM)
                };
                assert_eq!(
                    call(&p, libc::SYS_unshare, [f as u64, 0, 0]),
                    want,
                    "{} unshare {f:#x}",
                    prof.name
                );
                assert_eq!(
                    call(
                        &p,
                        libc::SYS_unshare,
                        [(f | libc::CLONE_FS as u32) as u64, 0, 0]
                    ),
                    want,
                    "{} unshare {f:#x}|CLONE_FS",
                    prof.name
                );
                let today = if f == 0 {
                    SECCOMP_RET_ALLOW
                } else {
                    errno(EPERM)
                };
                assert_eq!(
                    call(&plain, libc::SYS_unshare, [f as u64, 0, 0]),
                    today,
                    "unshare {f:#x} without a profile"
                );
            }
            // chroot as the profile says; without it, refused.
            let chroot = if prof.chroot {
                SECCOMP_RET_ALLOW
            } else {
                errno(EPERM)
            };
            assert_eq!(call(&p, libc::SYS_chroot, [0; 3]), chroot, "{}", prof.name);
            assert_eq!(call(&plain, libc::SYS_chroot, [0; 3]), errno(EPERM));
            // What stays refused for every profile.
            for nr in [
                libc::SYS_mount,
                libc::SYS_umount2,
                libc::SYS_pivot_root,
                libc::SYS_setns,
                libc::SYS_ptrace,
                libc::SYS_bpf,
                libc::SYS_open_by_handle_at,
            ] {
                assert_eq!(call(&p, nr, [0; 3]), errno(EPERM), "{} {nr}", prof.name);
            }
            for nr in [
                libc::SYS_clone3,
                libc::SYS_fsopen,
                libc::SYS_open_tree,
                libc::SYS_io_uring_setup,
            ] {
                assert_eq!(call(&p, nr, [0; 3]), errno(ENOSYS), "{} {nr}", prof.name);
            }
            if !prof.own_network {
                continue;
            }
            // Sockets: no raw IPv4 or IPv6 socket and no SOCK_PACKET, with or without the flags of the type; everything else as for every app.
            let (cloexec, nonblock) = (libc::SOCK_CLOEXEC as u64, libc::SOCK_NONBLOCK as u64);
            for fam in [libc::AF_INET as u64, libc::AF_INET6 as u64] {
                for ty in [SOCK_RAW as u64, SOCK_PACKET as u64] {
                    for flags in [0, cloexec, cloexec | nonblock] {
                        for nr in [libc::SYS_socket, libc::SYS_socketpair] {
                            assert_eq!(
                                call(&p, nr, [fam, ty | flags, 0]),
                                errno(EPERM),
                                "{} family {fam} type {:#x}",
                                prof.name,
                                ty | flags
                            );
                        }
                    }
                    assert_eq!(
                        call(&plain, libc::SYS_socket, [fam, ty, 0]),
                        SECCOMP_RET_ALLOW,
                        "without a profile the type is not looked at"
                    );
                }
                for ty in [
                    libc::SOCK_STREAM as u64,
                    libc::SOCK_DGRAM as u64,
                    libc::SOCK_SEQPACKET as u64,
                    libc::SOCK_STREAM as u64 | cloexec | nonblock,
                ] {
                    assert_eq!(
                        call(&p, libc::SYS_socket, [fam, ty, 0]),
                        SECCOMP_RET_ALLOW,
                        "{} family {fam} type {ty:#x}",
                        prof.name
                    );
                }
            }
            assert_eq!(
                call(
                    &p,
                    libc::SYS_socket,
                    [libc::AF_UNIX as u64, SOCK_RAW as u64, 0]
                ),
                call(
                    &plain,
                    libc::SYS_socket,
                    [libc::AF_UNIX as u64, SOCK_RAW as u64, 0]
                )
            );
            assert_eq!(
                call(
                    &p,
                    libc::SYS_socket,
                    [
                        libc::AF_NETLINK as u64,
                        SOCK_RAW as u64,
                        libc::NETLINK_ROUTE as u64
                    ]
                ),
                SECCOMP_RET_ALLOW
            );
            assert_eq!(
                call(
                    &p,
                    libc::SYS_socket,
                    [libc::AF_PACKET as u64, SOCK_RAW as u64, 0]
                ),
                errno(EAFNOSUPPORT)
            );
            // setsockopt: the administration options of netfilter at the levels IP and IPv6; the options that programs use pass.
            let opt = |prog: &[Insn], level: i32, name: u64| {
                call(prog, libc::SYS_setsockopt, [0, level as u64, name])
            };
            for name in NETFILTER_SET_IP {
                assert_eq!(
                    opt(&p, libc::IPPROTO_IP, *name as u64),
                    errno(EPERM),
                    "{} IP {name}",
                    prof.name
                );
                assert_eq!(
                    opt(&plain, libc::IPPROTO_IP, *name as u64),
                    SECCOMP_RET_ALLOW,
                    "IP {name} without a profile"
                );
            }
            for name in NETFILTER_SET_IPV6 {
                assert_eq!(
                    opt(&p, libc::IPPROTO_IPV6, *name as u64),
                    errno(EPERM),
                    "{} IPv6 {name}",
                    prof.name
                );
            }
            for name in [1u64, 49, 51, 63, 66, 67, 75, 98, 127, 130, 1151, 1168] {
                if !NETFILTER_SET_IP.contains(&(name as u32)) {
                    assert_eq!(
                        opt(&p, libc::IPPROTO_IP, name),
                        SECCOMP_RET_ALLOW,
                        "{} IP {name}",
                        prof.name
                    );
                }
                if !NETFILTER_SET_IPV6.contains(&(name as u32)) {
                    assert_eq!(
                        opt(&p, libc::IPPROTO_IPV6, name),
                        SECCOMP_RET_ALLOW,
                        "{} IPv6 {name}",
                        prof.name
                    );
                }
            }
            for level in [libc::SOL_SOCKET, libc::IPPROTO_TCP] {
                assert_eq!(
                    opt(&p, level, 64),
                    SECCOMP_RET_ALLOW,
                    "{} level {level}",
                    prof.name
                );
            }
        }
    }

    /// The real filter of the profile, installed in a child process: the kernel agrees with the interpreter on the shapes that need no privilege to
    /// be judged (the call is refused by the filter with EPERM, or reaches the kernel and fails there for another reason or passes).
    #[test]
    fn the_installed_filter_of_a_profile_refuses_the_neighbours() {
        if !kernel_supports() {
            crate::skip::here("the kernel has no seccomp filter for this");
            return;
        }
        // Built before the fork: the child allocates nothing.
        let prog = build_for(false, true, Some(&crate::inner_sandbox::CHROMIUM)).unwrap();
        // SAFETY: fork in a test; the child makes system calls only and leaves with _exit.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            let code = (|| -> i32 {
                if install_program(&prog).is_err() {
                    return 10;
                }
                let errno = || std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                // SAFETY: system calls with integer arguments; none of them succeeds or changes anything outside this child.
                unsafe {
                    if libc::unshare(libc::CLONE_NEWNS) != -1 || errno() != libc::EPERM {
                        return 11;
                    }
                    if libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) != -1
                        || errno() != libc::EPERM
                    {
                        return 12;
                    }
                    if libc::socket(libc::AF_INET, libc::SOCK_RAW | libc::SOCK_CLOEXEC, 1) != -1
                        || errno() != libc::EPERM
                    {
                        return 13;
                    }
                    if libc::socket(libc::AF_INET, SOCK_PACKET as i32, 0) != -1
                        || errno() != libc::EPERM
                    {
                        return 14;
                    }
                    if libc::syscall(libc::SYS_clone3, 0, 0) != -1 || errno() != libc::ENOSYS {
                        return 15;
                    }
                    if libc::setns(0, 0) != -1 || errno() != libc::EPERM {
                        return 16;
                    }
                }
                0
            })();
            // SAFETY: leave the child without running the destructors of the test harness.
            unsafe { libc::_exit(code) };
        }
        let mut status = 0;
        // SAFETY: wait for the child made above.
        unsafe { libc::waitpid(pid, &mut status, 0) };
        assert!(libc::WIFEXITED(status), "status {status}");
        assert_eq!(libc::WEXITSTATUS(status), 0, "the step that failed");
    }

    #[test]
    fn without_inet_no_ip_socket_is_made_and_local_ones_still_are() {
        let p = build_options(false, false).unwrap();
        let socket = |family: i32, ty: i32, proto: i32| {
            run(
                &p,
                NATIVE_ARCH,
                libc::SYS_socket as u32,
                [family as u64, ty as u64, proto as u64, 0, 0, 0],
            )
        };
        for f in [libc::AF_INET, libc::AF_INET6] {
            for ty in [libc::SOCK_STREAM, libc::SOCK_DGRAM] {
                assert_eq!(
                    socket(f, ty, 0),
                    errno(EAFNOSUPPORT),
                    "family {f} type {ty}"
                );
            }
        }
        assert_eq!(
            socket(libc::AF_UNIX, libc::SOCK_STREAM, 0),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            socket(libc::AF_NETLINK, libc::SOCK_RAW, libc::NETLINK_ROUTE),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW,
                libc::NETLINK_KOBJECT_UEVENT
            ),
            errno(EPROTONOSUPPORT)
        );
        // socketpair is judged by the same list; every other rule is the one of the full program.
        assert_eq!(
            run(
                &p,
                NATIVE_ARCH,
                libc::SYS_socketpair as u32,
                [libc::AF_INET as u64, 1, 0, 0, 0, 0]
            ),
            errno(EAFNOSUPPORT)
        );
        assert_eq!(
            run(&p, NATIVE_ARCH, libc::SYS_ptrace as u32, [0; 6]),
            errno(EPERM)
        );
        // The default program still makes IP sockets.
        assert_eq!(
            judge(
                libc::SYS_socket,
                [libc::AF_INET as u64, libc::SOCK_DGRAM as u64, 0, 0, 0, 0]
            ),
            SECCOMP_RET_ALLOW
        );
        assert!(p.len() < 600);
    }

    #[test]
    fn program_is_valid_and_short() {
        let p = build().unwrap();
        assert!(p.len() < 600, "{} instructions", p.len());
        // Every jump stays inside the program, and the last instruction is a return.
        for (i, ins) in p.iter().enumerate() {
            if ins.code == BPF_JEQ_K || ins.code == BPF_JSET_K {
                assert!(
                    (ins.jt.max(ins.jf) as usize) < p.len() - i - 1,
                    "jump out of the program at {i}"
                );
            }
        }
        assert_eq!(p.last().unwrap().code, BPF_RET_K);
    }

    #[test]
    fn every_simple_rule_returns_its_error() {
        for r in all_rules() {
            if let Check::Deny(e) = r.check {
                assert_eq!(judge(r.nr, [0; 6]), errno(e), "{}", r.name);
            }
        }
    }

    #[test]
    fn base_list_is_covered() {
        // The names of the base list of the task: each must be on the list (by name), so that a rename or a
        // removal in `RULES` is a deliberate change of this test.
        let names: Vec<&str> = all_rules().map(|r| r.name).collect();
        for want in [
            "SYS_io_uring_setup",
            "SYS_io_uring_enter",
            "SYS_io_uring_register",
            "SYS_bpf",
            "SYS_userfaultfd",
            "SYS_keyctl",
            "SYS_add_key",
            "SYS_request_key",
            "SYS_perf_event_open",
            "SYS_ptrace",
            "SYS_process_vm_readv",
            "SYS_process_vm_writev",
            "SYS_kexec_load",
            "SYS_kexec_file_load",
            "SYS_init_module",
            "SYS_finit_module",
            "SYS_delete_module",
            "SYS_mount",
            "SYS_umount2",
            "SYS_pivot_root",
            "SYS_fsopen",
            "SYS_fsmount",
            "SYS_move_mount",
            "SYS_open_tree",
            "SYS_open_tree_attr",
            "SYS_fsconfig",
            "SYS_fspick",
            "SYS_mount_setattr",
            "SYS_unshare",
            "SYS_clone",
            "SYS_clone3",
            "SYS_setns",
            "SYS_personality",
            "SYS_open_by_handle_at",
            "SYS_ioctl",
            "SYS_syslog",
            "SYS_acct",
            "SYS_swapon",
            "SYS_reboot",
        ] {
            assert!(names.contains(&want), "{want} is not on the list");
        }
    }

    #[test]
    fn no_duplicates_and_all_have_reasons() {
        let mut seen = std::collections::HashSet::new();
        for r in all_rules() {
            assert!(seen.insert(r.nr), "{} appears twice", r.name);
            assert!(!r.why.is_empty());
        }
    }

    #[test]
    fn errno_kinds() {
        assert_eq!(judge(libc::SYS_io_uring_setup, [0; 6]), errno(ENOSYS));
        assert_eq!(judge(libc::SYS_clone3, [0; 6]), errno(ENOSYS));
        assert_eq!(judge(libc::SYS_open_tree, [0; 6]), errno(ENOSYS));
        assert_eq!(judge(SYS_OPEN_TREE_ATTR, [0; 6]), errno(ENOSYS));
        assert_eq!(judge(libc::SYS_bpf, [0; 6]), errno(EPERM));
        assert_eq!(judge(libc::SYS_ptrace, [0; 6]), errno(EPERM));
    }

    #[test]
    fn the_eight_calls_of_the_new_mount_api_return_enosys() {
        // By number, not by name, so that a call that is missing from `RULES` fails here: 428 open_tree, 429 move_mount, 430 fsopen,
        // 431 fsconfig, 432 fsmount, 433 fspick, 442 mount_setattr, 467 open_tree_attr (the same numbers on x86_64 and aarch64).
        for nr in [428, 429, 430, 431, 432, 433, 442, 467] {
            assert_eq!(judge(nr, [0; 6]), errno(ENOSYS), "call {nr}");
        }
    }

    #[test]
    fn the_list_of_the_new_mount_api_is_the_one_that_the_filter_of_the_app_refuses() {
        let mut in_rules: Vec<i64> = all_rules()
            .filter(|r| r.why.starts_with("new mount API"))
            .map(|r| r.nr)
            .collect();
        let mut list = NEW_MOUNT_API.to_vec();
        in_rules.sort_unstable();
        list.sort_unstable();
        assert_eq!(in_rules, list);
        assert_eq!(list, [428, 429, 430, 431, 432, 433, 442, 467]);
        for nr in NEW_MOUNT_API {
            assert_eq!(judge(nr, [0; 6]), errno(ENOSYS), "call {nr}");
        }
    }

    #[test]
    fn the_filter_of_the_sandbox_helper_closes_the_new_mount_api_and_nothing_else() {
        let p = build_sandbox_helper().unwrap();
        let helper = |arch: u32, nr: u32| run(&p, arch, nr, [0; 6]);
        for nr in [428u32, 429, 430, 431, 432, 433, 442, 467] {
            assert_eq!(helper(NATIVE_ARCH, nr), errno(ENOSYS), "call {nr}");
            #[cfg(target_arch = "x86_64")]
            assert_eq!(
                helper(NATIVE_ARCH, nr | X32_BIT),
                errno(ENOSYS),
                "x32 call {nr}"
            );
        }
        // What bubblewrap and the app need (mount(2) for the fallback, the namespaces, chroot) passes: the profiles and the filter of the app judge it.
        for nr in [
            libc::SYS_mount,
            libc::SYS_umount2,
            libc::SYS_pivot_root,
            libc::SYS_unshare,
            libc::SYS_clone,
            libc::SYS_clone3,
            libc::SYS_chroot,
            libc::SYS_getpid,
            libc::SYS_execve,
            434, // pidfd_open, the first number after the list that is not in it
            441, // epoll_pwait2
            443, // landlock_create_ruleset
        ] {
            assert_eq!(
                helper(NATIVE_ARCH, nr as u32),
                SECCOMP_RET_ALLOW,
                "call {nr}"
            );
        }
        #[cfg(target_arch = "x86_64")]
        assert_eq!(
            helper(NATIVE_ARCH, libc::SYS_getpid as u32 | X32_BIT),
            SECCOMP_RET_ALLOW
        );
        // Another architecture: refused whatever the call (0x40000003 is AUDIT_ARCH_I386).
        assert_eq!(helper(0x4000_0003, libc::SYS_getpid as u32), errno(EPERM));
        assert_eq!(helper(0x4000_0003, 428), errno(EPERM));
        assert!(p.len() < 20, "{} instructions", p.len());
    }

    /// The real filter of the sandbox helper, installed in a child process: the kernel gives the same answers as the interpreter.
    #[test]
    fn the_installed_filter_of_the_sandbox_helper_returns_enosys_for_the_new_mount_api() {
        if !kernel_supports() {
            crate::skip::here("the kernel has no seccomp filter for this");
            return;
        }
        let prog = build_sandbox_helper().unwrap();
        // SAFETY: fork in a test; the child makes system calls only and leaves with _exit.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            let code = (|| -> i32 {
                if install_program(&prog).is_err() {
                    return 10;
                }
                let errno = || std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                for (i, nr) in NEW_MOUNT_API.iter().enumerate() {
                    // SAFETY: the call is refused by the filter before the kernel reads its (null) arguments.
                    if unsafe { libc::syscall(*nr, 0, 0, 0, 0, 0) } != -1 || errno() != libc::ENOSYS
                    {
                        return 20 + i as i32;
                    }
                }
                // SAFETY: calls without side effects.
                unsafe {
                    if libc::getpid() <= 0 {
                        return 30;
                    }
                    // mount(2) reaches the kernel, which refuses it for another reason (no capability, or a null source).
                    if libc::mount(
                        std::ptr::null(),
                        std::ptr::null(),
                        std::ptr::null(),
                        0,
                        std::ptr::null(),
                    ) != -1
                        || errno() == libc::ENOSYS
                    {
                        return 31;
                    }
                }
                0
            })();
            // SAFETY: leave the child without running the destructors of the test harness.
            unsafe { libc::_exit(code) };
        }
        let mut status = 0;
        // SAFETY: wait for the child made above.
        unsafe { libc::waitpid(pid, &mut status, 0) };
        assert!(libc::WIFEXITED(status), "status {status}");
        assert_eq!(libc::WEXITSTATUS(status), 0, "the step that failed");
    }

    #[test]
    fn ordinary_calls_pass() {
        for nr in [
            libc::SYS_read,
            libc::SYS_write,
            libc::SYS_openat,
            libc::SYS_mmap,
            libc::SYS_futex,
            libc::SYS_execve,
            libc::SYS_memfd_create,
            libc::SYS_seccomp,
            libc::SYS_landlock_create_ruleset,
            libc::SYS_prctl,
            libc::SYS_sendmsg,
            libc::SYS_epoll_wait,
            libc::SYS_getrandom,
            libc::SYS_prlimit64,
        ] {
            assert_eq!(judge(nr, [0; 6]), SECCOMP_RET_ALLOW, "{nr}");
        }
        #[cfg(target_arch = "x86_64")]
        assert_eq!(
            judge(libc::SYS_modify_ldt, [0; 6]),
            SECCOMP_RET_ALLOW,
            "modify_ldt is needed by Wine"
        );
    }

    #[test]
    #[allow(clippy::unnecessary_cast)] // the request constants are c_ulong with glibc and c_int with musl
    fn ioctl_only_the_injection_requests() {
        let a = |cmd: u64| [3, cmd, 0, 0, 0, 0];
        assert_eq!(judge(libc::SYS_ioctl, a(TIOCSTI as u64)), errno(EPERM));
        assert_eq!(judge(libc::SYS_ioctl, a(TIOCLINUX as u64)), errno(EPERM));
        for ok in [
            libc::TCGETS as u64,
            libc::TIOCGWINSZ as u64,
            libc::FIONREAD as u64,
            libc::TIOCSWINSZ as u64,
        ] {
            assert_eq!(judge(libc::SYS_ioctl, a(ok)), SECCOMP_RET_ALLOW, "{ok:#x}");
        }
    }

    #[test]
    fn personality_plain_linux_only() {
        let a = |v: u64| [v, 0, 0, 0, 0, 0];
        for ok in PERSONALITY_OK {
            assert_eq!(
                judge(libc::SYS_personality, a(*ok as u64)),
                SECCOMP_RET_ALLOW,
                "{ok:#x}"
            );
        }
        for bad in [
            0x0040_0000u64, /* READ_IMPLIES_EXEC */
            0x0004_0000,    /* ADDR_NO_RANDOMIZE */
            0x0010_0000,    /* MMAP_PAGE_ZERO */
            0x0000_0001,    /* PER_SVR4 */
            0x0000_0008 | 0x0040_0000,
        ] {
            assert_eq!(
                judge(libc::SYS_personality, a(bad)),
                errno(EPERM),
                "{bad:#x}"
            );
        }
    }

    #[test]
    fn namespaces_refused_through_clone_and_unshare() {
        let a = |v: u64| [v, 0, 0, 0, 0, 0];
        for flag in [
            0x1000_0000u64, /* NEWUSER */
            0x0002_0000,    /* NEWNS */
            0x4000_0000,    /* NEWNET */
            0x2000_0000,    /* NEWPID */
            0x0400_0000,    /* NEWUTS */
            0x0800_0000,    /* NEWIPC */
            0x0200_0000,    /* NEWCGROUP */
        ] {
            assert_eq!(
                judge(libc::SYS_clone, a(flag | 0x11)),
                errno(EPERM),
                "clone {flag:#x}"
            );
            assert_eq!(
                judge(libc::SYS_unshare, a(flag)),
                errno(EPERM),
                "unshare {flag:#x}"
            );
        }
        assert_eq!(
            judge(libc::SYS_unshare, a(CLONE_NEWTIME as u64)),
            errno(EPERM)
        );
        // The flags of an ordinary thread (pthread_create) and of fork pass.
        let thread = 0x0000_0100
            | 0x0000_0200
            | 0x0000_0400
            | 0x0000_0800
            | 0x0001_0000
            | 0x0004_0000
            | 0x0020_0000
            | 0x0040_0000;
        assert_eq!(judge(libc::SYS_clone, a(thread)), SECCOMP_RET_ALLOW);
        assert_eq!(
            judge(
                libc::SYS_clone,
                a(0x0120_0011 /* SIGCHLD|CLONE_CHILD_* style fork */)
            ),
            SECCOMP_RET_ALLOW
        );
        // CLONE_FS|CLONE_FILES: not a namespace.
        assert_eq!(
            judge(libc::SYS_unshare, a(0x0000_0200 | 0x0000_0400)),
            SECCOMP_RET_ALLOW
        );
        // Only the low 32 bits count: the kernel takes `unsigned long` flags, but the namespace bits are all in them.
    }

    #[test]
    fn allowlist_passes_only_what_it_names() {
        let p = build_allowlist(&[libc::SYS_read, libc::SYS_write, libc::SYS_accept4]).unwrap();
        let kill = SECCOMP_RET_KILL_PROCESS;
        let at = |nr: i64| run(&p, NATIVE_ARCH, nr as u32, [0; 6]);
        for ok in [libc::SYS_read, libc::SYS_write, libc::SYS_accept4] {
            assert_eq!(at(ok), SECCOMP_RET_ALLOW);
        }
        for bad in [
            libc::SYS_openat,
            libc::SYS_socket,
            libc::SYS_connect,
            libc::SYS_execve,
            libc::SYS_clone,
            libc::SYS_ptrace,
            libc::SYS_getpid,
        ] {
            assert_eq!(at(bad), kill, "{bad}");
        }
        for arch in [0x4000_0003u32, 0, 0xc000_00b7 ^ 1] {
            assert_eq!(
                run(&p, arch, libc::SYS_read as u32, [0; 6]),
                kill,
                "{arch:#x}"
            );
        }
        #[cfg(target_arch = "x86_64")]
        assert_eq!(
            run(&p, NATIVE_ARCH, libc::SYS_read as u32 | X32_BIT, [0; 6]),
            kill
        );
        assert_eq!(
            build_allowlist(&[]).unwrap().last().unwrap().k,
            kill,
            "an empty list allows nothing"
        );
    }

    #[test]
    fn other_architectures_are_refused_whole() {
        let p = build().unwrap();
        // i386, arm 32-bit, a made-up one: every call, even a harmless one.
        for arch in [0x4000_0003u32, 0x4000_0028, 0x1234_5678, 0] {
            assert_eq!(
                run(&p, arch, libc::SYS_getpid as u32, [0; 6]),
                errno(EPERM),
                "{arch:#x}"
            );
        }
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn x32_numbers_are_refused() {
        let p = build().unwrap();
        // A harmless call number with the x32 bit, and the x86_64 architecture (which is how x32 arrives).
        assert_eq!(
            run(&p, NATIVE_ARCH, libc::SYS_getpid as u32 | X32_BIT, [0; 6]),
            errno(EPERM)
        );
        // The x32 bit also hides a call of the list from the plain compares: the bit test comes first.
        assert_eq!(
            run(&p, NATIVE_ARCH, libc::SYS_ptrace as u32 | X32_BIT, [0; 6]),
            errno(EPERM)
        );
        assert_eq!(
            run(&p, NATIVE_ARCH, libc::SYS_getpid as u32, [0; 6]),
            SECCOMP_RET_ALLOW
        );
    }

    /// PP-06: `socket` and `socketpair` take only the families that programs use. The others (AF_VSOCK, AF_ALG, AF_BLUETOOTH, AF_PACKET, AF_KEY, AF_XDP ...) are large
    /// kernel surfaces that no ordinary app needs, and a program that probes for one is told that the family is not supported.
    #[test]
    fn socket_takes_only_the_families_that_programs_use() {
        let fam = |f: u64| [f, 1, 0, 0, 0, 0];
        for ok in [
            libc::AF_UNIX,
            libc::AF_INET,
            libc::AF_INET6,
            libc::AF_NETLINK,
        ] {
            assert_eq!(
                judge(libc::SYS_socket, fam(ok as u64)),
                SECCOMP_RET_ALLOW,
                "family {ok}"
            );
            assert_eq!(
                judge(libc::SYS_socketpair, fam(ok as u64)),
                SECCOMP_RET_ALLOW,
                "socketpair family {ok}"
            );
        }
        for bad in [
            libc::AF_VSOCK,
            libc::AF_ALG,
            libc::AF_BLUETOOTH,
            libc::AF_PACKET,
            libc::AF_KEY,
            libc::AF_XDP,
            libc::AF_NFC,
            libc::AF_TIPC,
            libc::AF_RDS,
            libc::AF_CAN,
            libc::AF_IUCV,
            libc::AF_UNSPEC,
            0x7f,
        ] {
            assert_eq!(
                judge(libc::SYS_socket, fam(bad as u64)),
                errno(libc::EAFNOSUPPORT as u32),
                "family {bad}"
            );
            assert_eq!(
                judge(libc::SYS_socketpair, fam(bad as u64)),
                errno(libc::EAFNOSUPPORT as u32),
                "socketpair family {bad}"
            );
        }
        // The type argument (SOCK_NONBLOCK, SOCK_CLOEXEC) is not the family: only the first argument counts.
        assert_eq!(
            judge(
                libc::SYS_socket,
                [
                    libc::AF_UNIX as u64,
                    (libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC) as u64,
                    0,
                    0,
                    0,
                    0
                ]
            ),
            SECCOMP_RET_ALLOW
        );
        // The kernel takes the family as an int: the high half of the register cannot make a refused family look like an allowed one.
        assert_eq!(
            judge(libc::SYS_socket, fam((1u64 << 32) | libc::AF_VSOCK as u64)),
            errno(libc::EAFNOSUPPORT as u32)
        );
    }

    /// AF_NETLINK is open for the protocol NETLINK_ROUTE only (the list of interfaces and routes that `getifaddrs` reads). The others (uevent, generic, audit, netfilter,
    /// sock_diag, xfrm, crypto ...) are kernel surface that a program of the desktop does not need; a program that asks is told that the protocol is not supported.
    #[test]
    fn netlink_is_open_for_the_route_protocol_only() {
        let netlink = |proto: i32| {
            [
                libc::AF_NETLINK as u64,
                (libc::SOCK_RAW | libc::SOCK_CLOEXEC) as u64,
                proto as u64,
                0,
                0,
                0,
            ]
        };
        assert_eq!(
            judge(libc::SYS_socket, netlink(libc::NETLINK_ROUTE)),
            SECCOMP_RET_ALLOW
        );
        for (name, proto) in [
            ("KOBJECT_UEVENT", libc::NETLINK_KOBJECT_UEVENT),
            ("GENERIC", libc::NETLINK_GENERIC),
            ("AUDIT", libc::NETLINK_AUDIT),
            ("NETFILTER", libc::NETLINK_NETFILTER),
            ("SOCK_DIAG", libc::NETLINK_SOCK_DIAG),
            ("XFRM", libc::NETLINK_XFRM),
            ("CRYPTO", libc::NETLINK_CRYPTO),
            ("SCSITRANSPORT", libc::NETLINK_SCSITRANSPORT),
            ("(31, unassigned)", 31),
        ] {
            assert_eq!(
                judge(libc::SYS_socket, netlink(proto)),
                errno(libc::EPROTONOSUPPORT as u32),
                "NETLINK_{name}"
            );
        }
        // The protocol is an int: the high half of the register cannot make another protocol look like route.
        assert_eq!(
            judge(
                libc::SYS_socket,
                [
                    libc::AF_NETLINK as u64,
                    3,
                    (1u64 << 32) | libc::NETLINK_KOBJECT_UEVENT as u64,
                    0,
                    0,
                    0
                ]
            ),
            errno(libc::EPROTONOSUPPORT as u32)
        );
        // The other families do not depend on the protocol.
        assert_eq!(
            judge(libc::SYS_socket, [libc::AF_INET as u64, 1, 6, 0, 0, 0]),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            judge(libc::SYS_socket, [libc::AF_UNIX as u64, 1, 0, 0, 0, 0]),
            SECCOMP_RET_ALLOW
        );
    }

    /// A program of an app that declared `devices` may open the uevent socket (hot-plug notices), and nothing else of netlink that it could not open before.
    #[test]
    fn the_uevent_socket_is_open_only_with_the_devices_permission() {
        let netlink = |proto: i32| {
            [
                libc::AF_NETLINK as u64,
                (libc::SOCK_RAW | libc::SOCK_CLOEXEC) as u64,
                proto as u64,
                0,
                0,
                0,
            ]
        };
        let with = build_with(true).unwrap();
        let judge_with = |nr: i64, args: [u64; 6]| run(&with, NATIVE_ARCH, nr as u32, args);
        assert_eq!(
            judge(libc::SYS_socket, netlink(libc::NETLINK_KOBJECT_UEVENT)),
            errno(libc::EPROTONOSUPPORT as u32),
            "the default refuses it"
        );
        assert_eq!(
            judge_with(libc::SYS_socket, netlink(libc::NETLINK_KOBJECT_UEVENT)),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            judge_with(libc::SYS_socket, netlink(libc::NETLINK_ROUTE)),
            SECCOMP_RET_ALLOW
        );
        for proto in [
            libc::NETLINK_GENERIC,
            libc::NETLINK_AUDIT,
            libc::NETLINK_NETFILTER,
            libc::NETLINK_SOCK_DIAG,
            libc::NETLINK_XFRM,
        ] {
            assert_eq!(
                judge_with(libc::SYS_socket, netlink(proto)),
                errno(libc::EPROTONOSUPPORT as u32),
                "{proto}"
            );
        }
        assert_eq!(
            judge_with(libc::SYS_socket, [libc::AF_VSOCK as u64, 1, 0, 0, 0, 0]),
            errno(libc::EAFNOSUPPORT as u32)
        );
        assert_eq!(
            judge_with(libc::SYS_ptrace, [0; 6]),
            errno(EPERM),
            "the rest of the filter is the same"
        );
    }
}
