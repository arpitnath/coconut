#[cfg(test)]
mod service_tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use warpui_core::r#async::executor::Background;

    use crate::{JsonRpcService, Transport};

    #[derive(Debug, Clone)]
    struct MockTransport {
        sent_messages: Arc<Mutex<Vec<String>>>,
        incoming_receiver: async_channel::Receiver<String>,
        incoming_sender: async_channel::Sender<String>,
    }

    impl MockTransport {
        fn new() -> Self {
            let (sender, receiver) = async_channel::unbounded();
            Self {
                sent_messages: Arc::new(Mutex::new(Vec::new())),
                incoming_receiver: receiver,
                incoming_sender: sender,
            }
        }

        fn send_incoming_message(&self, message: &str) {
            self.incoming_sender
                .try_send(message.to_string())
                .expect("Failed to send message");
        }
    }

    #[async_trait]
    impl Transport for MockTransport {
        async fn read(&self) -> anyhow::Result<String> {
            match self.incoming_receiver.recv().await {
                Ok(message) => Ok(message),
                Err(_) => Ok(String::new()), // Channel closed, simulate EOF
            }
        }

        async fn write(&self, message: &str) -> anyhow::Result<()> {
            self.sent_messages.lock().unwrap().push(message.to_string());
            Ok(())
        }

        async fn shutdown(&self, _timeout: std::time::Duration) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn test_json_rpc_service_creation() {
        let mock_transport = MockTransport::new();
        let _service =
            JsonRpcService::new(Box::new(mock_transport), Arc::new(Background::default()), 0);
        // Test passes if service creation doesn't panic
    }

    #[test]
    fn notifications_are_written_in_send_order() {
        let mock = MockTransport::new();
        let sent = mock.sent_messages.clone();
        let service = JsonRpcService::new(Box::new(mock), Arc::new(Background::default()), 0);
        for i in 0..200 {
            service
                .send_notification(format!("m{i}"), serde_json::Value::Null)
                .unwrap();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while sent.lock().unwrap().len() < 200 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let methods: Vec<String> = sent
            .lock()
            .unwrap()
            .iter()
            .map(|message| {
                let value: serde_json::Value = serde_json::from_str(message).unwrap();
                value["method"].as_str().unwrap().to_string()
            })
            .collect();
        let expected: Vec<String> = (0..200).map(|i| format!("m{i}")).collect();
        assert_eq!(methods, expected);
    }

    #[test]
    fn test_mock_transport_message_storage() {
        let mock_transport = MockTransport::new();
        mock_transport.send_incoming_message("test message");

        // The message should be in the channel, we can verify by trying to receive it
        futures::executor::block_on(async {
            let message = mock_transport.incoming_receiver.recv().await.unwrap();
            assert_eq!(message, "test message");
        });
    }

    #[test]
    fn responder_answers_server_request_and_falls_through_on_none() {
        use std::collections::HashMap;

        use futures::lock::Mutex as AsyncMutex;
        use serde_json::{Value, json};

        use super::super::{ServerRequestHandler, ServerRequestResponder};

        let mock = MockTransport::new();
        let sent = mock.sent_messages.clone();
        let transport: Arc<dyn Transport> = Arc::new(mock);
        let pending = AsyncMutex::new(HashMap::new());
        let subs = AsyncMutex::new(HashMap::new());
        let handler: Mutex<Option<ServerRequestHandler>> = Mutex::new(None);
        let responder: ServerRequestResponder = Arc::new(|method, params| match method {
            "workspace/configuration" => Some(Ok(json!([params["x"]]))),
            "fail" => Some(Err(anyhow::anyhow!("nope"))),
            _ => None,
        });
        let responder = Mutex::new(Some(responder));

        let messages = [
            r#"{"jsonrpc":"2.0","id":1,"method":"workspace/configuration","params":{"x":7}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"fail"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"other"}"#,
        ];
        futures::executor::block_on(async {
            for message in messages {
                JsonRpcService::handle_message(
                    &transport, message, &pending, &subs, &handler, &responder, -1,
                )
                .await
                .unwrap();
            }
        });

        let sent: Vec<Value> = sent
            .lock()
            .unwrap()
            .iter()
            .map(|m| serde_json::from_str(m).unwrap())
            .collect();
        assert_eq!(sent[0]["result"], json!([7]));
        assert_eq!(sent[1]["error"]["message"], json!("nope"));
        assert_eq!(sent[1]["error"]["code"], json!(-1));
        assert!(
            sent[2]["error"]["message"]
                .as_str()
                .unwrap()
                .contains("not implemented")
        );
    }
}
