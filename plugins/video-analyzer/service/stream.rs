// Compiled as a child of the shared AI HTTP service. No secrets leave this boundary.
use std::io::{BufRead, BufReader, Read};
type Sink<'a> = &'a mut dyn FnMut(bool, &str) -> Result<()>;
#[derive(Default)]
struct Channel {
    pending: String,
    total: usize,
}
impl Channel {
    fn push(&mut self, chunk: &str, key: &str, thinking: bool, send: Sink<'_>) -> Result<()> {
        self.total += chunk.len();
        ensure!(self.total <= 512 * 1024, "模型输出超长");
        self.pending.push_str(chunk);
        ensure!(
            key.is_empty() || !self.pending.contains(key),
            "响应包含凭据，已拦截"
        );
        // Withhold only a possible prefix of the credential, even across SSE packets.
        let mut end = self
            .pending
            .len()
            .saturating_sub(key.len().saturating_sub(1));
        while end < self.pending.len()
            && (!self.pending.is_char_boundary(end) || !key.starts_with(&self.pending[end..]))
        {
            end += 1
        }
        if end != 0 {
            send(thinking, &self.pending[..end])?;
            self.pending.drain(..end);
        }
        Ok(())
    }
}
fn read_video(reader: impl Read, key: &str, log: &mut Usage, send: Sink<'_>) -> Result<()> {
    let mut channels = [Channel::default(), Channel::default()];
    let mut complete = false;
    let mut plain = String::new();
    let mut usage = Value::Null;
    let mut packet = |line: &str| -> Result<bool> {
        let value: Value = serde_json::from_str(line).context("视觉模型响应格式无效")?;
        ensure!(value["error"].is_null(), "模型返回错误");
        if value["usage"].is_object() {
            usage = value["usage"].clone()
        }
        let choice = &value["choices"][0];
        let full = choice["message"].is_object();
        let msg = &choice[if full { "message" } else { "delta" }];
        if let Some(text) = msg["reasoning_content"]
            .as_str()
            .or_else(|| msg["reasoning"].as_str())
        {
            channels[1].push(text, key, true, send)?
        }
        if let Some(text) = msg["content"].as_str() {
            channels[0].push(text, key, false, send)?
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            ensure!(
                matches!(reason, "stop" | "completed" | "end_turn"),
                "响应中断或达到输出限制"
            );
            return Ok(true);
        }
        Ok(full)
    };
    for line in BufReader::new(reader.take(8 << 20)).lines() {
        let line = line.context("读取模型响应中断")?;
        let line = line.trim();
        if line.is_empty()
            || line.starts_with(':')
            || line.starts_with("event:")
            || line.starts_with("id:")
        {
            continue;
        }
        if let Some(data) = line.strip_prefix("data:") {
            if data.trim() == "[DONE]" {
                complete = true;
                break;
            }
            complete |= packet(data.trim())?;
        } else {
            plain.push_str(line)
        }
    }
    if !plain.is_empty() {
        complete |= packet(&plain)?
    }
    ensure!(complete && channels[0].total > 0, "模型未完成报告");
    parse_usage(&json!({"usage":usage}), log);
    Ok(())
}

impl Service {
    pub(crate) fn analyze_video(
        &mut self,
        binding: &str,
        system: &str,
        text: &str,
        images: &[Vec<u8>],
        mut send: impl FnMut(bool, &str) -> Result<()>,
    ) -> Result<()> {
        const SCENE: &str = "video-analyzer";
        let view = self.view();
        let provider = view
            .chat(SCENE)
            .context("请在应用设置选择视频分析视觉模型")?;
        ensure!(
            provider.vision && dj_studio::selection(provider) == binding,
            "模型配置已变化，请刷新并重新确认"
        );
        ensure!(
            images.len() <= 8
                && images
                    .iter()
                    .all(|x| x.starts_with(&[255, 216, 255]) && x.len() <= 3 << 20),
            "分镜格式或数量超限"
        );
        let entry = self.config.active(&provider.id)?;
        let mut usage = Usage {
            scene: SCENE.into(),
            provider: provider.id.clone(),
            model: provider.model.clone(),
            ..Default::default()
        };
        let start = Instant::now();
        let result = (|| {
            let mut content = vec![json!({"type":"text","text":text})];
            for frame in images {
                content.push(json!({"type":"image_url","image_url":{"url":format!("data:image/jpeg;base64,{}",STANDARD.encode(frame))}}))
            }
            let mut body = json!({"model":provider.model,"messages":[{"role":"system","content":system},{"role":"user","content":if images.is_empty(){json!(text)}else{Value::Array(content)}}],"stream":true});
            if let Some(n) = provider.max_tokens {
                body["max_tokens"] = json!(n)
            }
            if let Some(t) = provider.temperature {
                body["temperature"] = json!(t)
            }
            if let Some(t) = provider.top_p {
                body["top_p"] = json!(t)
            }
            let mut compact = false;
            loop {
                send(false, "")?;
                match self.request(
                    entry,
                    "/chat/completions",
                    Some(&body),
                    provider.timeout_secs,
                ) {
                    Ok(mut response) => {
                        let reader = response.body_mut().with_config().limit(8 << 20).reader();
                        return read_video(reader, &entry.key, &mut usage, &mut send);
                    }
                    Err(e) => match e.downcast_ref::<RequestFailure>() {
                        // Retry only explicit rejections, never interrupted/paid responses.
                        Some(RequestFailure::Http(400 | 415 | 422)) if !compact => {
                            compact = true;
                            body["stream"] = json!(false);
                            for key in ["max_tokens", "temperature", "top_p"] {
                                body.as_object_mut().unwrap().remove(key);
                            }
                        }
                        Some(RequestFailure::Http(413 | 400 | 422)) => {
                            let Some(parts) = body["messages"][1]["content"].as_array_mut() else {
                                return Err(e);
                            };
                            if parts.len() <= 3 {
                                return Err(e);
                            }
                            let last = parts.len() - 1;
                            let mut n = 0;
                            parts.retain(|_| {
                                let keep = n == 0 || n == last || n % 2 == 1;
                                n += 1;
                                keep
                            });
                            send(true, "\n服务端拒绝原请求，已保留首尾并减少分镜重试。\n")?;
                        }
                        _ => return Err(e),
                    },
                }
            }
        })();
        self.record(usage, start, result)
    }
}
#[cfg(test)]
mod analyzer_http_tests {
    use super::*;
    #[test]
    fn stream_and_json_and_split_credentials() -> Result<()> {
        let s="data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan\",\"content\":\"A\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"B\"}}]}\n\ndata: [DONE]\n";
        let mut out = [String::new(), String::new()];
        read_video(
            s.as_bytes(),
            "secret",
            &mut Usage::default(),
            &mut |t, x| {
                out[t as usize].push_str(x);
                Ok(())
            },
        )?;
        assert_eq!(out, ["AB", "plan"]);
        let json = br#"{"choices":[{"message":{"content":"normal"}}]}"#;
        read_video(&json[..], "secret", &mut Usage::default(), &mut |_, _| {
            Ok(())
        })?;
        let mut ch = Channel::default();
        ch.push("sec", "secret", false, &mut |_, _| panic!())?;
        assert!(ch
            .push("ret", "secret", false, &mut |_, _| panic!())
            .is_err());
        assert!(read_video(
            s.split("data: [DONE]").next().unwrap().as_bytes(),
            "",
            &mut Usage::default(),
            &mut |_, _| Ok(())
        )
        .is_err());
        Ok(())
    }
}
