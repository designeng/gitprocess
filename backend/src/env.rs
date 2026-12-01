//! macOS GUI apps (Finder, Dock) start with a bare PATH like /usr/bin:/bin,
//! so `claude`, `gh`, `cargo` and `npm` aren't found. Borrow PATH from the user's
//! login shell and add the usual install locations.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn fix_path() {
    let mut parts: Vec<String> = Vec::new();
    let mut push = |p: String| {
        if !p.is_empty() && !parts.contains(&p) {
            parts.push(p);
        }
    };
    for p in std::env::var("PATH").unwrap_or_default().split(':') {
        push(p.to_string());
    }
    if let Some(p) = login_shell_path() {
        for p in p.split(':') {
            push(p.to_string());
        }
    }
    if let Some(home) = dirs::home_dir() {
        for d in [".local/bin", ".cargo/bin", ".bun/bin", ".volta/bin", ".npm-global/bin"] {
            push(home.join(d).to_string_lossy().into_owned());
        }
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
        push(d.to_string());
    }
    // SAFETY: called at startup before other threads read the environment.
    unsafe { std::env::set_var("PATH", parts.join(":")) };
}

/// `env` prints PATH colon-separated whatever the shell (zsh, bash, fish).
fn login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", "/usr/bin/env"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A shell rc that waits for input must not hang app startup.
    let deadline = Instant::now() + Duration::from_secs(4);
    while child.try_wait().ok()?.is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    out
        .lines()
        .find_map(|l| l.strip_prefix("PATH=").map(String::from))
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_login_path() {
        let p = super::login_shell_path().expect("login shell PATH");
        assert!(p.contains("/usr/bin"), "{p}");
    }
}
