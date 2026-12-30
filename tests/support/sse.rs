use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};
pub(super) fn server(responses: Vec<Vec<Value>>) -> (String, thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for response in responses {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            requests.push(read_request(&mut stream));
            // `{"sleep": MS}` is a pause of the stream, not an event.
            let mut parts = vec![(0, String::new())];
            for value in response {
                if let Some(ms) = value["sleep"].as_u64() {
                    parts.push((ms, String::new()));
                    continue;
                }
                let sse = &mut parts.last_mut().unwrap().1;
                if value == "[DONE]" {
                    sse.push_str("data: [DONE]\n\n");
                } else {
                    sse.push_str(&format!("data: {value}\n\n"));
                }
            }
            let length: usize = parts.iter().map(|(_, sse)| sse.len()).sum();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").unwrap();
            for (ms, sse) in parts {
                // A client that cancels during a pause frees the server.
                if !pause(&stream, ms) || stream.write_all(sse.as_bytes()).is_err() {
                    break;
                }
            }
        }
        requests
    });
    (base_url, handle)
}

/// Wait, or return false once the client is gone.
fn pause(stream: &std::net::TcpStream, ms: u64) -> bool {
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    stream
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    while std::time::Instant::now() < end {
        match stream.peek(&mut [0]) {
            Ok(0) => return false,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => return false,
            _ => {}
        }
    }
    true
}

pub(super) fn read_request(stream: &mut std::net::TcpStream) -> Value {
    let mut reader = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse::<usize>().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}
