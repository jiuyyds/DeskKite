use std::os::windows::process::CommandExt;
use std::process::Stdio;

use freedesk_core::protocol::terminal::{TerminalClientMsg, TerminalServerMsg};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use tracing::{info, warn};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn spawn_powershell_child() -> Result<tokio::process::Child, String> {
    let cwd = std::env::var("PUBLIC")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| r"C:\".to_string());

    Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "-",
        ])
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("failed to spawn PowerShell terminal: {e}"))
}

fn kill_process_tree(pid: u32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/T", "/PID", &pid.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Runs an authenticated, lightweight, UTF-8 PowerShell remote command terminal over `/terminal`.
pub async fn run_terminal_session<S>(ws_stream: WebSocketStream<S>) -> Result<(), String>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut ws_sink, mut ws_source) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::channel::<TerminalServerMsg>(128);

    let send_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let Ok(payload) = serde_json::to_string(&msg) else {
                break;
            };
            if ws_sink.send(Message::Text(payload.into())).await.is_err() {
                break;
            }
        }
        let _ = ws_sink.close().await;
    });

    let start_shell = |tx: mpsc::Sender<TerminalServerMsg>| -> Result<
        (
            tokio::process::Child,
            tokio::process::ChildStdin,
            tokio::task::JoinHandle<()>,
            tokio::task::JoinHandle<()>,
        ),
        String,
    > {
        let mut child = spawn_powershell_child()?;
        let stdin = child.stdin.take().ok_or("missing terminal stdin")?;
        let mut stdout = child.stdout.take().ok_or("missing terminal stdout")?;
        let mut stderr = child.stderr.take().ok_or("missing terminal stderr")?;

        let tx_out = tx.clone();
        let h_out = tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            loop {
                match stdout.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let text = String::from_utf8_lossy(&buf[..n]).to_string();
                        let msg = TerminalServerMsg::Output {
                            stream: "stdout".to_string(),
                            data: text,
                        };
                        if tx_out.send(msg).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

        let tx_err = tx;
        let h_err = tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let text = String::from_utf8_lossy(&buf[..n]).to_string();
                        let msg = TerminalServerMsg::Output {
                            stream: "stderr".to_string(),
                            data: text,
                        };
                        if tx_err.send(msg).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });

        Ok((child, stdin, h_out, h_err))
    };

    let (mut child, mut stdin, mut h_out, mut h_err) = start_shell(out_tx.clone())?;
    let init_utf8 = "chcp 65001 > $null; [Console]::InputEncoding=[Text.Encoding]::UTF8; [Console]::OutputEncoding=[Text.Encoding]::UTF8; $OutputEncoding=[Text.Encoding]::UTF8; Write-Output ('SteedDesk Remote PowerShell Ready @ ' + (Get-Location).Path)\r\n";
    let _ = stdin.write_all(init_utf8.as_bytes()).await;
    let _ = stdin.flush().await;

    let _ = out_tx
        .send(TerminalServerMsg::Ready {
            shell: "PowerShell".to_string(),
        })
        .await;
    info!("Remote PowerShell terminal session started");

    while let Some(incoming) = ws_source.next().await {
        match incoming {
            Ok(Message::Text(txt)) => {
                if let Ok(cmd) = serde_json::from_str::<TerminalClientMsg>(txt.as_ref()) {
                    match cmd {
                        TerminalClientMsg::Input { data } => {
                            if let Err(e) = stdin.write_all(data.as_bytes()).await {
                                warn!("terminal stdin write failed: {e}");
                                break;
                            }
                            let _ = stdin.flush().await;
                        }
                        TerminalClientMsg::Interrupt => {
                            if let Some(pid) = child.id() {
                                kill_process_tree(pid);
                            }
                            h_out.abort();
                            h_err.abort();
                            let _ = child.kill().await;
                            match start_shell(out_tx.clone()) {
                                Ok((c, s, ho, he)) => {
                                    child = c;
                                    stdin = s;
                                    h_out = ho;
                                    h_err = he;
                                    let _ = stdin.write_all(init_utf8.as_bytes()).await;
                                    let _ = stdin.flush().await;
                                    let _ = out_tx
                                        .send(TerminalServerMsg::Output {
                                            stream: "stderr".to_string(),
                                            data: "\r\n^C (会话已中断并重置)\r\n".to_string(),
                                        })
                                        .await;
                                }
                                Err(e) => {
                                    warn!("failed to respawn terminal after interrupt: {e}");
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            _ => {}
        }
    }

    if let Some(pid) = child.id() {
        kill_process_tree(pid);
    }
    let _ = child.kill().await;
    h_out.abort();
    h_err.abort();
    send_task.abort();
    info!("Remote PowerShell terminal session closed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn spawns_utf8_powershell_and_captures_output() {
        let mut child = spawn_powershell_child().expect("spawn powershell");
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();

        stdin
            .write_all(b"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Write-Output 'STEEDDESK_TERM_OK_\xE6\xB5\x8B\xE8\xAF\x95'; exit\r\n")
            .await
            .unwrap();
        stdin.flush().await.unwrap();
        drop(stdin);

        let mut output = Vec::new();
        stdout.read_to_end(&mut output).await.unwrap();
        let text = String::from_utf8_lossy(&output);
        assert!(
            text.contains("STEEDDESK_TERM_OK_"),
            "unexpected terminal output: {text:?}"
        );
    }
}
