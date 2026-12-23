use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

const IO_TIMEOUT: Duration = Duration::from_secs(5);
// Collection blocks, so it runs off the async workers, one scrape at a time.
static COLLECTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub struct PrometheusServerManager {
    tx: watch::Sender<(bool, u16)>,
}

impl PrometheusServerManager {
    pub fn new(enabled: bool, port: u16, handle: &tokio::runtime::Handle) -> Self {
        let (tx, rx) = watch::channel((enabled, port));
        handle.spawn(run_prometheus_loop(rx));
        Self { tx }
    }

    pub fn update(&self, enabled: bool, port: u16) {
        let _ = self.tx.send((enabled, port));
    }
}

async fn run_prometheus_loop(mut rx: watch::Receiver<(bool, u16)>) {
    loop {
        let (enabled, port) = *rx.borrow_and_update();
        if !enabled {
            if rx.changed().await.is_err() {
                break;
            }
            continue;
        }

        let listener = match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(err) => {
                eprintln!("[prometheus] failed to bind 127.0.0.1:{port}: {err}");
                if rx.changed().await.is_err() {
                    break;
                }
                continue;
            }
        };

        loop {
            tokio::select! {
                changed = rx.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    break;
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, _)) => {
                            tokio::spawn(async move {
                                let _ = handle_http_connection(stream).await;
                            });
                        }
                        Err(err) => {
                            eprintln!("[prometheus] accept error: {err}");
                            // A persistent error such as EMFILE would otherwise spin.
                            tokio::time::sleep(Duration::from_millis(200)).await;
                        }
                    }
                }
            }
        }
    }
}

async fn handle_http_connection(mut stream: TcpStream) -> std::io::Result<()> {
    let mut buf = [0_u8; 4096];
    let mut len = 0;
    let read_head = async {
        while len < buf.len() && !buf[..len].windows(4).any(|end| end == b"\r\n\r\n") {
            match stream.read(&mut buf[len..]).await? {
                0 => break,
                n => len += n,
            }
        }
        std::io::Result::Ok(())
    };
    tokio::time::timeout(IO_TIMEOUT, read_head).await??;
    if len == 0 {
        return Ok(());
    }
    let req = String::from_utf8_lossy(&buf[..len]);
    let first_line = req.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let path = target.split('?').next().unwrap_or(target);

    let response = if method == "GET" && path == "/metrics" {
        let body = {
            let _one_at_a_time = COLLECTING.lock().await;
            tokio::task::spawn_blocking(crate::mcp::format_prometheus_metrics)
                .await
                .map_err(std::io::Error::other)?
        };
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; version=0.0.4; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
    } else {
        let body = "Not Found";
        format!(
            "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
    };
    let write = async {
        stream.write_all(response.as_bytes()).await?;
        stream.shutdown().await
    };
    tokio::time::timeout(IO_TIMEOUT, write).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn prometheus_http_serves_metrics_on_loopback() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await {
                handle_http_connection(stream).await.unwrap();
            }
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(b"GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.contains("text/plain; version=0.0.4"));
        assert!(resp.contains("statpulse_"));
        server.await.unwrap();
    }

    async fn serve_on_ephemeral_port() -> std::net::SocketAddr {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(handle_http_connection(stream));
            }
        });
        addr
    }

    async fn response_to(mut client: TcpStream, request: &[u8]) -> String {
        client.write_all(request).await.unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).await.unwrap();
        resp
    }

    #[tokio::test]
    async fn silent_and_slow_clients_do_not_stop_another_scrape() {
        let addr = serve_on_ephemeral_port().await;
        let _silent = TcpStream::connect(addr).await.unwrap();
        let mut slow = TcpStream::connect(addr).await.unwrap();
        slow.write_all(b"GET /met").await.unwrap();

        let client = TcpStream::connect(addr).await.unwrap();
        let resp = response_to(client, b"GET /metrics HTTP/1.1\r\n\r\n").await;
        assert!(resp.starts_with("HTTP/1.1 200 OK"));

        // The slow client's request arrives in two pieces and is still served.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let resp = response_to(slow, b"rics HTTP/1.1\r\n\r\n").await;
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    }

    #[tokio::test]
    async fn silent_client_is_disconnected() {
        let addr = serve_on_ephemeral_port().await;
        let mut silent = TcpStream::connect(addr).await.unwrap();
        let mut resp = Vec::new();
        tokio::time::timeout(IO_TIMEOUT * 2, silent.read_to_end(&mut resp))
            .await
            .expect("the server must close an idle connection")
            .unwrap();
        assert!(resp.is_empty());
    }
}
