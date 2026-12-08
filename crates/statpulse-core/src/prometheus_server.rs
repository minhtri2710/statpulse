use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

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
                        }
                    }
                }
            }
        }
    }
}

async fn handle_http_connection(mut stream: TcpStream) -> std::io::Result<()> {
    let mut buf = [0_u8; 4096];
    let n = stream.read(&mut buf).await?;
    if n == 0 {
        return Ok(());
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let first_line = req.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let path = target.split('?').next().unwrap_or(target);

    if method == "GET" && path == "/metrics" {
        let body = crate::mcp::format_prometheus_metrics();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; version=0.0.4; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).await?;
    } else {
        let body = "Not Found";
        let response = format!(
            "HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).await?;
    }
    stream.shutdown().await?;
    Ok(())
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
}
