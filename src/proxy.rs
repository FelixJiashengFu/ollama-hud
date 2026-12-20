//! Preserve backpressure and cancellation. Only augment the final NDJSON line.
//! Oversized records and unfamiliar non-JSON data are passed through intact.
use crate::request::Capture;
use axum::body::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::Value;

const MAX_LINE: usize = 8 * 1024 * 1024;

// A terminal event must contain a JSON boolean true. Text containing
// "true" only causes a parse, never an early completion or a lost event.
fn may_finish(bytes: &[u8]) -> bool {
    bytes.windows(4).any(|word| word == b"true")
}

struct Lines {
    capture: Option<Capture>,
    partial: Vec<u8>,
    passing: bool,
}
impl Lines {
    fn flush(&mut self, out: &mut Vec<u8>) {
        let data = &self.partial;
        if self.capture.is_some()
            && !self.passing
            && may_finish(data)
            && let Ok(mut v) = serde_json::from_slice::<Value>(data)
            && v["done"] == true
            && let Some(cap) = self.capture.take()
        {
            let evidence = cap.finish(&v);
            if let Some(cached) = v.get("prompt_eval_cached_count").cloned() {
                v["cached_tokens"] = cached;
            }
            if let (Some(o), Value::Object(e)) = (v.as_object_mut(), evidence) {
                o.extend(e);
            }
            let _ = serde_json::to_writer(&mut *out, &v);
            if data.ends_with(b"\n") {
                out.push(b'\n');
            }
        } else {
            out.extend_from_slice(data);
        }
        self.partial.clear();
        self.passing = false;
    }

    fn feed(&mut self, bytes: Bytes) -> Bytes {
        if self.partial.is_empty()
            && !self.passing
            && (self.capture.is_none() || (bytes.ends_with(b"\n") && !may_finish(&bytes)))
        {
            // Common Ollama frames end with done:false and a newline. Forward
            // their original allocation, including multiple complete records.
            return bytes;
        }
        let mut out = Vec::with_capacity(bytes.len());
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            if self.passing || part.len() > MAX_LINE - self.partial.len() {
                out.append(&mut self.partial);
                out.extend_from_slice(part);
                self.passing = !part.ends_with(b"\n");
            } else {
                self.partial.extend_from_slice(part);
                if part.ends_with(b"\n") {
                    self.flush(&mut out);
                }
            }
        }
        out.into()
    }
}
pub fn annotate<S, E>(stream: S, capture: Capture) -> impl Stream<Item = Result<Bytes, E>>
where
    S: Stream<Item = Result<Bytes, E>>,
{
    let state = (
        Box::pin(stream).fuse(),
        Lines {
            capture: Some(capture),
            partial: vec![],
            passing: false,
        },
    );
    futures_util::stream::unfold(state, |(mut stream, mut lines)| async move {
        loop {
            let chunk = match stream.next().await {
                Some(Ok(incoming)) => lines.feed(incoming),
                Some(Err(e)) => return Some((Err(e), (stream, lines))),
                None if !lines.partial.is_empty() => {
                    let mut out = vec![];
                    lines.flush(&mut out);
                    out.into()
                }
                None => return None,
            };
            if !chunk.is_empty() {
                return Some((Ok(chunk), (stream, lines)));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::TryStreamExt;

    #[test]
    fn forwards_whole_nonterminal_frames_without_copying() {
        let mut lines = Lines {
            capture: Some(Capture::start("http://localhost:11435", None, None)),
            partial: Vec::new(),
            passing: false,
        };
        let bytes =
            Bytes::from_static(b"{\"done\":false,\"response\":\"hello\"}\n{\"done\":false}\r\n");
        let output = lines.feed(bytes.clone());
        assert_eq!(bytes, output);
        assert_eq!(bytes.as_ptr(), output.as_ptr());
        assert!(lines.capture.is_some());
        let raw = Bytes::from_static(b"{\"done\":false,\"response\":\"true\"}\n");
        assert_eq!(lines.feed(raw.clone()), raw);
        assert!(lines.capture.is_some());
        assert!(lines.feed(Bytes::from_static(b"{\"done\" : tr")).is_empty());
        let final_bytes = lines.feed(Bytes::from_static(b"ue,\"cached_tokens\":0}\n"));
        let parsed: Value = serde_json::from_slice(&final_bytes).unwrap();
        assert_eq!(parsed["cached_tokens"], 0);
        assert!(parsed["request_id"].is_string());
        assert!(lines.capture.is_none());
    }

    #[test]
    fn oversized_record_is_forwarded_and_the_next_terminal_event_still_counts() {
        let mut lines = Lines {
            capture: Some(Capture::start("http://localhost:11435", None, None)),
            partial: Vec::new(),
            passing: false,
        };
        let bytes = Bytes::from(vec![b'x'; MAX_LINE + 1]);
        assert_eq!(lines.feed(bytes.clone()), bytes);
        assert!(lines.passing);
        assert_eq!(
            lines.feed(Bytes::from_static(b"true\n")),
            Bytes::from_static(b"true\n")
        );
        let final_bytes = lines.feed(Bytes::from_static(b"{\"done\":true,\"eval_count\":2}\n"));
        let parsed: Value = serde_json::from_slice(&final_bytes).unwrap();
        assert_eq!(parsed["eval_count"], 2);
        assert!(parsed["request_id"].is_string());
    }
    #[tokio::test]
    async fn split_unicode_and_terminal_without_lf() {
        let content = "{\"done\":false,\"response\":\"你好\"}\n{\"done\":true,\"prompt_eval_cached_count\":3,\"eval_count\":9}";
        let s = futures_util::stream::iter(
            content
                .as_bytes()
                .chunks(3)
                .map(|b| Ok::<_, ()>(Bytes::copy_from_slice(b))),
        );
        let cap = Capture::start("http://127.0.0.1:11020", None, None);
        let pieces = annotate(s, cap).try_collect::<Vec<_>>().await.unwrap();
        assert_eq!(
            pieces[0].as_ref(),
            "{\"done\":false,\"response\":\"你好\"}\n".as_bytes()
        );
        let v: Value = serde_json::from_slice(&pieces[1]).unwrap();
        assert_eq!(v["cached_tokens"], 3);
        assert_eq!(v["drafts"]["status"], "unavailable");
        assert!(v["drafts"]["generated"].is_null());
        assert_eq!(v["eval_count"], 9);
        assert!(v["request_id"].is_string());
    }
}
