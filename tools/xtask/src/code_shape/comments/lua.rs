pub(super) fn line(line: &str, mut depth: usize) -> (bool, usize) {
    let bytes = line.as_bytes();
    let mut index = 0;
    let mut found = depth > 0;
    while index < bytes.len() {
        if depth > 0 {
            let end = format!("]{}]", "=".repeat(depth - 1));
            if let Some(offset) = line[index..].find(&end) {
                index += offset + end.len();
                depth = 0;
            } else {
                break;
            }
        } else if matches!(bytes[index], b'\'' | b'"') {
            index = super::skip_quoted(bytes, index).unwrap_or(bytes.len());
        } else if bytes[index..].starts_with(b"--") {
            found = true;
            index += 2;
            if bytes.get(index) != Some(&b'[') {
                break;
            }
            let equals = bytes[index + 1..]
                .iter()
                .take_while(|byte| **byte == b'=')
                .count();
            if bytes.get(index + equals + 1) != Some(&b'[') {
                break;
            }
            depth = equals + 1;
            index += equals + 2;
        } else {
            index += 1;
        }
    }
    (found, depth)
}
