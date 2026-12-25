pub fn parse_data_line(line: &str) -> Option<&str> {
    let line = line.trim();
    if !line.starts_with("data:") {
        return None;
    }
    let data = line[5..].trim();
    if data.is_empty() {
        return None;
    }
    Some(data)
}

