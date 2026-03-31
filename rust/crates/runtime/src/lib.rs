use std::env;
use std::fmt;
use std::io::{BufRead, BufReader};
use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootstrapPhase {
    CliEntry,
    FastPathVersion,
    StartupProfiler,
    SystemPromptFastPath,
    ChromeMcpFastPath,
    DaemonWorkerFastPath,
    BridgeFastPath,
    DaemonFastPath,
    BackgroundSessionFastPath,
    TemplateFastPath,
    EnvironmentRunnerFastPath,
    MainRuntime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootstrapPlan {
    phases: Vec<BootstrapPhase>,
}

impl BootstrapPlan {
    #[must_use]
    pub fn claude_code_default() -> Self {
        Self::from_phases(vec![
            BootstrapPhase::CliEntry,
            BootstrapPhase::FastPathVersion,
            BootstrapPhase::StartupProfiler,
            BootstrapPhase::SystemPromptFastPath,
            BootstrapPhase::ChromeMcpFastPath,
            BootstrapPhase::DaemonWorkerFastPath,
            BootstrapPhase::BridgeFastPath,
            BootstrapPhase::DaemonFastPath,
            BootstrapPhase::BackgroundSessionFastPath,
            BootstrapPhase::TemplateFastPath,
            BootstrapPhase::EnvironmentRunnerFastPath,
            BootstrapPhase::MainRuntime,
        ])
    }

    #[must_use]
    pub fn from_phases(phases: Vec<BootstrapPhase>) -> Self {
        let mut deduped = Vec::new();
        for phase in phases {
            if !deduped.contains(&phase) {
                deduped.push(phase);
            }
        }
        Self { phases: deduped }
    }

    #[must_use]
    pub fn phases(&self) -> &[BootstrapPhase] {
        &self.phases
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationMessage {
    role: MessageRole,
    blocks: Vec<MessageBlock>,
}

impl ConversationMessage {
    #[must_use]
    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: MessageRole::User,
            blocks: vec![MessageBlock::Text(text.into())],
        }
    }

    #[must_use]
    pub fn assistant(blocks: Vec<MessageBlock>) -> Self {
        Self {
            role: MessageRole::Assistant,
            blocks,
        }
    }

    #[must_use]
    pub fn user_tool_results(results: Vec<ToolResultBlock>) -> Self {
        Self {
            role: MessageRole::User,
            blocks: results.into_iter().map(MessageBlock::ToolResult).collect(),
        }
    }

    fn to_api_value(&self) -> Value {
        let role = match self.role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
        };
        let content = self
            .blocks
            .iter()
            .map(MessageBlock::to_api_value)
            .collect::<Vec<_>>();
        json!({"role": role, "content": content})
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageBlock {
    Text(String),
    ToolUse(ToolUseBlock),
    ToolResult(ToolResultBlock),
}

impl MessageBlock {
    fn to_api_value(&self) -> Value {
        match self {
            Self::Text(text) => json!({"type": "text", "text": text}),
            Self::ToolUse(block) => json!({
                "type": "tool_use",
                "id": block.id,
                "name": block.name,
                "input": block.input,
            }),
            Self::ToolResult(block) => json!({
                "type": "tool_result",
                "tool_use_id": block.tool_use_id,
                "is_error": block.is_error,
                "content": block.content,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolUseBlock {
    pub id: String,
    pub name: String,
    pub input: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResultBlock {
    pub tool_use_id: String,
    pub content: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageSummary {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl UsageSummary {
    fn accumulate(&mut self, other: &Self) {
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    TextDelta(String),
    ToolCallStart {
        name: String,
        input: String,
    },
    ToolCallResult {
        name: String,
        output: String,
        is_error: bool,
    },
    Usage(UsageSummary),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSummary {
    pub assistant_text: String,
    pub usage: UsageSummary,
}

#[derive(Debug)]
pub enum RuntimeError {
    MissingApiKey,
    Http(reqwest::Error),
    Io(std::io::Error),
    Json(serde_json::Error),
    Api(String),
    InvalidHeader(reqwest::header::InvalidHeaderValue),
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingApiKey => write!(f, "ANTHROPIC_API_KEY is not set"),
            Self::Http(error) => write!(f, "HTTP error: {error}"),
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::Json(error) => write!(f, "JSON error: {error}"),
            Self::Api(message) => write!(f, "API error: {message}"),
            Self::InvalidHeader(error) => write!(f, "header error: {error}"),
        }
    }
}

impl std::error::Error for RuntimeError {}

impl From<reqwest::Error> for RuntimeError {
    fn from(value: reqwest::Error) -> Self {
        Self::Http(value)
    }
}

impl From<std::io::Error> for RuntimeError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

impl From<serde_json::Error> for RuntimeError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

impl From<reqwest::header::InvalidHeaderValue> for RuntimeError {
    fn from(value: reqwest::header::InvalidHeaderValue) -> Self {
        Self::InvalidHeader(value)
    }
}

#[derive(Debug, Clone)]
pub struct ConversationClient {
    model: String,
    client: Client,
    api_key: String,
    system_prompt: Option<String>,
}

impl ConversationClient {
    pub fn from_env(model: impl Into<String>) -> Result<Self, RuntimeError> {
        let api_key = env::var("ANTHROPIC_API_KEY").map_err(|_| RuntimeError::MissingApiKey)?;
        Ok(Self {
            model: model.into(),
            client: Client::builder().build()?,
            api_key,
            system_prompt: Some(String::from(
                "You are Rusty Claude CLI, a terminal coding assistant. Use tools only when clearly helpful.",
            )),
        })
    }

    pub fn run_turn<F>(
        &self,
        history: &mut Vec<ConversationMessage>,
        user_input: &str,
        mut on_event: F,
    ) -> Result<TurnSummary, RuntimeError>
    where
        F: FnMut(StreamEvent),
    {
        history.push(ConversationMessage::user_text(user_input));

        let mut final_text = String::new();
        let mut total_usage = UsageSummary::default();

        loop {
            let stream_result = self.stream_once(history, &mut on_event)?;
            total_usage.accumulate(&stream_result.usage);
            if !stream_result.assistant_text.is_empty() {
                final_text.push_str(&stream_result.assistant_text);
            }

            history.push(ConversationMessage::assistant(
                stream_result.assistant_blocks.clone(),
            ));

            if stream_result.tool_calls.is_empty() {
                on_event(StreamEvent::Usage(total_usage.clone()));
                return Ok(TurnSummary {
                    assistant_text: final_text,
                    usage: total_usage,
                });
            }

            let mut tool_results = Vec::new();
            for tool_call in stream_result.tool_calls {
                on_event(StreamEvent::ToolCallStart {
                    name: tool_call.name.clone(),
                    input: tool_call.input.clone(),
                });
                let (output, is_error) = execute_tool(&tool_call.name, &tool_call.input);
                on_event(StreamEvent::ToolCallResult {
                    name: tool_call.name.clone(),
                    output: output.clone(),
                    is_error,
                });
                tool_results.push(ToolResultBlock {
                    tool_use_id: tool_call.id,
                    content: output,
                    is_error,
                });
            }
            history.push(ConversationMessage::user_tool_results(tool_results));
        }
    }

    fn stream_once<F>(
        &self,
        history: &[ConversationMessage],
        on_event: &mut F,
    ) -> Result<SingleStreamResult, RuntimeError>
    where
        F: FnMut(StreamEvent),
    {
        let response = self.send_stream_request(history)?;
        parse_sse_response(response, on_event)
    }

    fn send_stream_request(
        &self,
        history: &[ConversationMessage],
    ) -> Result<Response, RuntimeError> {
        let mut headers = HeaderMap::new();
        headers.insert("x-api-key", HeaderValue::from_str(&self.api_key)?);
        headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

        let body = json!({
            "model": self.model,
            "max_tokens": 2048,
            "stream": true,
            "system": self.system_prompt,
            "messages": history.iter().map(ConversationMessage::to_api_value).collect::<Vec<_>>(),
            "tools": [
                {
                    "name": "local_time",
                    "description": "Return the current UTC timestamp.",
                    "input_schema": {
                        "type": "object",
                        "properties": {}
                    }
                },
                {
                    "name": "echo",
                    "description": "Echo a string back to the assistant.",
                    "input_schema": {
                        "type": "object",
                        "properties": {
                            "text": { "type": "string" }
                        },
                        "required": ["text"]
                    }
                }
            ]
        });

        let response = self
            .client
            .post("https://api.anthropic.com/v1/messages")
            .headers(headers)
            .json(&body)
            .send()?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response
                .text()
                .unwrap_or_else(|_| String::from("<no body>"));
            return Err(RuntimeError::Api(format!("HTTP {status}: {body}")));
        }

        Ok(response)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SingleStreamResult {
    assistant_text: String,
    assistant_blocks: Vec<MessageBlock>,
    tool_calls: Vec<ToolUseBlock>,
    usage: UsageSummary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct OrderedBlock {
    index: u64,
    kind: OrderedBlockKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OrderedBlockKind {
    Text(String),
    ToolUse(PartialToolUse),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct PartialToolUse {
    id: String,
    name: String,
    input: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct StreamAccumulator {
    blocks: Vec<OrderedBlock>,
    usage: UsageSummary,
}

impl StreamAccumulator {
    fn text_entry_mut(&mut self, index: u64) -> Option<&mut String> {
        self.blocks
            .iter_mut()
            .find_map(|block| match &mut block.kind {
                OrderedBlockKind::Text(text) if block.index == index => Some(text),
                _ => None,
            })
    }

    fn tool_entry_mut(&mut self, index: u64) -> Option<&mut PartialToolUse> {
        self.blocks
            .iter_mut()
            .find_map(|block| match &mut block.kind {
                OrderedBlockKind::ToolUse(tool) if block.index == index => Some(tool),
                _ => None,
            })
    }

    fn ensure_text_block(&mut self, index: u64) {
        if self.text_entry_mut(index).is_none() {
            self.blocks.push(OrderedBlock {
                index,
                kind: OrderedBlockKind::Text(String::new()),
            });
        }
    }

    fn insert_tool_block(&mut self, index: u64, tool_use: PartialToolUse) {
        if let Some(entry) = self.tool_entry_mut(index) {
            *entry = tool_use;
            return;
        }
        self.blocks.push(OrderedBlock {
            index,
            kind: OrderedBlockKind::ToolUse(tool_use),
        });
    }
}

fn parse_sse_response<F>(
    response: Response,
    on_event: &mut F,
) -> Result<SingleStreamResult, RuntimeError>
where
    F: FnMut(StreamEvent),
{
    let mut reader = BufReader::new(response);
    let mut line = String::new();
    let mut event_type = String::new();
    let mut data_lines: Vec<String> = Vec::new();
    let mut accumulator = StreamAccumulator::default();

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }

        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            process_frame(&event_type, &data_lines, &mut accumulator, on_event)?;
            event_type.clear();
            data_lines.clear();
            continue;
        }

        if let Some(value) = trimmed.strip_prefix("event:") {
            event_type = value.trim().to_string();
        } else if let Some(value) = trimmed.strip_prefix("data:") {
            data_lines.push(value.trim_start().to_string());
        }
    }

    if !event_type.is_empty() || !data_lines.is_empty() {
        process_frame(&event_type, &data_lines, &mut accumulator, on_event)?;
    }

    accumulator.blocks.sort_by_key(|block| block.index);
    let mut assistant_blocks = Vec::new();
    let mut assistant_text = String::new();
    let mut tool_calls = Vec::new();

    for block in accumulator.blocks {
        match block.kind {
            OrderedBlockKind::Text(text) => {
                assistant_text.push_str(&text);
                assistant_blocks.push(MessageBlock::Text(text));
            }
            OrderedBlockKind::ToolUse(tool) => {
                let tool_use = ToolUseBlock {
                    id: tool.id,
                    name: tool.name,
                    input: tool.input,
                };
                tool_calls.push(tool_use.clone());
                assistant_blocks.push(MessageBlock::ToolUse(tool_use));
            }
        }
    }

    Ok(SingleStreamResult {
        assistant_text,
        assistant_blocks,
        tool_calls,
        usage: accumulator.usage,
    })
}

fn process_frame<F>(
    event_type: &str,
    data_lines: &[String],
    accumulator: &mut StreamAccumulator,
    on_event: &mut F,
) -> Result<(), RuntimeError>
where
    F: FnMut(StreamEvent),
{
    if event_type.is_empty() || data_lines.is_empty() {
        return Ok(());
    }

    let data = data_lines.join("\n");
    if data == "[DONE]" || event_type == "ping" {
        return Ok(());
    }

    let payload: Value = serde_json::from_str(&data)?;
    match event_type {
        "message_start" => update_message_start_usage(&payload, accumulator),
        "content_block_start" => apply_content_block_start(&payload, accumulator),
        "content_block_delta" => apply_content_block_delta(&payload, accumulator, on_event),
        "message_delta" => update_message_delta_usage(&payload, accumulator),
        "error" => return Err(RuntimeError::Api(payload.to_string())),
        _ => {}
    }
    Ok(())
}

fn update_message_start_usage(payload: &Value, accumulator: &mut StreamAccumulator) {
    if let Some(usage) = payload
        .get("message")
        .and_then(|message| message.get("usage"))
        .and_then(parse_usage)
    {
        accumulator.usage = usage;
    }
}

fn update_message_delta_usage(payload: &Value, accumulator: &mut StreamAccumulator) {
    if let Some(usage) = payload.get("usage").and_then(parse_usage) {
        accumulator.usage = usage;
    }
}

fn apply_content_block_start(payload: &Value, accumulator: &mut StreamAccumulator) {
    let index = payload.get("index").and_then(Value::as_u64).unwrap_or(0);
    let Some(content_block) = payload.get("content_block") else {
        return;
    };
    let Some(kind) = content_block.get("type").and_then(Value::as_str) else {
        return;
    };
    match kind {
        "text" => accumulator.ensure_text_block(index),
        "tool_use" => {
            accumulator.insert_tool_block(
                index,
                PartialToolUse {
                    id: content_block
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    name: content_block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    input: content_block
                        .get("input")
                        .map(Value::to_string)
                        .unwrap_or_default(),
                },
            );
        }
        _ => {}
    }
}

fn apply_content_block_delta<F>(
    payload: &Value,
    accumulator: &mut StreamAccumulator,
    on_event: &mut F,
) where
    F: FnMut(StreamEvent),
{
    let index = payload.get("index").and_then(Value::as_u64).unwrap_or(0);
    let Some(delta) = payload.get("delta") else {
        return;
    };
    let Some(kind) = delta.get("type").and_then(Value::as_str) else {
        return;
    };
    match kind {
        "text_delta" => {
            let text = delta
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            accumulator.ensure_text_block(index);
            if let Some(entry) = accumulator.text_entry_mut(index) {
                entry.push_str(&text);
            }
            on_event(StreamEvent::TextDelta(text));
        }
        "input_json_delta" => {
            let partial_json = delta
                .get("partial_json")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if let Some(entry) = accumulator.tool_entry_mut(index) {
                entry.input.push_str(partial_json);
            }
        }
        _ => {}
    }
}

fn parse_usage(value: &Value) -> Option<UsageSummary> {
    Some(UsageSummary {
        input_tokens: value.get("input_tokens")?.as_u64()?,
        output_tokens: value.get("output_tokens")?.as_u64().unwrap_or(0),
    })
}

fn execute_tool(name: &str, input: &str) -> (String, bool) {
    match name {
        "local_time" => {
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_secs());
            (format!("{{\"unix_utc\":{timestamp}}}"), false)
        }
        "echo" => {
            let parsed: Result<EchoInput, _> = serde_json::from_str(input);
            match parsed {
                Ok(payload) => (payload.text, false),
                Err(error) => (format!("echo tool input parse failed: {error}"), true),
            }
        }
        other => (
            format!("tool `{other}` is not implemented in the Rust port yet"),
            true,
        ),
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
struct EchoInput {
    text: String,
}

#[cfg(test)]
mod tests {
    use super::{
        apply_content_block_delta, apply_content_block_start, execute_tool, parse_usage,
        StreamAccumulator, StreamEvent, UsageSummary,
    };
    use serde_json::json;

    #[test]
    fn parses_usage_payload() {
        let usage =
            parse_usage(&json!({"input_tokens": 12, "output_tokens": 34})).expect("usage parses");
        assert_eq!(
            usage,
            UsageSummary {
                input_tokens: 12,
                output_tokens: 34,
            }
        );
    }

    #[test]
    fn echo_tool_returns_text() {
        let (output, is_error) = execute_tool("echo", r#"{"text":"hello"}"#);
        assert_eq!(output, "hello");
        assert!(!is_error);
    }

    #[test]
    fn unknown_tool_is_reported() {
        let (output, is_error) = execute_tool("unknown", "{}\n");
        assert!(output.contains("not implemented"));
        assert!(is_error);
    }

    #[test]
    fn preserves_content_block_order() {
        let mut accumulator = StreamAccumulator::default();
        apply_content_block_start(
            &json!({
                "index": 1,
                "content_block": {
                    "type": "tool_use",
                    "id": "tool_1",
                    "name": "echo",
                    "input": "{"
                }
            }),
            &mut accumulator,
        );
        apply_content_block_start(
            &json!({
                "index": 0,
                "content_block": {
                    "type": "text"
                }
            }),
            &mut accumulator,
        );
        let mut events = Vec::new();
        apply_content_block_delta(
            &json!({
                "index": 0,
                "delta": {
                    "type": "text_delta",
                    "text": "hello"
                }
            }),
            &mut accumulator,
            &mut |event| events.push(event),
        );
        accumulator.blocks.sort_by_key(|block| block.index);

        assert!(matches!(events.first(), Some(StreamEvent::TextDelta(text)) if text == "hello"));
        assert!(matches!(
            accumulator.blocks[0].kind,
            super::OrderedBlockKind::Text(_)
        ));
        assert!(matches!(
            accumulator.blocks[1].kind,
            super::OrderedBlockKind::ToolUse(_)
        ));
    }
}
