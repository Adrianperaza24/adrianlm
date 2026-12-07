//! Splits a byte stream into lines across arbitrary chunk boundaries.
//! Shared by the NDJSON (Ollama) and SSE (OpenAI-compatible) decoders.

use super::LlmError;

/// Longest line accepted before the stream is treated as broken.
const MAX_LINE_BYTES: usize = 1024 * 1024;

#[derive(Default)]
pub struct LineBuffer {
    buf: Vec<u8>,
}

impl LineBuffer {
    /// Append `bytes`; return every completed line (without `\n` / `\r\n`).
    /// Lines are decoded as UTF-8 only once complete, so a multi-byte
    /// character split across chunks is handled.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, LlmError> {
        self.buf.extend_from_slice(bytes);
        let mut lines = Vec::new();
        let mut start = 0;
        while let Some(pos) = self.buf[start..].iter().position(|&b| b == b'\n') {
            let end = start + pos;
            lines.push(decode(&self.buf[start..end])?);
            start = end + 1;
        }
        self.buf.drain(..start);
        if self.buf.len() > MAX_LINE_BYTES {
            return Err(LlmError::Protocol("line too long".into()));
        }
        Ok(lines)
    }

    /// The unterminated remainder, if any.
    pub fn take_rest(&mut self) -> Result<Option<String>, LlmError> {
        if self.buf.is_empty() {
            return Ok(None);
        }
        let rest = std::mem::take(&mut self.buf);
        decode(&rest).map(Some)
    }
}

fn decode(line: &[u8]) -> Result<String, LlmError> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    String::from_utf8(line.to_vec()).map_err(|_| LlmError::Protocol("invalid UTF-8".into()))
}
