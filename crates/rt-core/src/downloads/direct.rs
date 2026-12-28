//! From a server straight to a remote, without a copy on this computer.
use super::{
    DownloadId, Downloads,
    browser::Browser,
    look::{self, LookError, Rest},
};
use crate::{location::Location, proxy::Proxy, runner::Run};
use rt_rc::{Client, RcError};
use serde_json::json;
use std::time::{Duration, Instant};
use tokio::{io::AsyncWriteExt, sync::watch, time::sleep};

const TRIES: u32 = 5;

pub struct Direct<'a> {
    pub all: &'a Downloads,
    pub id: DownloadId,
    pub proxy: &'a Proxy,
    pub url: &'a str,
    pub browser: &'a Browser,
    pub to: &'a Location,
    /// For the upload, as rclone takes it.
    pub limit: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum End {
    Look(LookError),
    Failed(String),
    Stopped,
}

/// Something that is known along the way.
pub enum News {
    Begins {
        /// What it is called at the destination until it is complete.
        target: String,
        name: String,
        size: Option<i64>,
    },
    /// Bytes so far, and bytes a second.
    Sent(i64, f64),
}

/// Recognized later as ours, whatever became of the app meanwhile.
fn part_name() -> std::io::Result<String> {
    Ok(format!("remotarium-{}.part", super::random()?))
}
fn is_part(name: &str) -> bool {
    let random = name.strip_prefix("remotarium-");
    let random = random.and_then(|n| n.strip_suffix(".part"));
    random.is_some_and(|n| n.len() == 16 && n.chars().all(|c| c.is_ascii_hexdigit()))
}

