//! Stands between aria2 and a server that gets cookies or a login. aria2 would repeat those
//! after every redirect, also to another site, and would save a sign-in page as the file.
use super::look::{self, Found, LookError, Rest};
use crate::proxy::Proxy;
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE};
use std::{io, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::{AbortHandle, JoinSet},
    time::{sleep, timeout},
};

const MOST_HEAD: u64 = 16 << 10;

struct Way {
    /// Known only to aria2, so that no other program gets the file.
    path: String,
    found: Found,
    proxy: Proxy,
}

/// One file at an address of this computer. Ends when dropped.
pub struct Relay {
    pub url: String,
    task: AbortHandle,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Relay {
    pub async fn start(found: Found, proxy: Proxy) -> io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let path = format!("/{}", super::random()?);
        let url = format!("http://{}{path}", listener.local_addr()?);
        let way = Arc::new(Way { path, found, proxy });
        let task = tokio::spawn(async move {
            // Dropped with this task, which ends every connection.
            let mut open = JoinSet::new();
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        let way = way.clone();
                        open.spawn(async move { way.answer(stream).await });
                    }
                    Err(_) => sleep(Duration::from_millis(100)).await,
                }
                while open.try_join_next().is_some() {}
            }
        });
        let task = task.abort_handle();
        Ok(Self { url, task })
    }
}

/// The path and the range of a request.
type Asked = (String, Option<(u64, Option<u64>)>);

async fn read(stream: &mut BufReader<TcpStream>) -> Option<Asked> {
    let mut head = stream.take(MOST_HEAD);
    let mut line = String::new();
    head.read_line(&mut line).await.ok()?;
    let path = line.strip_prefix("GET ")?.split(' ').next()?.to_owned();
    let mut range = None;
    loop {
        line.clear();
        if head.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            return Some((path, range));
        }
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("range") {
            let (from, to) = value.trim().strip_prefix("bytes=")?.split_once('-')?;
            range = Some((from.parse().ok()?, to.parse().ok()));
        }
    }
}

impl Way {
    /// Whatever goes wrong here ends the connection too early, and aria2 tries again.
    async fn answer(&self, stream: TcpStream) -> Option<()> {
        let mut stream = BufReader::new(stream);
        let asked = timeout(Duration::from_secs(30), read(&mut stream)).await;
        let (path, range) = asked.ok()??;
        if path != self.path {
            return refuse(&mut stream, 404).await;
        }
        let found = &self.found;
        let rest = range.map(|(from, to)| Rest {
            from,
            to,
            tag: &found.tag,
        });
        let opened = look::open(&found.url, &found.browser, &self.proxy, rest).await;
        let mut reply = match opened {
            Ok((now, r)) if now.size == found.size && now.tag == found.tag => r,
            Ok(_) => return refuse(&mut stream, 409).await,
            Err(e) => {
                let status = match e {
                    // aria2 tells this one apart, and the person is asked to sign in.
                    LookError::Page => 401,
                    LookError::Refused(n) | LookError::Missing(n) => n,
                    LookError::Server(n) if n >= 400 => n,
                    LookError::Address(_) => 409,
                    LookError::Server(_) | LookError::Endless => 502,
                    LookError::Network(_) => 503,
                };
                return refuse(&mut stream, status).await;
            }
        };
        let mut head = match range {
            Some(_) => "HTTP/1.1 206 Partial Content\r\n".to_owned(),
            None => "HTTP/1.1 200 OK\r\n".to_owned(),
        };
        let copied = |name| reply.headers().get(name)?.to_str().ok();
        if range.is_some() {
            head += &format!("Content-Range: {}\r\n", copied(CONTENT_RANGE)?);
        }
        let length = match range {
            Some(_) => copied(CONTENT_LENGTH).map(str::to_owned),
            None => found.size.map(|n| n.to_string()),
        };
        // Without a length, only this tells aria2 an end from a broken connection.
        let pieces = length.is_none();
        head += &match length {
            Some(n) => format!("Content-Length: {n}\r\n"),
            None => "Transfer-Encoding: chunked\r\n".into(),
        };
        if found.resumable {
            head += "Accept-Ranges: bytes\r\n";
        }
        head += "Connection: close\r\n\r\n";
        stream.write_all(head.as_bytes()).await.ok()?;
        while let Some(piece) = reply.chunk().await.ok()? {
            if piece.is_empty() {
                continue;
            }
            if pieces {
                let size = format!("{:x}\r\n", piece.len());
                stream.write_all(size.as_bytes()).await.ok()?;
            }
            stream.write_all(&piece).await.ok()?;
            if pieces {
                stream.write_all(b"\r\n").await.ok()?;
            }
        }
        if pieces {
            stream.write_all(b"0\r\n\r\n").await.ok()?;
        }
        end(&mut stream).await
    }
}

async fn refuse(stream: &mut BufReader<TcpStream>, status: u16) -> Option<()> {
    let head = format!("HTTP/1.1 {status} No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).await.ok()?;
    end(stream).await
}

async fn end(stream: &mut BufReader<TcpStream>) -> Option<()> {
    stream.shutdown().await.ok()?;
    // Windows drops what was not read yet when this side closes first.
    let _ = timeout(Duration::from_secs(30), stream.read(&mut [0; 64])).await;
    Some(())
}
