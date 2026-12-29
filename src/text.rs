//! Numbers as text, the same way everywhere.

/// 19.96 M, 1.2 B, 14,021
pub fn count(n: u64) -> String {
    let v = n as f64;
    if n >= 10_000_000_000 {
        format!("{:.1} B", v / 1e9)
    } else if n >= 1_000_000_000 {
        format!("{:.2} B", v / 1e9)
    } else if n >= 100_000_000 {
        format!("{:.0} M", v / 1e6)
    } else if n >= 1_000_000 {
        format!("{:.1} M", v / 1e6)
    } else {
        grouped(n)
    }
}

/// 1,234,567
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The ending of a word that is counted: 1 node, 2 nodes.
pub fn s(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

pub fn bytes(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut u) = (b as f64, 0);
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    let digits = if u == 0 || v >= 100.0 { 0 } else if v >= 10.0 { 1 } else { 2 };
    format!("{v:.digits$} {}", UNITS[u])
}

pub fn duration(seconds: f64) -> String {
    if seconds < 1.0 {
        format!("{:.0} ms", (seconds * 1000.0).max(1.0))
    } else if seconds < 90.0 {
        format!("{seconds:.1} s")
    } else {
        format!("{:.0} min", seconds / 60.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_well() {
        assert_eq!(count(999), "999");
        assert_eq!(count(14_021), "14,021");
        assert_eq!(count(19_960_060), "20.0 M");
        assert_eq!(count(250_000_000), "250 M");
        assert_eq!(count(1_234_000_000), "1.23 B");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(bytes(859), "859 B");
        assert_eq!(bytes(171 * 1024 * 1024 + 512 * 1024), "172 MB");
        assert_eq!(bytes(5 * 1024 * 1024 / 2), "2.50 MB");
        assert_eq!(duration(0.0013), "1 ms");
        assert_eq!(duration(11.77), "11.8 s");
    }
}
