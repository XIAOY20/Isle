// SPDX-License-Identifier: GPL-3.0-only
// General-purpose command line taskbar appearance utility for Windows x64.
#[allow(dead_code, unused_imports)]
mod taskbar;
use std::{
    io::{self, BufRead, Write},
    sync::mpsc::{channel, RecvTimeoutError},
    time::{Duration, Instant},
};
fn parse(line: &str) -> Option<(u8, u8)> {
    let mut words = line.split_whitespace();
    let mode = match words.next()? {
        "clear" => 1,
        "blur" => 2,
        "off" if words.next().is_none() => return Some((0, 0)),
        _ => return None,
    };
    let v = words.next()?.parse::<u8>().ok()?;
    (v <= 100 && words.next().is_none()).then_some((mode, v))
}
fn main() {
    if std::env::args_os().len() > 1 {
        println!("BarTool 1.0 (GPL-3.0)\nEnter clear 0..100, blur 0..100, off, or quit on stdin. EOF restores the taskbar.");
        return;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut bar = taskbar::Taskbar::new();
    let mut check = Instant::now();
    loop {
        let reply =
            match rx.recv_timeout(Duration::from_millis(if bar.pending() { 50 } else { 250 })) {
                Ok(line) if line.trim() == "quit" => break,
                Ok(line) => match parse(&line) {
                    Some((mode, tint)) => Some(bar.set(mode, tint)),
                    None => Some(Err("Expected clear/blur 0..100, off, or quit".into())),
                },
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    let status = bar.poll();
                    if check.elapsed() >= Duration::from_secs(2) {
                        check = Instant::now();
                        bar.conflict_change().or(status)
                    } else {
                        status
                    }
                }
            };
        if let Some(result) = reply {
            if result.is_ok() && bar.pending() {
                continue;
            }
            let text = result
                .err()
                .map(|message| format!("error {message}"))
                .unwrap_or_else(|| "ok".into());
            if writeln!(io::stdout(), "{text}").is_err() {
                break;
            }
        }
    }
    bar.restore();
    let deadline = Instant::now() + Duration::from_millis(500);
    while bar.pending() && Instant::now() < deadline {
        let _ = bar.poll();
        std::thread::sleep(Duration::from_millis(10));
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn commands() {
        assert_eq!(super::parse("clear 0"), Some((1, 0)));
        assert_eq!(super::parse("blur 100"), Some((2, 100)));
        assert_eq!(super::parse("blur 101"), None);
        assert_eq!(super::parse("off extra"), None);
        assert_eq!(super::parse("launch test"), None);
    }
}
