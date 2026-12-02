//! §6.3: received file names, made safe before anything touches the disk.

const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Last path component only; no NUL, slashes, control characters or `<>:"|?*`; no leading dots/spaces or trailing
/// dots/spaces; Windows device names prefixed with `_`; at most 200 bytes; `file` when nothing is left.
pub fn sanitize(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\0' | '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    s = s.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']).to_string();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    if s.len() > 200 {
        let mut cut = 200;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    if s.is_empty() { "file".to_string() } else { s }
}

/// The first name not taken: `a.txt`, then `a (2).txt`, `a (3).txt` …
pub fn unique(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..).map(|n| format!("{stem} ({n}){ext}")).find(|c| !taken(c)).expect("some name is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_paths_and_bad_characters() {
        assert_eq!(sanitize("../../etc/passwd"), "passwd");
        assert_eq!(sanitize("C:\\Users\\x\\a<b>.txt"), "ab.txt");
        assert_eq!(sanitize("  ..hidden. "), "hidden");
        assert_eq!(sanitize("tab\there"), "tabhere");
        assert_eq!(sanitize("..."), "file");
    }

    #[test]
    fn windows_device_names() {
        assert_eq!(sanitize("CON"), "_CON");
        assert_eq!(sanitize("com1.txt"), "_com1.txt");
        assert_eq!(sanitize("CONSOLE.txt"), "CONSOLE.txt");
    }

    #[test]
    fn length_limit_respects_characters() {
        let long = "é".repeat(150);
        let s = sanitize(&long);
        assert!(s.len() <= 200 && s.chars().all(|c| c == 'é'));
    }

    #[test]
    fn unique_names() {
        let taken = ["a.txt", "a (2).txt", "noext"];
        assert_eq!(unique("b.txt", |n| taken.contains(&n)), "b.txt");
        assert_eq!(unique("a.txt", |n| taken.contains(&n)), "a (3).txt");
        assert_eq!(unique("noext", |n| taken.contains(&n)), "noext (2)");
    }
}
