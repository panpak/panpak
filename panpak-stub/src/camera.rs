// SPDX-License-Identifier: MIT OR Apache-2.0
//! The capture devices of the category `camera` of `devices` (PANPAK-FORMAT.md §3.1.5): at each start, the `/dev/video*` nodes of the host that
//! capture video and do nothing else. The view mounts them and Landlock gives them read, write and (from V5) the device ioctl right.

use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// `VIDIOC_QUERYCAP`: `_IOR('V', 0, struct v4l2_capability)`, a structure of 104 bytes.
const VIDIOC_QUERYCAP: u64 = (2 << 30) | (104 << 16) | ((b'V' as u64) << 8);
const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
const CAP_VIDEO_OUTPUT: u32 = 0x0000_0002;
const CAP_VIDEO_CAPTURE_MPLANE: u32 = 0x0000_1000;
const CAP_VIDEO_OUTPUT_MPLANE: u32 = 0x0000_2000;
const CAP_VIDEO_M2M_MPLANE: u32 = 0x0000_4000;
const CAP_VIDEO_M2M: u32 = 0x0000_8000;
const CAP_VBI_OUTPUT: u32 = 0x0000_0020;
const CAP_SLICED_VBI_OUTPUT: u32 = 0x0000_0080;
const CAP_VIDEO_OUTPUT_OVERLAY: u32 = 0x0000_0200;
const CAP_RDS_OUTPUT: u32 = 0x0000_0800;
const CAP_MODULATOR: u32 = 0x0008_0000;
const CAP_SDR_OUTPUT: u32 = 0x0040_0000;
const CAP_META_OUTPUT: u32 = 0x0800_0000;
/// Every side through which a node sends something out (linux/videodev2.h): video, VBI, overlay, RDS, a modulator, SDR, metadata, and the
/// memory-to-memory devices (encoders and decoders).
const CAP_ANY_OUTPUT: u32 = CAP_VIDEO_OUTPUT
    | CAP_VIDEO_OUTPUT_MPLANE
    | CAP_VIDEO_M2M
    | CAP_VIDEO_M2M_MPLANE
    | CAP_VBI_OUTPUT
    | CAP_SLICED_VBI_OUTPUT
    | CAP_VIDEO_OUTPUT_OVERLAY
    | CAP_RDS_OUTPUT
    | CAP_MODULATOR
    | CAP_SDR_OUTPUT
    | CAP_META_OUTPUT;
/// The driver fills `device_caps`, the capabilities of this node (the others are those of the whole device).
const CAP_DEVICE_CAPS: u32 = 0x8000_0000;

/// `struct v4l2_capability` (linux/videodev2.h).
#[repr(C)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

/// The capabilities of a node: its own when the driver gives them, else those of the device.
fn node_caps(capabilities: u32, device_caps: u32) -> u32 {
    if capabilities & CAP_DEVICE_CAPS != 0 {
        device_caps
    } else {
        capabilities
    }
}

/// A node that captures video and does nothing else: no output side (through which the app could become the source of a camera that other
/// apps read), no memory-to-memory device (an encoder or a decoder).
fn captures_only(caps: u32) -> bool {
    caps & (CAP_VIDEO_CAPTURE | CAP_VIDEO_CAPTURE_MPLANE) != 0 && caps & CAP_ANY_OUTPUT == 0
}

/// `video` followed by a number: the names that V4L2 gives its nodes.
fn is_video_name(name: &str) -> bool {
    name.strip_prefix("video")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Ask one node: opened without following a link and without waiting, it must be a character device that answers `VIDIOC_QUERYCAP`.
fn is_capture_node(path: &Path) -> bool {
    let Ok(f) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
    else {
        return false;
    };
    if !f.metadata().is_ok_and(|m| m.file_type().is_char_device()) {
        return false;
    }
    // SAFETY: the structure is plain data that the kernel fills; all zeroes is a valid value of it.
    let mut cap: Capability = unsafe { std::mem::zeroed() };
    // SAFETY: the descriptor is open, and `cap` is the structure the request names, with its size.
    let r = unsafe { libc::ioctl(f.as_raw_fd(), VIDIOC_QUERYCAP as _, &mut cap) };
    r == 0 && captures_only(node_caps(cap.capabilities, cap.device_caps))
}

/// The capture nodes in `dev`, sorted. A link, a node that cannot be opened or asked, and a node with another side are left out.
pub fn capture_nodes_in(dev: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dev) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_video_name))
        .map(|e| e.path())
        .filter(|p| is_capture_node(p))
        .collect();
    out.sort();
    out
}

