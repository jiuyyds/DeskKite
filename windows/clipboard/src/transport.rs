use crate::MAX_IMAGE_PNG_BYTES;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

pub fn clipboard_config() -> WebSocketConfig {
    // A PNG frame has a type byte, one length byte and up to 255 bytes of ID.
    WebSocketConfig::default().max_frame_size(Some(MAX_IMAGE_PNG_BYTES + 2 + 255))
}

/// The Windows host multiplexes several channels on one port. Tungstenite
/// needs the frame limit before the handshake callback. Read exactly the
/// route prefix even across TCP segments and replay it for the real parser.
/// Authentication still runs on the complete request in the daemon.
pub async fn prepare_socket(
    stream: TcpStream,
) -> std::io::Result<(impl AsyncRead + AsyncWrite + Unpin, Option<WebSocketConfig>)> {
    const CLIPBOARD: &[u8] = b"GET /clipboard?";
    let (mut reader, writer) = stream.into_split();
    let mut prefix = [0; CLIPBOARD.len()];
    reader.read_exact(&mut prefix).await?;
    let config = (prefix == CLIPBOARD).then(clipboard_config);
    let input = std::io::Cursor::new(prefix).chain(reader);
    Ok((tokio::io::join(input, writer), config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn only_clipboard_accepts_a_full_png_frame_and_preserves_the_request() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        for path in ["/stream", "/terminal", "/clipboard-other", "/clipboard"] {
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
            let (server, _) = listener.accept().await.unwrap();
            let request = format!("GET {path}?secret=test HTTP/1.1\r\n\r\n");
            let (result, _) = tokio::join!(prepare_socket(server), async {
                client.write_all(&request.as_bytes()[..6]).await.unwrap();
                tokio::task::yield_now().await;
                client.write_all(&request.as_bytes()[6..]).await.unwrap();
            });
            let (mut socket, config) = result.unwrap();
            let mut read = vec![0; request.len()];
            socket.read_exact(&mut read).await.unwrap();
            assert_eq!(read, request.as_bytes());
            if path == "/clipboard" {
                let max = config.unwrap_or_default().max_frame_size.unwrap();
                assert!(max >= MAX_IMAGE_PNG_BYTES + 2 + 255);
            } else {
                assert!(config.is_none());
            }
        }
    }
}
