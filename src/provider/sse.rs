use std::{
    io::{self, BufRead},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    pub event: Option<String>,
    pub data: String,
}

// Bound both individual lines and multi-line SSE frames before allocation grows.
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;

fn oversized() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "SSE frame exceeds 8 MiB")
}

pub struct Sse<R> {
    reader: R,
    done: bool,
    remaining: usize,
    frames: usize,
}

impl<R: BufRead> Sse<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            done: false,
            // A long answer sent token by token has over 100 000 events of some 250 bytes.
            remaining: 128 * 1024 * 1024,
            frames: 0,
        }
    }

    /// Read what follows the last event, which is only the end of the response.
    /// The connection goes back to the pool once that is read, so the next
    /// request needs no new one. Never wait for it: a server may keep it open.
    pub fn finish(self)
    where
        R: Send + 'static,
    {
        let _ = std::thread::Builder::new()
            .name("harn-drain".into())
            .spawn(move || io::copy(&mut self.reader.take(64 * 1024), &mut io::sink()));
    }

    pub fn next_frame(&mut self, cancel: &AtomicBool) -> io::Result<Option<Frame>> {
        if self.done {
            return Ok(None);
        }
        let mut event = None;
        let mut data = String::new();
        let mut has_data = false;
        let mut line = Vec::new();
        let mut frame_bytes = 0usize;
        loop {
            if cancel.load(Ordering::Relaxed) {
                self.done = true;
                return Ok(None);
            }
            line.clear();
            loop {
                let bytes = match self.reader.fill_buf() {
                    // A cancellation closes the connection. What came before still counts.
                    Err(_) if cancel.load(Ordering::Relaxed) => {
                        self.done = true;
                        return Ok(None);
                    }
                    bytes => bytes?,
                };
                if bytes.is_empty() {
                    break;
                }
                let end = bytes
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(bytes.len(), |i| i + 1);
                if end > self.remaining || end > MAX_FRAME_BYTES - line.len() {
                    self.done = true;
                    return Err(oversized());
                }
                self.remaining -= end;
                let newline = bytes[end - 1] == b'\n';
                line.extend_from_slice(&bytes[..end]);
                self.reader.consume(end);
                if newline {
                    break;
                }
                if cancel.load(Ordering::Relaxed) {
                    self.done = true;
                    return Ok(None);
                }
            }
            let eof = line.is_empty();
            let line = std::str::from_utf8(&line)
                .map_err(|_| {
                    self.done = true;
                    io::Error::new(io::ErrorKind::InvalidData, "invalid SSE UTF-8")
                })?
                .trim_end_matches(['\r', '\n']);
            if line.is_empty() || eof {
                if eof {
                    self.done = true;
                    return Ok(None);
                }
                if has_data {
                    self.frames += 1;
                    if self.frames > 1_000_000 {
                        self.done = true;
                        return Err(oversized());
                    }
                    if data == "[DONE]" {
                        self.done = true;
                    }
                    return Ok(Some(Frame { event, data }));
                }
                event = None;
                frame_bytes = 0;
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            if matches!(field, "event" | "data") {
                frame_bytes = frame_bytes.saturating_add(value.len() + 1);
                if frame_bytes > MAX_FRAME_BYTES {
                    self.done = true;
                    return Err(oversized());
                }
            }
            match field {
                "event" => event = Some(value.to_owned()),
                "data" => {
                    if has_data {
                        data.push('\n');
                    }
                    data.push_str(value);
                    has_data = true;
                }
                _ => {}
            }
        }
    }
}

impl<R: BufRead> Iterator for Sse<R> {
    type Item = io::Result<Frame>;
    fn next(&mut self) -> Option<Self::Item> {
        self.next_frame(&AtomicBool::new(false)).transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames() {
        let input = b": ping\r\nevent: hello\r\ndata: one\r\ndata:  two\r\n\r\ndata: [DONE]\n\ndata: ignored\n\n";
        let frames: Vec<_> = Sse::new(&input[..]).collect::<Result<_, _>>().unwrap();
        assert_eq!(
            frames,
            vec![
                Frame {
                    event: Some("hello".into()),
                    data: "one\n two".into()
                },
                Frame {
                    event: None,
                    data: "[DONE]".into()
                }
            ]
        );
    }
    #[test]
    fn rejects_invalid_utf8_and_oversized_frames() {
        let bad = b"data: \xff\n\n";
        assert_eq!(
            Sse::new(&bad[..]).next().unwrap().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let huge = vec![b'x'; MAX_FRAME_BYTES + 1];
        assert_eq!(
            Sse::new(&huge[..]).next().unwrap().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let line = format!("data: {}\n", "x".repeat(MAX_FRAME_BYTES / 2));
        let frame = line.repeat(2);
        assert_eq!(
            Sse::new(frame.as_bytes())
                .next()
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn eof_and_cancel() {
        assert!(Sse::new(&b"data: x"[..]).next().is_none());
        let mut sse = Sse::new(&b"data: x\n\ndata: y\n\n"[..]);
        sse.remaining = 12;
        assert!(sse.next().unwrap().is_ok());
        assert!(sse.next().unwrap().is_err());
        assert!(
            Sse::new(&b"data: x"[..])
                .next_frame(&AtomicBool::new(true))
                .unwrap()
                .is_none()
        );
    }
}
