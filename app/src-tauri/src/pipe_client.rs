use std::time::Duration;

use freedesk_core::ipc::{IpcRequest, IpcResponse};
use freedesk_core::NAMED_PIPE_PATH;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ClientOptions;

pub async fn send_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    let connect_fut = async {
        let client = ClientOptions::new()
            .open(NAMED_PIPE_PATH)
            .map_err(|e| format!("daemon pipe unavailable: {e}"))?;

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

    tokio::time::timeout(Duration::from_millis(2500), connect_fut)
        .await
        .map_err(|_| "daemon pipe request timed out".to_string())?
}