impl Direct<'_> {
    /// Gives the name and the number of bytes. If it fails, a part of the file may be at the destination.
    pub async fn run(
        &self,
        mut stop: watch::Receiver<bool>,
        news: impl Fn(News),
    ) -> Result<(String, i64), End> {
        let client = &self.all.0.client;
        let opened = tokio::select! {
            r = look::open(self.url, self.browser, self.proxy, None) => r.map_err(End::Look)?,
            _ = stop.wait_for(|s| *s) => return Err(End::Stopped),
        };
        let (found, mut reply) = opened;
        let odd = |e: RcError| End::Failed(e.to_string());
        // Where a file can be renamed, it gets its name once it is complete. Other services
        // show no file before all of it is there.
        let info = client.info(&self.to.fs).await.map_err(odd)?;
        let renames = info.features.get("Move") == Some(&true);
        let (target, name) = if renames {
            let part = part_name().map_err(|e| End::Failed(e.to_string()))?;
            (part, found.name.clone())
        } else {
            let name = self.all.reserve(self.id, self.to, &found.name, false).await;
            let name = name.map_err(odd)?;
            (name.clone(), name)
        };
        let at = self.to.join(&target);
        news(News::Begins {
            target,
            name: name.clone(),
            size: found.size,
        });

        let mut args = vec!["rcat".to_owned()];
        if let Some(n) = found.size {
            args.extend(["--size".into(), n.to_string()]);
        }
        args.extend(["--".into(), at.full()]);
        let mut rclone = self.all.0.rclone.clone();
        if let Some(rate) = &self.limit {
            rclone.env.push(("RCLONE_BWLIMIT".into(), rate.clone()));
        }
        let run = Run::fed(&rclone, &args);
        let (mut run, mut pipe) = run.map_err(|e| End::Failed(e.to_string()))?;

        let (mut sent, mut tries) = (0_i64, 0);
        let mut since = (Instant::now(), 0_i64);
        let end = 'all: loop {
            let chunk = tokio::select! {
                c = reply.chunk() => c,
                _ = stop.wait_for(|s| *s) => break Err(End::Stopped),
            };
            let why = match chunk {
                Ok(Some(chunk)) => {
                    let written = tokio::select! {
                        w = pipe.write_all(&chunk) => w,
                        _ = stop.wait_for(|s| *s) => break Err(End::Stopped),
                    };
                    if written.is_err() {
                        // rclone gave up, and says why.
                        break Err(End::Failed(String::new()));
                    }
                    (sent, tries) = (sent + chunk.len() as i64, 0);
                    let time = since.0.elapsed().as_secs_f64();
                    if time >= 0.5 {
                        news(News::Sent(sent, (sent - since.1) as f64 / time));
                        since = (Instant::now(), sent);
                    }
                    continue;
                }
                Ok(None) if found.size.is_none_or(|n| n == sent) => break Ok(()),
                Ok(None) => "the server closed the connection".to_owned(),
                Err(e) => crate::installer::cause(&e),
            };
            let mut why = format!("the connection broke: {why}");
            if !found.resumable || found.tag.is_empty() {
                break Err(End::Failed(why));
            }
            // Goes on with the rest of the same file.
            loop {
                if tries == TRIES {
                    break 'all Err(End::Failed(why));
                }
                tries += 1;
                news(News::Sent(sent, 0.0));
                let again = async {
                    sleep(Duration::from_millis(250 << tries)).await;
                    let rest = Rest {
                        from: sent as u64,
                        to: None,
                        tag: &found.tag,
                    };
                    look::open(self.url, self.browser, self.proxy, Some(rest)).await
                };
                let again = tokio::select! {
                    r = again => r,
                    _ = stop.wait_for(|s| *s) => break 'all Err(End::Stopped),
                };
                match again {
                    Ok((now, r)) if now.size == found.size => {
                        reply = r;
                        break;
                    }
                    Ok(_) => break 'all Err(End::Failed("the file changed meanwhile".into())),
                    Err(LookError::Network(e)) => why = format!("the connection broke: {e}"),
                    Err(LookError::Server(n)) => why = LookError::Server(n).to_string(),
                    Err(e) => break 'all Err(End::Failed(e.to_string())),
                }
            }
        };
        let end = match end {
            // Only now may rclone see the end of its input. It would take any earlier end for
            // the end of the file, and store the part as if it were everything.
            Ok(()) => {
                let _ = pipe.shutdown().await;
                drop(pipe);
                tokio::select! {
                    r = run.wait() => r.map_err(End::Failed),
                    _ = stop.wait_for(|s| *s) => Err(End::Stopped),
                }
            }
            Err(End::Failed(e)) if e.is_empty() => {
                drop(pipe);
                Err(End::Failed(run.wait().await.err().unwrap_or(e)))
            }
            Err(e) => {
                run.stop().await;
                drop(pipe);
                Err(e)
            }
        };
        // How much could be there, for whoever tidies up.
        news(News::Sent(sent, 0.0));
        end?;
        match client.stat(&at.fs, &at.path).await {
            // Some remotes don't know sizes.
            Ok(Some(e)) if e.size >= 0 && e.size != sent => {
                return Err(End::Failed("the file did not arrive whole".into()));
            }
            Ok(None) => return Err(End::Failed("the file did not arrive".into())),
            _ => {}
        }
        if !renames {
            return Ok((name, sent));
        }
        let name = self.name_it(&at, &name, sent).await.map_err(odd)?;
        Ok((name, sent))
    }

    /// Gives the complete file at `part` its name, or a similar one that is free.
    async fn name_it(&self, part: &Location, name: &str, size: i64) -> Result<String, RcError> {
        let client = &self.all.0.client;
        // Nobody else may take the name between these two calls.
        let _turn = self.all.0.naming.lock().await;
        let name = self.all.free_name(self.id, self.to, name, false).await?;
        let to = self.to.join(&name);
        let body = json!({ "srcFs": part.fs, "srcRemote": part.path,
                           "dstFs": to.fs, "dstRemote": to.path });
        if let Err(e) = client.raw("operations/movefile", body).await {
            // Only the answer may have been lost.
            let there = client.stat(&to.fs, &to.path).await;
            if !matches!(there, Ok(Some(f)) if f.size == size) {
                return Err(e);
            }
        }
        Ok(name)
    }
}

/// Removes the beginning of a file that this app was sending. `most` is how much of it could
/// be there: anything larger came from someone else, unless the name is one of ours.
pub(super) async fn discard(client: &Client, at: &Location, most: i64) -> Result<(), RcError> {
    let ours = is_part(at.name());
    match client.stat(&at.fs, &at.path).await {
        Ok(Some(e)) if !e.is_dir && (ours || (0..=most).contains(&e.size)) => {
            client.operate("deletefile", &at.fs, &at.path).await?;
            Ok(())
        }
        Ok(_) => Ok(()),
        // Neither the folder nor the remote may be there any more.
        Err(e)
            if ["not found", "didn't find section"]
                .iter()
                .any(|t| e.to_string().contains(t)) =>
        {
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// `name`, or `name (2)` and so on if something is there already, or `taken`.
pub(super) async fn free_name(
    client: &Client,
    to: &Location,
    name: &str,
    is_dir: bool,
    taken: impl Fn(&str) -> bool,
) -> Result<String, RcError> {
    let (stem, end) = match name.rsplit_once('.') {
        Some((s, e)) if !is_dir && !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    for n in 1.. {
        let name = match n {
            1 => name.to_owned(),
            n => format!("{stem} ({n}){end}"),
        };
        if taken(&name) {
            continue;
        }
        let at = to.join(&name);
        match client.stat(&at.fs, &at.path).await {
            Ok(Some(_)) => {}
            Ok(None) => return Ok(name),
            // The folder itself is not there yet.
            Err(e) if e.to_string().contains("not found") => return Ok(name),
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}
