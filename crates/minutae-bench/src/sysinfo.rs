//! Best-effort OS and CPU description for bench records. Never fails.

use std::process::Command;

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

/// e.g. `"macos 15.2 aarch64"`.
pub fn os() -> String {
    let version = if cfg!(target_os = "macos") {
        run("sw_vers", &["-productVersion"])
    } else if cfg!(target_os = "linux") {
        std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                    .map(|v| v.trim_matches('"').to_string())
            })
    } else if cfg!(windows) {
        run("cmd", &["/C", "ver"])
    } else {
        None
    };
    let mut s = std::env::consts::OS.to_string();
    if let Some(v) = version {
        s.push(' ');
        s.push_str(&v);
    }
    s.push(' ');
    s.push_str(std::env::consts::ARCH);
    s
}

/// CPU model and logical core count, e.g. `"Apple M2 Pro (12 threads)"`.
pub fn cpu() -> String {
    let name = if cfg!(target_os = "macos") {
        run("sysctl", &["-n", "machdep.cpu.brand_string"])
    } else if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_string())
        })
    } else {
        std::env::var("PROCESSOR_IDENTIFIER").ok()
    }
    .unwrap_or_else(|| "unknown cpu".to_string());
    match std::thread::available_parallelism() {
        Ok(n) => format!("{name} ({n} threads)"),
        Err(_) => name,
    }
}
