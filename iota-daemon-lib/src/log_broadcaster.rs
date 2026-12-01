use crate::log_buffer::LogBuffer;
use iota_ipc::LogEntry;
use iota_logger::subscribe;
use iota_state::UiLogEntry;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

pub fn spawn(buffer: Arc<Mutex<LogBuffer>>) {
    if let Some(logs) = subscribe() {
        tokio::spawn(forward_logs(logs, buffer));
    }
}

async fn forward_logs(mut logs: broadcast::Receiver<UiLogEntry>, buffer: Arc<Mutex<LogBuffer>>) {
    loop {
        match logs.recv().await {
            Ok(entry) => {
                if let Ok(mut buffer) = buffer.lock() {
                    buffer.push(LogEntry {
                        timestamp_ms: entry.timestamp_ms,
                        sender: entry.sender,
                        message: entry.message,
                        is_error: entry.is_error,
                    });
                }
            }
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lag_keeps_the_latest_log_entries() {
        let (logs_tx, logs_rx) = broadcast::channel(2);
        let buffer = Arc::new(Mutex::new(LogBuffer::new(8)));
        for index in 0..4 {
            let _ = logs_tx.send(UiLogEntry {
                timestamp_ms: index,
                sender: "Client".into(),
                message: index.to_string(),
                is_error: false,
            });
        }
        drop(logs_tx);
        forward_logs(logs_rx, buffer.clone()).await;
        let entries = buffer.lock().unwrap().recent(4);
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.timestamp_ms)
                .collect::<Vec<_>>(),
            [2, 3],
        );
    }
}
