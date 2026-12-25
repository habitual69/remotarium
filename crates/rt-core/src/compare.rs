//! Whether two places hold the same files, without changing either.
use crate::{cli::Rclone, live::Live, runner::Run};
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
pub enum How {
    /// Sizes and checksums. Contents too, if they are downloaded.
    Files { download: bool },
    /// The second place is an encrypted copy of the first.
    Crypt,
    /// The first place is a file with checksums of this kind.
    Sums(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Compare {
    pub how: How,
    pub one: String,
    pub two: String,
    /// Don't mention files that are only in the second place.
    pub one_way: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Differs,
    OnlyInOne,
    OnlyInTwo,
    /// It could not be read.
    Failed,
}

#[derive(Debug, Default)]
pub struct Comparison {
    /// Everything but the files that are the same.
    pub found: Vec<(What, String)>,
    pub same: usize,
    /// What went wrong. If there is anything, the lists are not complete.
    pub problems: Vec<String>,
    pub done: bool,
    /// rclone said how many differences there are, which it does at the very end.
    pub counted: bool,
}

#[derive(Deserialize)]
struct Log {
    level: String,
    msg: String,
    #[serde(default)]
    object: String,
}

/// What rclone also reports as errors, although it is the answer to the question.
fn is_answer(message: &str) -> bool {
    // Such as "sizes differ", "contents differ" and "md5 differ".
    message.ends_with(" differ")
        || message.starts_with("file not in ")
        || message.starts_with("sum not found")
}

impl Compare {
    fn args(&self) -> Vec<String> {
        let mut all: Vec<String> = match &self.how {
            How::Files { .. } => vec!["check".into()],
            How::Crypt => vec!["cryptcheck".into()],
            How::Sums(_) => vec!["checksum".into()],
        };
        all.extend(["--combined=-".into(), "--use-json-log".into()]);
        if self.how == (How::Files { download: true }) {
            all.push("--download".into());
        }
        if self.one_way {
            all.push("--one-way".into());
        }
        all.push("--".into());
        if let How::Sums(kind) = &self.how {
            all.push(kind.clone());
        }
        all.extend([self.one.clone(), self.two.clone()]);
        all
    }

    /// Must run inside tokio.
    pub fn start(self, rclone: Rclone) -> Live<Comparison> {
        Live::start(Comparison::default(), move |out| async move {
            let work = async {
                // For rclone, a folder that is not there is just empty.
                for place in [&self.one, &self.two] {
                    exists(&rclone, place).await?;
                }
                let mut run = Run::start(&rclone, &self.args(), None).map_err(|e| e.to_string())?;
                while let Some(line) = run.next().await {
                    out.update(|c| match line.err {
                        true => c.log(&line.text),
                        false => c.line(&line.text),
                    });
                }
                run.wait().await
            };
            let end = work.await;
            out.update(|c| c.end(end));
        })
    }
}

impl Comparison {
    fn end(&mut self, end: Result<(), String>) {
        self.done = true;
        if let Err(e) = end
            && !self.counted
            && self.problems.is_empty()
        {
            self.problems.push(message(&e));
        }
    }

    fn line(&mut self, line: &str) {
        let Some((sign, path)) = line.split_at_checked(2) else {
            return;
        };
        let what = match sign {
            "= " => {
                self.same += 1;
                return;
            }
            "* " => What::Differs,
            "+ " => What::OnlyInOne,
            "- " => What::OnlyInTwo,
            "! " => What::Failed,
            _ => return,
        };
        self.found.push((what, path.into()));
    }

    fn log(&mut self, line: &str) {
        const MOST: usize = 200;
        let Ok(log) = serde_json::from_str::<Log>(line) else {
            return;
        };
        self.counted |= log.msg.ends_with(" differences found");
        let answer = is_answer(&log.msg);
        let unread = log.msg.starts_with("improperly formatted");
        let bad = log.level == "error" || log.level == "critical";
        if (bad && !answer || unread) && self.problems.len() < MOST {
            self.problems.push(match log.object.as_str() {
                "" => log.msg,
                name => format!("{name}: {}", log.msg),
            });
        }
    }
}

fn message(line: &str) -> String {
    serde_json::from_str::<Log>(line).map_or_else(|_| line.to_owned(), |l| l.msg)
}

async fn exists(rclone: &Rclone, place: &str) -> Result<(), String> {
    let args = ["lsjson", "--stat", "--use-json-log", "--", place].map(str::to_owned);
    let run = Run::start(rclone, &args, None).map_err(|e| e.to_string())?;
    let end = run.wait().await;
    end.map_err(|e| format!("{place}: {}", message(&e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_that_breaks_off_is_not_complete() {
        let log = r#"{"level":"notice","msg":"1 differences found"}"#;
        for (whole, problems) in [(true, 0), (false, 1)] {
            let mut c = Comparison::default();
            c.line("* a.txt");
            if whole {
                c.log(log);
            }
            c.end(Err("rclone stopped".into()));
            assert_eq!((c.done, c.problems.len()), (true, problems));
        }
    }
}
