use std::time::Duration;

use freedesk_windows_ipc::{IpcRequest, IpcResponse, NAMED_PIPE_PATH};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ClientOptions;

pub async fn send_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    let connect_fut = async {
        // Retry ERROR_PIPE_BUSY (231) briefly when concurrent IPC callers (e.g. 2.5s status poll +
        // 15s device refresh + viewer commands) hit the single named pipe at the same millisecond.
        let mut attempts = 0u32;
        let client = loop {
            match ClientOptions::new().open(NAMED_PIPE_PATH) {
                Ok(c) => break c,
                Err(e) if e.raw_os_error() == Some(231) && attempts < 30 => {
                    attempts += 1;
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(e) => return Err(format!("daemon pipe unavailable: {e}")),
            }
        };

        let (reader, mut writer) = tokio::io::split(client);
        let mut payload =
            serde_json::to_string(req).map_err(|e| format!("serialize ipc request: {e}"))?;
        payload.push('\n');

        writer
            .write_all(payload.as_bytes())
            .await
            .map_err(|e| format!("write pipe failed: {e}"))?;

        let mut lines = BufReader::new(reader).lines();
        let line = lines
            .next_line()
            .await
            .map_err(|e| format!("read pipe failed: {e}"))?
            .ok_or_else(|| "daemon closed pipe unexpectedly".to_string())?;

        serde_json::from_str::<IpcResponse>(&line)
            .map_err(|e| format!("invalid ipc response: {e}"))
    };

    tokio::time::timeout(Duration::from_millis(4000), connect_fut)
        .await
        .map_err(|_| "daemon pipe request timed out".to_string())?
}
