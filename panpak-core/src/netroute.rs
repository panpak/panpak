// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether this computer has a way to other networks at all: a default route. With none, a server that does not answer says nothing about the server.
use std::fs;

/// False only when the system says that there is none; what cannot be read is no answer.
pub fn any() -> bool {
    let read = |f: &str| fs::read_to_string(f).ok();
    match (read("/proc/net/route"), read("/proc/net/ipv6_route")) {
        (None, None) => true,
        (v4, v6) => v4.is_some_and(|t| of_v4(&t)) || v6.is_some_and(|t| of_v6(&t)),
    }
}

/// `Iface Destination Gateway Flags RefCnt Use Metric Mask ...`, in hexadecimal: the destination and the mask of a default route are zero.
fn of_v4(text: &str) -> bool {
    text.lines().skip(1).any(|l| {
        let w: Vec<&str> = l.split_whitespace().collect();
        w.len() > 7 && w[1] == "00000000" && w[7] == "00000000" && w[0] != "lo"
    })
}

/// `destination prefix source prefix next-hop metric refcnt use flags device`: the system keeps a default route on `lo` that refuses everything.
fn of_v6(text: &str) -> bool {
    text.lines().any(|l| {
        let w: Vec<&str> = l.split_whitespace().collect();
        w.len() > 9 && w[0].bytes().all(|b| b == b'0') && w[1] == "00" && w[9] != "lo"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_default_route_leads_out() {
        let head = "Iface Destination Gateway Flags RefCnt Use Metric Mask MTU Window IRTT\n";
        let near = "wlan0 0001A8C0 00000000 0001 0 0 600 00FFFFFF 0 0 0\n";
        let out = "wlan0 00000000 0101A8C0 0003 0 0 600 00000000 0 0 0\n";
        assert!(!of_v4(head) && !of_v4(&format!("{head}{near}")));
        assert!(of_v4(&format!("{head}{near}{out}")));
        let zero = "0".repeat(32);
        let route = |dev: &str| format!("{zero} 00 {zero} 00 {zero} ffffffff 1 0 00200200 {dev}\n");
        assert!(!of_v6(&route("lo")) && of_v6(&route("wlan0")) && !of_v6(""));
    }
}