/// The capture nodes of the host.
pub fn capture_nodes() -> Vec<PathBuf> {
    capture_nodes_in(Path::new("/dev"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_the_one_of_the_kernel_header() {
        assert_eq!(VIDIOC_QUERYCAP, 0x8068_5600);
        assert_eq!(std::mem::size_of::<Capability>(), 104);
    }

    #[test]
    fn only_a_node_that_captures_and_does_nothing_else_is_a_camera() {
        assert!(captures_only(CAP_VIDEO_CAPTURE));
        assert!(captures_only(CAP_VIDEO_CAPTURE_MPLANE | 0x0400_0000));
        assert!(!captures_only(0), "a metadata node");
        assert!(!captures_only(CAP_VIDEO_OUTPUT));
        assert!(
            !captures_only(CAP_VIDEO_CAPTURE | CAP_VIDEO_OUTPUT),
            "a loopback that shows both sides"
        );
        assert!(!captures_only(
            CAP_VIDEO_CAPTURE_MPLANE | CAP_VIDEO_OUTPUT_MPLANE
        ));
        assert!(
            !captures_only(CAP_VIDEO_CAPTURE | CAP_VIDEO_M2M),
            "an encoder or a decoder"
        );
        assert!(!captures_only(
            CAP_VIDEO_CAPTURE_MPLANE | CAP_VIDEO_M2M_MPLANE
        ));
        // Every other side that sends out, by the values of linux/videodev2.h.
        for out in [0x20, 0x80, 0x200, 0x800, 0x8_0000, 0x40_0000, 0x0800_0000] {
            assert!(
                !captures_only(CAP_VIDEO_CAPTURE | out),
                "an output side {out:#x}"
            );
        }
        // Capture sides that send nothing out: the overlay of capture, VBI capture, metadata capture, streaming.
        assert!(captures_only(
            CAP_VIDEO_CAPTURE | 0x4 | 0x10 | 0x0080_0000 | 0x0400_0000
        ));
    }

    #[test]
    fn the_capabilities_of_the_node_win_over_those_of_the_device() {
        // A device with a capture node and an output node: the output node says so in device_caps.
        let device = CAP_DEVICE_CAPS | CAP_VIDEO_CAPTURE | CAP_VIDEO_OUTPUT;
        assert!(captures_only(node_caps(device, CAP_VIDEO_CAPTURE)));
        assert!(!captures_only(node_caps(device, CAP_VIDEO_OUTPUT)));
        // An old driver without device_caps: the capabilities of the device are those of the node.
        assert!(captures_only(node_caps(CAP_VIDEO_CAPTURE, 0)));
        assert!(!captures_only(node_caps(
            CAP_VIDEO_CAPTURE | CAP_VIDEO_OUTPUT,
            CAP_VIDEO_CAPTURE
        )));
    }

    #[test]
    fn only_the_names_of_video_nodes_are_asked() {
        for ok in ["video0", "video12"] {
            assert!(is_video_name(ok), "{ok}");
        }
        for no in [
            "video",
            "videoX",
            "video0a",
            "media0",
            "v4l-subdev0",
            "vbi0",
            "dri",
        ] {
            assert!(!is_video_name(no), "{no}");
        }
    }

    #[test]
    fn files_links_and_other_devices_are_left_out() {
        // A folder of this process (the test binary also has its own temporary folder, removed at its end); made new at each run.
        let d = std::env::temp_dir().join(format!("panpak-camera-nodes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // A plain file, a link to a character device, and a character device that is not a camera, all named as video nodes.
        std::fs::write(d.join("video0"), b"").unwrap();
        std::os::unix::fs::symlink("/dev/null", d.join("video1")).unwrap();
        assert!(capture_nodes_in(&d).is_empty());
        assert!(
            !is_capture_node(Path::new("/dev/null")),
            "a character device that does not answer"
        );
        assert!(capture_nodes_in(&d.join("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
