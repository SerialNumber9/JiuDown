use std::{
    collections::HashSet,
    io::ErrorKind,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket, client::client_with_config, protocol::WebSocketConfig};

use super::proxy::Auth;

pub(super) enum Error {
    Deadline,
    Connection(String),
}

impl From<Error> for String {
    fn from(error: Error) -> Self {
        match error {
            Error::Deadline => "浏览器等待网页超过时限".to_owned(),
            Error::Connection(message) => message,
        }
    }
}

pub(super) struct Connection {
    socket: WebSocket<TcpStream>,
    next_id: u32,
    proxy_auth: Option<Auth>,
    auth_session: Option<String>,
    frame_sessions: HashSet<String>,
}

impl Connection {
    pub fn open(port: u16, path: &str, proxy_auth: Option<Auth>) -> Result<Self, String> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(3))
            .map_err(|err| err.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .map_err(|err| err.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(|err| err.to_string())?;
        let limits = WebSocketConfig::default()
            .max_message_size(Some(16 * 1024 * 1024))
            .max_frame_size(Some(16 * 1024 * 1024));
        let (socket, _) =
            client_with_config(format!("ws://127.0.0.1:{port}{path}"), stream, Some(limits))
                .map_err(|err| format!("无法连接本机浏览器控制通道：{err}"))?;
        Ok(Self {
            socket,
            next_id: 1,
            proxy_auth,
            auth_session: None,
            frame_sessions: HashSet::new(),
        })
    }

    pub fn enable_proxy_auth(&mut self, session: &str, deadline: Instant) -> Result<(), String> {
        if self.proxy_auth.is_some() {
            self.auth_session = Some(session.to_owned());
            self.call(
                Some(session),
                "Fetch.enable",
                json!({"handleAuthRequests": true}),
                deadline,
                |_| {},
            )?;
        }
        Ok(())
    }

    pub fn observe_frames(&mut self, session: &str, deadline: Instant) -> Result<(), String> {
        self.frame_sessions.insert(session.to_owned());
        self.call(
            Some(session),
            "Target.setAutoAttach",
            frame_options(),
            deadline,
            |_| {},
        )?;
        Ok(())
    }

    fn handle_target(&mut self, message: &Value) -> Result<(), Error> {
        if !message["sessionId"]
            .as_str()
            .is_some_and(|id| self.frame_sessions.contains(id))
        {
            return Ok(());
        }
        let params = &message["params"];
        let Some(frame) = params["sessionId"].as_str() else {
            return Ok(());
        };
        match message["method"].as_str() {
            Some("Target.attachedToTarget") => {
                if params["targetInfo"]["type"] == "iframe" && self.frame_sessions.len() < 64 {
                    self.frame_sessions.insert(frame.to_owned());
                    self.send(Some(frame), "Network.enable", json!({}))
                        .map_err(Error::Connection)?;
                    self.send(Some(frame), "Target.setAutoAttach", frame_options())
                        .map_err(Error::Connection)?;
                }
                if params["waitingForDebugger"] == true {
                    self.send(Some(frame), "Runtime.runIfWaitingForDebugger", json!({}))
                        .map_err(Error::Connection)?;
                }
            }
            Some("Target.detachedFromTarget") => {
                self.frame_sessions.remove(frame);
            }
            _ => {}
        }
        Ok(())
    }

    fn resolve_proxy_event(&mut self, message: &Value) -> Result<bool, Error> {
        let Some(session) = message["sessionId"]
            .as_str()
            .filter(|session| Some(*session) == self.auth_session.as_deref())
        else {
            return Ok(false);
        };
        let params = &message["params"];
        let Some(request) = params["requestId"].as_str() else {
            return Ok(false);
        };
        let (method, parameters) = match message["method"].as_str() {
            Some("Fetch.requestPaused") => ("Fetch.continueRequest", json!({"requestId": request})),
            Some("Fetch.authRequired") => {
                let response = self
                    .proxy_auth
                    .as_mut()
                    .expect("proxy session configured")
                    .answer(request, &params["authChallenge"]);
                (
                    "Fetch.continueWithAuth",
                    json!({"requestId": request, "authChallengeResponse": response}),
                )
            }
            _ => return Ok(false),
        };
        self.send(Some(session), method, parameters)
            .map_err(Error::Connection)?;
        Ok(true)
    }

    pub fn send(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<u32, String> {
        let id = self.next_id;
        self.next_id += 1;
        let mut command = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            command["sessionId"] = json!(session);
        }
        self.socket
            .send(Message::Text(command.to_string().into()))
            .map_err(|err| format!("浏览器命令发送失败：{err}"))?;
        Ok(id)
    }

    pub fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
        deadline: Instant,
        mut on_event: impl FnMut(&Value),
    ) -> Result<Value, String> {
        let id = self.send(session, method, params)?;
        loop {
            let Some(mut message) = self.read(deadline)? else {
                continue;
            };
            if message["id"].as_u64() == Some(u64::from(id)) {
                if let Some(error) = message.get("error") {
                    return Err(format!("浏览器命令 {method} 失败（{}）", error["code"]));
                }
                return Ok(message["result"].take());
            }
            on_event(&message);
        }
    }

    pub fn read(&mut self, deadline: Instant) -> Result<Option<Value>, Error> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::Deadline);
        }
        self.socket
            .get_ref()
            .set_read_timeout(Some(remaining.min(Duration::from_millis(180))))
            .map_err(|err| Error::Connection(err.to_string()))?;
        match self.socket.read() {
            Ok(Message::Text(body)) => {
                let message = serde_json::from_str(body.as_str())
                    .map_err(|_| Error::Connection("浏览器响应格式错误".to_owned()))?;
                self.handle_target(&message)?;
                if self.resolve_proxy_event(&message)? {
                    Ok(None)
                } else {
                    Ok(Some(message))
                }
            }
            Ok(Message::Close(_)) => Err(Error::Connection("浏览器控制通道已关闭".to_owned())),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(err))
                if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
            {
                Ok(None)
            }
            Err(err) => Err(Error::Connection(format!("浏览器控制通道中断：{err}"))),
        }
    }
}

fn frame_options() -> Value {
    json!({
        "autoAttach": true,
        "waitForDebuggerOnStart": true,
        "flatten": true,
        "filter": [{"type":"iframe"}, {"exclude": true}],
    })
}
