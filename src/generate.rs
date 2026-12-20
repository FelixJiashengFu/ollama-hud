use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde_json::Value;

/// Timestamp the first text on arrival, before any caller-side buffering.
/// Bench discards the output, while batch collects it for the caller.
pub(crate) async fn read_generate_stream<B, E>(
    stream: impl futures_util::Stream<Item = std::result::Result<B, E>>,
    started: Instant,
    mut on_chunk: impl FnMut(&Value) -> Result<()>,
) -> Result<(Value, Option<Duration>)>
where
    B: AsRef<[u8]>,
    E: std::error::Error + Send + Sync + 'static,
{
    const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
    futures_util::pin_mut!(stream);
    let mut buf = Vec::new();
    let mut first = None;
    while let Some(bytes) = stream.next().await {
        let bytes = bytes?;
        for part in bytes.as_ref().split_inclusive(|&b| b == b'\n') {
            anyhow::ensure!(
                part.len() <= MAX_LINE_BYTES - buf.len(),
                "Ollama NDJSON line is too large"
            );
            buf.extend_from_slice(part);
            if part.ends_with(b"\n") {
                if let Some(final_chunk) =
                    parse_generate_line(&buf, started, &mut first, &mut on_chunk)?
                {
                    return Ok((final_chunk, first));
                }
                buf.clear();
            }
        }
    }
    let final_chunk = parse_generate_line(&buf, started, &mut first, &mut on_chunk)?
        .context("stream ended without final stats chunk")?;
    Ok((final_chunk, first))
}

fn parse_generate_line(
    line: &[u8],
    started: Instant,
    first: &mut Option<Duration>,
    on_chunk: &mut impl FnMut(&Value) -> Result<()>,
) -> Result<Option<Value>> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let val: Value = serde_json::from_slice(line).context("invalid Ollama NDJSON")?;
    if let Some(err) = val.get("error").and_then(Value::as_str) {
        anyhow::bail!("Ollama error: {err}");
    }
    if first.is_none()
        && ["response", "thinking"].iter().any(|key| {
            val.get(key)
                .and_then(Value::as_str)
                .is_some_and(|piece| !piece.is_empty())
        })
    {
        *first = Some(started.elapsed());
    }
    on_chunk(&val)?;
    Ok((val.get("done").and_then(Value::as_bool) == Some(true)).then_some(val))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn reads_split_utf8_and_final_ndjson_without_newline() {
        let line = "{\"thinking\":\"你好\"}\n{\"done\":true,\"eval_count\":2}".as_bytes();
        let start_of_chinese = line.iter().position(|b| !b.is_ascii()).unwrap();
        let chunks = futures_util::stream::iter([
            Ok::<_, std::io::Error>(&line[..start_of_chinese + 1]),
            Ok(&line[start_of_chinese + 1..]),
        ]);
        let (stats, ttft) = read_generate_stream(chunks, Instant::now(), |_| Ok(()))
            .await
            .unwrap();
        assert_eq!(stats["eval_count"], 2);
        assert!(ttft.is_some());
    }
}
