use std::{
    io::{self, BufRead},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq, Eq)]
pub struct Frame {
    pub event: Option<String>,
    pub data: String,
}

pub struct Sse<R> {
    reader: R,
    done: bool,
}

impl<R: BufRead> Sse<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            done: false,
        }
    }

    pub fn next_frame(&mut self, cancel: &AtomicBool) -> io::Result<Option<Frame>> {
        if self.done {
            return Ok(None);
        }
        let mut event = None;
        let mut data = Vec::new();
        let mut line = String::new();
        loop {
            if cancel.load(Ordering::Relaxed) {
                self.done = true;
                return Ok(None);
            }
            line.clear();
            let eof = self.reader.read_line(&mut line)? == 0;
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() || eof {
                if eof {
                    self.done = true;
                }
                if !data.is_empty() {
                    let data = data.join("\n");
                    if data == "[DONE]" {
                        self.done = true;
                    }
                    return Ok(Some(Frame { event, data }));
                }
                if eof {
                    return Ok(None);
                }
                event = None;
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "event" => event = Some(value.to_owned()),
                "data" => data.push(value.to_owned()),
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
    fn eof_and_cancel() {
        assert_eq!(Sse::new(&b"data: x"[..]).next().unwrap().unwrap().data, "x");
        assert!(
            Sse::new(&b"data: x"[..])
                .next_frame(&AtomicBool::new(true))
                .unwrap()
                .is_none()
        );
    }
}
