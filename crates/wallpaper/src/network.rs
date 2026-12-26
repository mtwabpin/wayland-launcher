//! Whether there is a way out of this computer. Only read while a wallpaper follows it: `App::outside`.

/// A file that isn't there has no routes.
pub fn online() -> bool {
    let read = |file: &str| std::fs::read_to_string(file).unwrap_or_default();
    way_out(&read("/proc/net/route"), &read("/proc/net/ipv6_route"))
}

/// One route of the kernel's lists that leads everywhere and is up. Those over `lo` are its way to say that there is none.
fn way_out(v4: &str, v6: &str) -> bool {
    const UP: u32 = 1;
    let up = |flags: &str| u32::from_str_radix(flags, 16).is_ok_and(|f| f & UP != 0);
    let four = v4.lines().skip(1).any(|line| {
        let w: Vec<&str> = line.split_whitespace().collect();
        matches!(w[..], [name, "00000000", _, flags, _, _, _, "00000000", ..] if name != "lo" && up(flags))
    });
    let six = v6.lines().any(|line| {
        let w: Vec<&str> = line.split_whitespace().collect();
        matches!(w[..], [to, "00", _, _, _, _, _, _, flags, name] if to.bytes().all(|b| b == b'0') && name != "lo" && up(flags))
    });
    four || six
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n";

    #[test]
    fn a_default_route_is_a_way_out() {
        let out = "wlan0\t00000000\t0100000A\t0003\t0\t0\t600\t00000000\t0\t0\t0\n";
        let home = "wlan0\t0000000A\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0\n";
        assert!(way_out(&format!("{HEAD}{home}{out}"), ""));
        assert!(!way_out(&format!("{HEAD}{home}"), "") && !way_out(HEAD, "") && !way_out("", "") && !way_out("\n\u{0}\n", "x y"));
        assert!(!way_out(&format!("{HEAD}{}", out.replace("0003", "0002")), ""), "it isn't up");
        let (zero, gate) = ("0".repeat(32), format!("fe80{}1", "0".repeat(27)));
        let six = |to: &str, len: &str, flags: &str, name: &str| {
            format!("{to} {len} {zero} 00 {gate} 00000400 00000001 00000000 {flags} {name}\n")
        };
        assert!(way_out("", &six(&zero, "00", "00000003", "wlan0")));
        assert!(!way_out("", &six(&zero, "00", "00200200", "lo")), "the kernel's own “nowhere”");
        assert!(!way_out("", &six(&gate, "40", "00000001", "wlan0")));
    }
}
