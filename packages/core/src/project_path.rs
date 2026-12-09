fn is_abs_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with('/') || (bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'/')
}

pub fn abspath(path: &str) -> String {
    let path = path.replace('\\', "/");
    let joined = if is_abs_path(&path) {
        path
    } else {
        let cwd = std::env::current_dir()
            .map(|dir| dir.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        format!("{cwd}/{path}")
    };
    let mut parts = Vec::new();
    for component in joined.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            value => parts.push(value),
        }
    }
    let mut absolute = String::new();
    let bytes = joined.as_bytes();
    if bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'/' {
        absolute.push_str(&joined[..2]);
        absolute.push('/');
        absolute.push_str(&parts[1..].join("/"));
    } else {
        absolute.push('/');
        absolute.push_str(&parts.join("/"));
    }
    if cfg!(windows) {
        absolute.replace('/', "\\")
    } else {
        absolute
    }
}
