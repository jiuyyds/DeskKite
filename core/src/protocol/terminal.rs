//! Portable WebSocket JSON protocol for the `/terminal` remote command channel.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalClientMsg {
    Input { data: String },
    Interrupt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalServerMsg {
    Ready { shell: String },
    Output { stream: String, data: String },
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn terminal_messages_round_trip() {
        for val in [
            json!({"type": "input", "data": "Get-Date\r\n"}),
            json!({"type": "interrupt"}),
        ] {
            let parsed: TerminalClientMsg = serde_json::from_value(val.clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), val);
        }

        for val in [
            json!({"type": "ready", "shell": "PowerShell"}),
            json!({"type": "output", "stream": "stdout", "data": "hello\r\n"}),
            json!({"type": "output", "stream": "stderr", "data": "^C\r\n"}),
            json!({"type": "error", "message": "auth rejected"}),
        ] {
            let parsed: TerminalServerMsg = serde_json::from_value(val.clone()).unwrap();
            assert_eq!(serde_json::to_value(parsed).unwrap(), val);
        }
    }
}
