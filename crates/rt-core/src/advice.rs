//! rclone's messages in words that help.

/// Error text as a sentence.
pub fn sentence(text: &str) -> String {
    let mut c = text.trim().chars();
    let Some(first) = c.next() else {
        return String::new();
    };
    let mut out: String = if text.trim().starts_with("rclone") {
        text.trim().to_owned() // Always written in lower case.
    } else {
        first.to_uppercase().chain(c).collect()
    };
    if !out.ends_with(['.', '!', '?', '…']) {
        out.push('.');
    }
    out
}

/// What to do about a common rclone error. `None` if the raw message must speak for itself.
pub fn advice(raw: &str) -> Option<&'static str> {
    let text = raw.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    Some(if has(&["couldn't connect ssh: dial tcp 127.0.0.1"]) {
        "The other computer isn't connected. If it runs Remotarium, start it there, then try again."
    } else if has(&[
        "no such host",
        "dial tcp",
        "network is unreachable",
        "i/o timeout",
    ]) {
        "The service can't be reached. Check your internet connection, then try again."
    } else if has(&[
        "invalid_grant",
        "token expired",
        "expired token",
        "couldn't fetch token",
        "empty token",
    ]) {
        "Your sign-in is no longer valid. Edit this remote and sign in again."
    } else if has(&[
        "quota",
        "no space left",
        "not enough space",
        "insufficient storage",
        "insufficient space",
    ]) {
        "The destination is out of space. Free some up, then retry."
    } else if has(&["rate limit", "too many requests", "ratelimit"]) {
        "The service is limiting how fast it can be used. Wait a few minutes, then retry."
    } else if has(&[
        "access is denied",
        "permission denied",
        "forbidden",
        "insufficient permissions",
    ]) {
        "You don't have permission to do this here."
    } else if has(&["directory not found", "object not found", "file not found"]) {
        "It is no longer there. It may have been moved, renamed or deleted."
    } else if has(&["lost contact with rclone", "rclone is not running"]) {
        "rclone stopped and is being restarted. Refresh to see whether the change was made."
    } else {
        return None;
    })
}
