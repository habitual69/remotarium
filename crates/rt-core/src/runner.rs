//! One rclone command as a process of its own, with its output as it appears.
use crate::cli::{Leash, Rclone};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin},
    sync::mpsc,
    time::timeout,
};

/// Longer lines are cut, so that odd output can't fill the memory.
pub const LONGEST: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// From the error stream, where rclone also writes its log.
    pub err: bool,
    pub text: String,
}

/// Ends with the app, and when dropped.
pub struct Run {
    child: Child,
    _leash: Leash,
    lines: mpsc::Receiver<Line>,
    last: String,
}

impl Run {
    /// `input` is all that the command can read. Must run inside tokio.
    pub fn start(
        rclone: &Rclone,
        args: &[String],
        input: Option<Vec<u8>>,
    ) -> std::io::Result<Self> {
        let (this, pipe) = Self::spawn(rclone, args, input.is_some())?;
        if let (Some(mut pipe), Some(input)) = (pipe, input) {
            tokio::spawn(async move {
                // A command that ends early does not read it all.
                let _ = pipe.write_all(&input).await;
            });
        }
        Ok(this)
    }

    /// With a pipe for the input. Dropping the pipe tells the command that this was all.
    pub fn fed(rclone: &Rclone, args: &[String]) -> std::io::Result<(Self, ChildStdin)> {
        let (this, pipe) = Self::spawn(rclone, args, true)?;
        let none = || std::io::Error::other("no input");
        Ok((this, pipe.ok_or_else(none)?))
    }

    fn spawn(
        rclone: &Rclone,
        args: &[String],
        reads: bool,
    ) -> std::io::Result<(Self, Option<ChildStdin>)> {
        let mut command = rclone.command();
        command.args(args);
        if reads {
            command.stdin(Stdio::piped());
        }
        let mut child = command.spawn()?;
        let leash = Leash::attach(&child)?;
        let (tx, lines) = mpsc::channel(1000);
        if let Some(out) = child.stdout.take() {
            tokio::spawn(read(out, false, tx.clone()));
        }
        if let Some(err) = child.stderr.take() {
            tokio::spawn(read(err, true, tx));
        }
        let pipe = child.stdin.take();
        let this = Self {
            child,
            _leash: leash,
            lines,
            last: String::new(),
        };
        Ok((this, pipe))
    }

    /// `None` when the command closed its output. Safe to cancel.
    pub async fn next(&mut self) -> Option<Line> {
        let line = self.lines.recv().await?;
        if line.err && !line.text.trim().is_empty() {
            self.last.clone_from(&line.text);
        }
        Some(line)
    }

    /// Lets rclone clean up where the system has a way to ask for it.
    pub async fn stop(&mut self) {
        #[cfg(unix)]
        if let Some(id) = self.child.id() {
            // SAFETY: only sends a signal to our own child, which was not collected yet.
            unsafe { libc::kill(id as libc::pid_t, libc::SIGINT) };
            // Unread output would keep it from ending.
            self.lines.close();
            if timeout(Duration::from_secs(5), self.child.wait())
                .await
                .is_ok()
            {
                return;
            }
        }
        let _ = self.child.kill().await;
    }

    /// Reads the rest, then says how it ended: nothing, or the last thing it complained about.
    pub async fn wait(mut self) -> Result<(), String> {
        while self.next().await.is_some() {}
        // Something that rclone started may hold the output open, or close it early.
        let status = timeout(Duration::from_secs(30), self.child.wait()).await;
        match status {
            Ok(Ok(s)) if s.success() => Ok(()),
            Ok(Ok(s)) if self.last.is_empty() => Err(format!("rclone ended with {s}")),
            Ok(Err(e)) => Err(e.to_string()),
            _ => Err(self.last),
        }
    }
}

async fn read(mut from: impl AsyncRead + Unpin, err: bool, to: mpsc::Sender<Line>) {
    let mut chunk = vec![0; 16 * 1024];
    let mut line = Vec::new();
    let mut cut = false;
    loop {
        let n = from.read(&mut chunk).await.unwrap_or(0);
        for &b in &chunk[..n] {
            if b != b'\n' {
                if line.len() < LONGEST {
                    line.push(b);
                } else {
                    cut = true;
                }
                continue;
            }
            if to.send(finish(&mut line, &mut cut, err)).await.is_err() {
                return;
            }
        }
        if n == 0 {
            if !line.is_empty() {
                let _ = to.send(finish(&mut line, &mut cut, err)).await;
            }
            return;
        }
    }
}

fn finish(line: &mut Vec<u8>, cut: &mut bool, err: bool) -> Line {
    let text = String::from_utf8_lossy(line);
    let mut text = plain(text.trim_end_matches('\r'));
    if std::mem::take(cut) {
        text.push('…');
    }
    line.clear();
    Line { err, text }
}

/// Without the codes that color text in a terminal.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.next_if_eq(&'[').is_some() {
            while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_removed() {
        assert_eq!(
            plain("\u{1b}[31mBisync\u{1b}[0m \u{1b}[1;32mok"),
            "Bisync ok"
        );
        assert_eq!(plain("a\u{1b}[3"), "a");
    }

    #[tokio::test]
    async fn endless_lines_are_cut() {
        let (tx, mut rx) = mpsc::channel(10);
        let long = [vec![b'x'; LONGEST * 3], b"\nshort\r\nlast".to_vec()].concat();
        read(&long[..], false, tx).await;
        let mut texts = vec![];
        while let Some(l) = rx.recv().await {
            texts.push(l.text);
        }
        assert_eq!(texts[0].chars().count(), LONGEST + 1);
        assert_eq!(texts[1..], ["short", "last"]);
    }
}
