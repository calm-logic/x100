const GLOBS: [char; 4] = ['*', '?', '[', '{'];

pub fn path_problem(path: &str) -> Option<&'static str> {
    if path.trim().is_empty() || path.len() > 512 {
        return Some("a path is 1 to 512 non-whitespace characters");
    }
    if path.chars().any(char::is_control) {
        return Some("a path cannot contain control characters");
    }
    if path.starts_with('/') || path.contains('\\') {
        return Some("a path is relative to the checkout and uses `/`");
    }
    if path.split('/').any(|part| part == "..") {
        return Some("a path never goes up with `..`");
    }
    None
}

fn parts(path: &str) -> Vec<&str> {
    path.split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect()
}

fn literal_prefix(part: &str) -> &str {
    part.find(GLOBS).map_or(part, |at| &part[..at])
}

fn parts_may_match(a: &str, b: &str) -> bool {
    let has_glob = |p: &str| p.contains(GLOBS);
    if !has_glob(a) && !has_glob(b) {
        return a == b;
    }
    let (a, b) = (literal_prefix(a), literal_prefix(b));
    a.starts_with(b) || b.starts_with(a)
}

pub fn overlap(a: &str, b: &str) -> bool {
    for (x, y) in parts(a).into_iter().zip(parts(b)) {
        if x == "**" || y == "**" {
            return true;
        }
        if !parts_may_match(x, y) {
            return false;
        }
    }
    true
}
