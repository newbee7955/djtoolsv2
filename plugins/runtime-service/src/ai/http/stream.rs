//! Read OpenAI-style server-sent events without replaying a paid request.
//! Model errors and non-answer fields never reach the public progress channel.
use super::*;
use std::io::{BufRead, BufReader, Read};

const INVALID: &str = "模型返回的流式数据格式无效";
const FAILED: &str = "模型未能完成本次回答";
const LIMIT: usize = 24 * 1024;

struct Answer<'a> {
    body: String,
    sent: usize,
    key: &'a [u8],
    prefix: Vec<usize>,
    matched: usize,
    finished: bool,
    last_usage: Option<Value>,
}
impl<'a> Answer<'a> {
    fn new(key: &'a str) -> Self {
        // A provider may echo a credential across multiple events. Keep the
        // longest possible matching suffix private until it is disambiguated.
        let key = key.as_bytes();
        let mut prefix = vec![0; key.len()];
        for i in 1..key.len() {
            let mut j = prefix[i - 1];
            while j > 0 && key[i] != key[j] {
                j = prefix[j - 1]
            }
            if key[i] == key[j] {
                j += 1
            }
            prefix[i] = j;
        }
        Self {
            body: String::new(),
            sent: 0,
            key,
            prefix,
            matched: 0,
            finished: false,
            last_usage: None,
        }
    }
    fn append(&mut self, text: &str, emit: ChunkSink<'_>) -> Result<()> {
        let segment = if self.body.is_empty() {
            text.trim_start()
        } else {
            text
        };
        ensure!(self.body.len() + segment.len() <= LIMIT, "回答超过 24 KiB");
        if !self.key.is_empty() {
            for byte in segment.bytes() {
                while self.matched > 0 && self.key[self.matched] != byte {
                    self.matched = self.prefix[self.matched - 1]
                }
                if self.key[self.matched] == byte {
                    self.matched += 1
                }
                ensure!(
                    self.matched < self.key.len(),
                    "模型回复中包含凭据信息，已拦截"
                );
            }
        }
        self.body.push_str(segment);
        // Provider keys are ASCII. A partial key is therefore a UTF-8 boundary.
        let end = self.body[..self.body.len() - self.matched].trim_end().len();
        if end > self.sent {
            emit(&self.body[self.sent..end])?;
            self.sent = end;
        }
        Ok(())
    }
    fn packet(&mut self, packet: &str, emit: ChunkSink<'_>) -> Result<()> {
        let v: Value = serde_json::from_str(packet).map_err(|_| anyhow!(INVALID))?;
        ensure!(v.is_object() && v["error"].is_null(), FAILED);
        if v["usage"].is_object() {
            // Some servers report cumulative usage on every chunk.
            self.last_usage = Some(v["usage"].clone());
        }
        let Some(choice) = v["choices"]
            .as_array()
            .and_then(|a| a.iter().find(|c| c["index"].as_u64().unwrap_or(0) == 0))
        else {
            return Ok(());
        };
        let full = choice["message"].is_object();
        let msg = if full {
            &choice["message"]
        } else {
            &choice["delta"]
        };
        if let Some(reason) = choice["finish_reason"].as_str() {
            ensure!(matches!(reason, "stop" | "end_turn" | "completed"), FAILED);
            self.finished = true;
        }
        if full {
            self.finished = true
        }
        if !matches!(msg["role"].as_str(), None | Some("assistant"))
            || !matches!(msg["channel"].as_str(), None | Some("final"))
        {
            return Ok(());
        }
        // Never forward reasoning_content, tool_calls, or an entire provider event.
        if let Some(text) = msg["content"].as_str() {
            self.append(text, emit)?;
        } else if let Some(parts) = msg["content"].as_array() {
            for part in parts
                .iter()
                .filter(|p| matches!(p["type"].as_str(), Some("text" | "output_text")))
            {
                if let Some(text) = part["text"].as_str() {
                    self.append(text, emit)?
                }
            }
        }
        Ok(())
    }
    fn complete(mut self, log: &mut Usage, emit: ChunkSink<'_>) -> Result<String> {
        ensure!(self.finished, "流式回答中断，未保存未完成的内容");
        ensure!(!self.body.is_empty(), "回答为空");
        self.body.truncate(self.body.trim_end().len());
        crate::progress::check()?;
        if self.sent < self.body.len() {
            emit(&self.body[self.sent..])?
        }
        if let Some(usage) = self.last_usage {
            parse_usage(&json!({"usage":usage}), log)
        }
        Ok(self.body)
    }
}

fn read_error(e: std::io::Error) -> anyhow::Error {
    match e.kind() {
        std::io::ErrorKind::TimedOut => RequestFailure::Timeout.into(),
        _ => anyhow!("读取流式响应失败或内容超过 8 MiB"),
    }
}
pub(super) fn read(
    reader: impl Read,
    key: &str,
    log: &mut Usage,
    emit: ChunkSink<'_>,
) -> Result<String> {
    let mut stream = BufReader::new(reader);
    let mut answer = Answer::new(key);
    let mut buffer = String::new();
    let mut data = String::new();
    let mut first = true;
    loop {
        crate::progress::check()?;
        buffer.clear();
        let n = stream.read_line(&mut buffer).map_err(read_error)?;
        let line = buffer
            .trim_end_matches(['\n', '\r'])
            .trim_start_matches('\u{feff}');
        if first && !line.trim().is_empty() {
            first = false;
            if line.trim_start().starts_with('{') {
                // Some gateways silently ignore stream=true. Validate the same
                // single response in-place instead of retrying the request.
                let mut json = String::from(line);
                stream.read_to_string(&mut json).map_err(read_error)?;
                answer.packet(&json, emit)?;
                break;
            }
        }
        if line.is_empty() {
            if !data.is_empty() {
                answer.packet(&data, emit)?;
                data.clear()
            }
            if n == 0 {
                break;
            }
            continue;
        }
        if let Some(name) = line.strip_prefix("event:") {
            ensure!(name.trim() != "error", FAILED)
        }
        let Some(payload) = line.strip_prefix("data:") else {
            continue;
        };
        let payload = payload.trim_start();
        if payload == "[DONE]" {
            if !data.is_empty() {
                answer.packet(&data, emit)?
            }
            answer.finished = true;
            break;
        }
        if !data.is_empty() {
            data.push('\n')
        }
        data.push_str(payload);
    }
    answer.complete(log, emit)
}
