//! Implements the OpenAI Chat Completions provider adapter.
use std::collections::BTreeMap;

use async_stream::try_stream;
use base64::{engine::general_purpose::STANDARD, Engine};
use eventsource_stream::Eventsource;
use futures_util::StreamExt;
use serde_json::{json, Map, Value};

use crate::{
    config::ProviderConfig,
    model::{
        ContentPart, ModelInvocation, ModelLatency, ProjectedContent, ProjectedMessage, Role,
        ToolCallContent, ToolDefinition, Usage,
    },
    Error, Result,
};

use super::{
    apply_body_allowlist, apply_openai_prompt_cache_key,
    attempt::{send_once, Attempt},
    dsml::{DsmlItem, DsmlParser, RecoveredToolCall, ToolSignature},
    map_sse_error, merge_extra_params, provider_event_error,
    recorder::recorded_headers,
    CallRecorder, FinishReason, ModelEvent, Provider, ProviderStream,
};

#[derive(Default)]
struct ChatToolState {
    call_id: String,
    name: String,
    arguments: String,
    emitted_arguments: usize,
    started: bool,
}

pub struct OpenAiChatProvider {
    client: reqwest::Client,
    config: ProviderConfig,
    recorder: Option<CallRecorder>,
}

impl OpenAiChatProvider {
    pub fn new(client: reqwest::Client, config: ProviderConfig) -> Self {
        Self {
            client,
            config,
            recorder: None,
        }
    }

    pub fn with_recorder(mut self, recorder: Option<CallRecorder>) -> Self {
        self.recorder = recorder;
        self
    }
}

impl Provider for OpenAiChatProvider {
    fn stream(
        &self,
        invocation: ModelInvocation,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> ProviderStream {
        let client = self.client.clone();
        let config = self.config.clone();
        let recorder = self.recorder.clone();
        Box::pin(try_stream! {
            let ModelInvocation { call_id, request, .. } = invocation;
            tracing::debug!(
                model = %request.model.model_id,
                call_id = %call_id,
                history_len = request.history.len(),
                tools_count = request.prompt.tools.len(),
                "OpenAI Chat provider stream started"
            );
            let messages = openai_chat_messages(&request.prompt.instructions, &request.history)?;
            let mut body = json!({
                "model": request.model.model_id,
                "messages": messages,
                "stream": true,
                "stream_options": {"include_usage": true}
            });
            if !request.prompt.tools.is_empty() {
                body["tools"] = json!(request.prompt.tools.iter().map(|tool| json!({"type":"function","function":{
                    "name": tool.name, "description": tool.description, "parameters": tool.parameters
                }})).collect::<Vec<_>>());
            }
            apply_model(&mut body, &request.model, config.max_output_tokens)?;
            merge_extra_params(&mut body, &request.model.extra_params)?;
            apply_openai_prompt_cache_key(&mut body, &request.model.model_id)?;
            apply_body_allowlist(&mut body, config.allowed_body_fields.as_ref())?;
            let request_headers = recorded_headers(&config, &[("content-type", "application/json")]);
            if let Some(recorder) = &recorder {
                recorder.request(request_headers.clone(), &body).await?;
            }
            let attempt = send_once(
                "OpenAI Chat",
                || client.post(&config.request_url)
                    .bearer_auth(&config.api_key).headers(config.custom_headers.clone()).json(&body),
                &cancellation,
                recorder.as_ref(),
            ).await?;
            let Attempt::Response(response) = attempt else { return };
            yield ModelEvent::Start { model_call_id: call_id };
            let chunk_recorder = recorder.clone();
            let chunks = response.bytes_stream()
                .map(|chunk| chunk.map_err(Error::from))
                .then(move |chunk| {
                    let recorder = chunk_recorder.clone();
                    async move {
                        let chunk = chunk?;
                        if let Some(recorder) = recorder { recorder.response_chunk(&chunk).await?; }
                        Ok::<_, Error>(chunk)
                    }
                });
            let source = chunks.eventsource();
            futures_util::pin_mut!(source);
            let mut text_open = false;
            let mut thinking_open = false;
            let mut reasoning = String::new();
            let mut tools = BTreeMap::<usize, ChatToolState>::new();
            let mut recovered: Vec<RecoveredToolCall> = Vec::new();
            // Declared signatures let a leaked invoke that lost its `name`
            // attribute still be attributed to the right tool.
            let signatures = tool_signatures(&request.prompt.tools);
            let mut dsml_thinking = config
                .recover_text_tool_calls
                .then(|| DsmlParser::with_signatures(signatures.clone()));
            let mut dsml_text = config
                .recover_text_tool_calls
                .then(|| DsmlParser::with_signatures(signatures));
            let mut final_usage = None;
            let mut finish = None;
            let mut saw_done_marker = false;
            let mut loop_iteration: u64 = 0;
            loop {
                loop_iteration += 1;
                let event = tokio::select! {
                    _ = cancellation.cancelled() => {
                        tracing::debug!(
                            iteration = loop_iteration,
                            saw_done_marker,
                            tool_count = tools.len(),
                            "OpenAI Chat stream cancelled"
                        );
                        return;
                    }
                    event = source.next() => event,
                };
                let Some(event) = event else {
                    tracing::debug!(
                        iteration = loop_iteration,
                        saw_done_marker,
                        "OpenAI Chat SSE stream ended"
                    );
                    break;
                };
                let event = event.map_err(|error| {
                    tracing::debug!(iteration = loop_iteration, error = %error, "OpenAI Chat SSE event failed");
                    map_sse_error("OpenAI Chat", error)
                })?;
                if event.data == "[DONE]" { saw_done_marker = true; break; }
                let value: Value = serde_json::from_str(&event.data)?;
                if let Some(error) = provider_event_error("OpenAI Chat", &value) {
                    Err(error)?;
                }
                if let Some(usage) = value.get("usage").filter(|value| !value.is_null()) {
                    final_usage = Some(openai_usage(usage));
                }
                let Some(choice) = value.get("choices").and_then(Value::as_array).and_then(|values| values.first()) else { continue; };
                let delta = choice.get("delta").unwrap_or(&Value::Null);
                if let Some(reasoning_delta) = delta.get("reasoning_content").or_else(|| delta.get("reasoning")).and_then(Value::as_str).filter(|text| !text.is_empty()) {
                    match dsml_thinking.as_mut() {
                        Some(parser) => {
                            for item in parser.feed(reasoning_delta) {
                                match item {
                                    DsmlItem::Text(text) => {
                                        if text.is_empty() { continue; }
                                        if !thinking_open { thinking_open = true; yield ModelEvent::ThinkingStart; }
                                        reasoning.push_str(&text);
                                        yield ModelEvent::ThinkingDelta(text);
                                    }
                                    DsmlItem::ToolCall(call) => recovered.push(call),
                                }
                            }
                        }
                        None => {
                            if !thinking_open { thinking_open = true; yield ModelEvent::ThinkingStart; }
                            reasoning.push_str(reasoning_delta);
                            yield ModelEvent::ThinkingDelta(reasoning_delta.into());
                        }
                    }
                }
                if let Some(content) = delta.get("content").and_then(Value::as_str).filter(|text| !text.is_empty()) {
                    match dsml_text.as_mut() {
                        Some(parser) => {
                            for item in parser.feed(content) {
                                match item {
                                    DsmlItem::Text(text) => {
                                        if text.is_empty() { continue; }
                                        if thinking_open { thinking_open = false; yield ModelEvent::ThinkingEnd; }
                                        if !text_open { text_open = true; yield ModelEvent::TextStart; }
                                        yield ModelEvent::TextDelta(text);
                                    }
                                    DsmlItem::ToolCall(call) => recovered.push(call),
                                }
                            }
                        }
                        None => {
                            if thinking_open { thinking_open = false; yield ModelEvent::ThinkingEnd; }
                            if !text_open { text_open = true; yield ModelEvent::TextStart; }
                            yield ModelEvent::TextDelta(content.into());
                        }
                    }
                }
                if let Some(tool_deltas) = delta.get("tool_calls").and_then(Value::as_array) {
                    for (position, tool) in tool_deltas.iter().enumerate() {
                        let index = tool.get("index").and_then(Value::as_u64).map_or(position, |index| index as usize);
                        let id = tool.get("id").and_then(Value::as_str);
                        let function = tool.get("function").unwrap_or(&Value::Null);
                        let name = function.get("name").and_then(Value::as_str);
                        let arguments = function.get("arguments").and_then(Value::as_str);
                        for event in update_chat_tool(index, id, name, arguments, &mut tools) { yield event; }
                    }
                }
                if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                    finish = Some(map_finish(reason, !tools.is_empty() || !recovered.is_empty()));
                }
            }
            if let Some(parser) = dsml_thinking.as_mut() {
                for item in parser.finish() {
                    match item {
                        DsmlItem::Text(text) => {
                            if text.is_empty() { continue; }
                            if !thinking_open { thinking_open = true; yield ModelEvent::ThinkingStart; }
                            reasoning.push_str(&text);
                            yield ModelEvent::ThinkingDelta(text);
                        }
                        DsmlItem::ToolCall(call) => recovered.push(call),
                    }
                }
            }
            if let Some(parser) = dsml_text.as_mut() {
                for item in parser.finish() {
                    match item {
                        DsmlItem::Text(text) => {
                            if text.is_empty() { continue; }
                            if thinking_open { thinking_open = false; yield ModelEvent::ThinkingEnd; }
                            if !text_open { text_open = true; yield ModelEvent::TextStart; }
                            yield ModelEvent::TextDelta(text);
                        }
                        DsmlItem::ToolCall(call) => recovered.push(call),
                    }
                }
            }
            if thinking_open { yield ModelEvent::ThinkingEnd; }
            if text_open { yield ModelEvent::TextEnd; }
            let next_index = tools.keys().next_back().map_or(0, |index| index + 1);
            for (offset, call) in recovered.iter().enumerate() {
                let index = next_index + offset;
                let call_id = format!("call-{index}");
                yield ModelEvent::ToolCallStart { index, call_id, name: call.name.clone() };
                if !call.arguments.is_empty() {
                    yield ModelEvent::ToolCallArgumentsDelta { index, delta: call.arguments.clone() };
                }
                yield ModelEvent::ToolCallEnd { index };
            }
            let has_tools = !tools.is_empty() || !recovered.is_empty();
            // Some relays downgrade DeepSeek's native tool-call dialect into
            // plain text and then close the turn with `finish_reason=stop`.
            // The leaked markup is usually asymmetric (orphaned closing tags,
            // `invoke` without a name), so no call can be rebuilt from it.
            // Without this check the cycle yields an empty assistant message
            // and the run reports Completed, which reaches the user as the task
            // stopping for no reason. Fail the attempt instead so the engine
            // retries from the checkpoint.
            //
            // Two shapes are covered: the markup lands in `reasoning_content`
            // and nothing else is produced, or it lands at the very end of the
            // visible answer with no prose after it. A genuine answer that
            // merely mentions markup keeps writing afterwards and is left alone.
            let markup_ended_answer =
                dsml_text.as_ref().is_some_and(DsmlParser::trailing_markup);
            let markup_replaced_answer = !text_open
                && dsml_thinking.as_ref().is_some_and(DsmlParser::saw_markup);
            // A truncated attempt (`length`) is a different failure and would
            // only burn retries here, so it is left to the normal path.
            let turn_ended_early = finish.is_none_or(|reason| reason == FinishReason::Stop);
            if !has_tools && turn_ended_early && (markup_ended_answer || markup_replaced_answer) {
                tracing::warn!(
                    reasoning_chars = reasoning.len(),
                    recovered_calls = recovered.len(),
                    in_answer = markup_ended_answer,
                    "OpenAI Chat swallowed tool-call markup without emitting a call"
                );
                Err(Error::Provider(
                    "OpenAI Chat dropped a tool call into text without emitting it".into(),
                ))?;
            }
            for (index, tool) in &mut tools {
                if !tool.started {
                    if tool.name.is_empty() {
                        Err(Error::Provider("OpenAI Chat tool call is missing name".into()))?;
                    }
                    if tool.call_id.is_empty() {
                        tool.call_id = format!("call-{index}");
                    }
                    tool.started = true;
                    yield ModelEvent::ToolCallStart { index: *index, call_id: tool.call_id.clone(), name: tool.name.clone() };
                    if !tool.arguments.is_empty() {
                        tool.emitted_arguments = tool.arguments.len();
                        yield ModelEvent::ToolCallArgumentsDelta { index: *index, delta: tool.arguments.clone() };
                    }
                }
                yield ModelEvent::ToolCallEnd { index: *index };
            }
            if let Some(usage) = final_usage { yield ModelEvent::Usage(usage); }
            if !reasoning.is_empty() {
                yield ModelEvent::ProviderReplayState(crate::model::ProviderReplayState {
                    provider_kind: "openai_chat".into(),
                    value: json!({"reasoning_content": reasoning}),
                });
            }
            let finish = finish.or_else(|| saw_done_marker.then_some(if has_tools { FinishReason::ToolUse } else { FinishReason::Stop }))
                .ok_or_else(|| Error::Provider("OpenAI Chat stream ended without finish_reason".into()))?;
            yield ModelEvent::Done(finish);
        })
    }
}

/// Collects the parameter names each declared tool accepts. Relays that strip
/// `<...DSML...invoke name="...">` leave the parameter block behind, so this is
/// what lets such a call be attributed to the tool the model meant.
fn tool_signatures(tools: &[ToolDefinition]) -> Vec<ToolSignature> {
    tools
        .iter()
        .map(|tool| {
            let properties = tool
                .parameters
                .get("properties")
                .and_then(Value::as_object)
                .map(|properties| properties.keys().cloned().collect())
                .unwrap_or_default();
            let required = tool
                .parameters
                .get("required")
                .and_then(Value::as_array)
                .map(|required| {
                    required
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            ToolSignature {
                name: tool.name.clone(),
                properties,
                required,
            }
        })
        .collect()
}

fn apply_model(
    body: &mut Value,
    model: &crate::model::ModelSpec,
    route_max_output_tokens: Option<u64>,
) -> Result<()> {
    let object = body
        .as_object_mut()
        .ok_or_else(|| Error::Provider("OpenAI Chat request body is not an object".into()))?;
    if let Some(max) = model.max_output_tokens.or(route_max_output_tokens) {
        object.insert("max_completion_tokens".into(), json!(max));
    }
    if let Some(effort) = &model.reasoning.effort {
        object.insert("reasoning_effort".into(), json!(effort));
    }
    if model.latency == ModelLatency::Fast {
        object.insert("service_tier".into(), json!("fast"));
    }
    Ok(())
}

fn openai_chat_messages(instructions: &str, messages: &[ProjectedMessage]) -> Result<Vec<Value>> {
    let mut output = Vec::with_capacity(messages.len() + usize::from(!instructions.is_empty()));
    if !instructions.is_empty() {
        output.push(json!({"role": "system", "content": instructions}));
    }
    for message in messages {
        let mut value = Map::new();
        value.insert(
            "role".into(),
            Value::String(role_name(&message.role).into()),
        );
        match &message.content {
            ProjectedContent::Parts(parts) => {
                value.insert("content".into(), chat_content(&message.role, parts)?);
            }
            ProjectedContent::Assistant {
                text,
                replay_state,
                calls,
                ..
            } => {
                let replay_reasoning = replay_state
                    .as_ref()
                    .filter(|state| state.provider_kind == "openai_chat")
                    .and_then(|state| state.value.get("reasoning_content"))
                    .and_then(Value::as_str)
                    .filter(|reasoning| !reasoning.is_empty());

                // Chat Completions rejects an empty assistant content string. Tool-call
                // assistant messages use null content, while an assistant with no visible
                // content at all does not need to be sent.
                if text.is_empty() && calls.is_empty() && replay_reasoning.is_none() {
                    continue;
                }
                value.insert(
                    "content".into(),
                    if text.is_empty() {
                        Value::Null
                    } else {
                        Value::String(text.clone())
                    },
                );
                if let Some(reasoning) = replay_reasoning {
                    value.insert("reasoning_content".into(), Value::String(reasoning.into()));
                }
                if !calls.is_empty() {
                    value.insert(
                        "tool_calls".into(),
                        Value::Array(
                            calls
                                .iter()
                                .map(openai_tool_call)
                                .collect::<Result<Vec<_>>>()?,
                        ),
                    );
                }
            }
            ProjectedContent::ToolResult(result) => {
                value.insert(
                    "content".into(),
                    if result.provider_parts.is_empty() {
                        Value::String(result.content.clone())
                    } else {
                        chat_content(&Role::User, &result.provider_parts)?
                    },
                );
                value.insert("tool_call_id".into(), Value::String(result.call_id.clone()));
            }
        }
        output.push(Value::Object(value));
    }
    Ok(output)
}

fn chat_content(_role: &Role, parts: &[ContentPart]) -> Result<Value> {
    let mut text = String::new();
    let mut only_text = true;
    for part in parts {
        match part {
            ContentPart::Text { text: part } => text.push_str(part),
            ContentPart::Image { .. } => {
                only_text = false;
                break;
            }
        }
    }
    if only_text {
        return Ok(Value::String(text));
    }
    Ok(Value::Array(
        parts
            .iter()
            .map(|part| match part {
                ContentPart::Text { text } => Ok(json!({"type":"text", "text":text})),
                ContentPart::Image { mime_type, data } => Ok(json!({
                    "type":"image_url",
                    "image_url":{"url":format!(
                        "data:{mime_type};base64,{}",
                        STANDARD.encode(data)
                    )},
                })),
            })
            .collect::<Result<Vec<_>>>()?,
    ))
}

fn openai_tool_call(call: &ToolCallContent) -> Result<Value> {
    Ok(json!({
        "id": call.call_id,
        "type": "function",
        "function": {
            "name": call.name,
            "arguments": serde_json::to_string(&call.arguments)?,
        }
    }))
}

fn role_name(role: &Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn map_finish(value: &str, has_tools: bool) -> FinishReason {
    match value {
        "tool_calls" | "function_call" => FinishReason::ToolUse,
        "length" => FinishReason::Length,
        "content_filter" => FinishReason::Stop,
        // Observed tool calls outrank ordinary or unknown stop labels because
        // OpenAI-compatible servers commonly emit tools with `stop`.
        _ if has_tools => FinishReason::ToolUse,
        _ => FinishReason::Stop,
    }
}

fn update_chat_tool(
    index: usize,
    call_id: Option<&str>,
    name: Option<&str>,
    arguments: Option<&str>,
    tools: &mut BTreeMap<usize, ChatToolState>,
) -> Vec<ModelEvent> {
    let tool = tools.entry(index).or_default();
    if let Some(call_id) = call_id {
        merge_chat_fragment(&mut tool.call_id, call_id);
    }
    if let Some(name) = name {
        merge_chat_fragment(&mut tool.name, name);
    }
    if let Some(arguments) = arguments {
        tool.arguments.push_str(arguments);
    }

    let mut events = Vec::new();
    if !tool.started && !tool.call_id.is_empty() && !tool.name.is_empty() {
        tool.started = true;
        events.push(ModelEvent::ToolCallStart {
            index,
            call_id: tool.call_id.clone(),
            name: tool.name.clone(),
        });
    }
    if tool.started && tool.emitted_arguments < tool.arguments.len() {
        let delta = tool.arguments[tool.emitted_arguments..].to_string();
        tool.emitted_arguments = tool.arguments.len();
        events.push(ModelEvent::ToolCallArgumentsDelta { index, delta });
    }
    events
}

fn merge_chat_fragment(target: &mut String, fragment: &str) {
    if target == fragment || target.ends_with(fragment) {
        return;
    }
    if fragment.starts_with(target.as_str()) {
        *target = fragment.into();
    } else {
        target.push_str(fragment);
    }
}

pub(crate) fn openai_usage(value: &Value) -> Usage {
    let input_tokens = value.get("prompt_tokens").and_then(Value::as_u64);
    Usage {
        input_tokens,
        context_input_tokens: input_tokens,
        output_tokens: value.get("completion_tokens").and_then(Value::as_u64),
        total_tokens: value.get("total_tokens").and_then(Value::as_u64),
        cache_read_tokens: value
            .pointer("/prompt_tokens_details/cached_tokens")
            .and_then(Value::as_u64),
        cache_write_tokens: None,
        reasoning_tokens: value
            .pointer("/completion_tokens_details/reasoning_tokens")
            .and_then(Value::as_u64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_tool_calls_outrank_ordinary_stop_reasons() {
        assert_eq!(map_finish("stop", true), FinishReason::ToolUse);
        assert_eq!(map_finish("", true), FinishReason::ToolUse);
    }

    #[test]
    fn content_filter_never_executes_observed_tool_calls() {
        assert_eq!(map_finish("content_filter", true), FinishReason::Stop);
        assert_eq!(map_finish("content_filter", false), FinishReason::Stop);
    }

    #[test]
    fn finish_reason_mapping_without_tool_calls_is_unchanged() {
        assert_eq!(map_finish("stop", false), FinishReason::Stop);
        assert_eq!(map_finish("content_filter", false), FinishReason::Stop);
        assert_eq!(map_finish("", false), FinishReason::Stop);
        assert_eq!(map_finish("tool_calls", false), FinishReason::ToolUse);
        assert_eq!(map_finish("function_call", false), FinishReason::ToolUse);
    }

    #[test]
    fn a_truncated_response_stays_truncated_even_with_tool_calls() {
        assert_eq!(map_finish("length", true), FinishReason::Length);
        assert_eq!(map_finish("length", false), FinishReason::Length);
    }

    /// Serves one fixed SSE body so the adapter can be exercised end to end.
    async fn serve_sse(body: &'static str) -> String {
        use axum::{routing::post, Router};
        let app = Router::new().route(
            "/v1/chat/completions",
            post(move || async move {
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    body,
                )
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{address}/v1/chat/completions")
    }

    fn invocation() -> ModelInvocation {
        ModelInvocation {
            call_id: "call-1".into(),
            run_id: "run-1".into(),
            conversation_id: "conversation-1".into(),
            provider_call_index: 0,
            request: crate::model::ModelRequest {
                prompt: crate::model::PromptSpec {
                    instructions: "test".into(),
                    tools: vec![crate::model::ToolDefinition {
                        name: "Read".into(),
                        description: "Read a file".into(),
                        parameters: json!({
                            "type": "object",
                            "properties": {
                                "path": {"type": "string"},
                                "offset": {"type": "integer"},
                                "limit": {"type": "integer"}
                            },
                            "required": ["path"]
                        }),
                    }],
                },
                model: crate::model::ModelSpec::new("deepseek-v4"),
                history: Vec::new(),
            },
        }
    }

    fn provider(url: String) -> OpenAiChatProvider {
        OpenAiChatProvider::new(
            reqwest::Client::new(),
            crate::config::ProviderConfig {
                kind: crate::config::ProviderKind::OpenAiChat,
                request_url: url,
                api_key: "test-key".into(),
                custom_headers: reqwest::header::HeaderMap::new(),
                max_output_tokens: None,
                request_timeout: std::time::Duration::from_secs(10),
                allowed_body_fields: None,
                recover_text_tool_calls: true,
            },
        )
    }

    struct Collected {
        tool_names: Vec<String>,
        done: Option<FinishReason>,
        failure: Option<String>,
    }

    async fn collect(url: String) -> Collected {
        let mut stream =
            provider(url).stream(invocation(), tokio_util::sync::CancellationToken::new());
        let mut collected = Collected {
            tool_names: Vec::new(),
            done: None,
            failure: None,
        };
        while let Some(item) = stream.next().await {
            match item {
                Ok(ModelEvent::ToolCallStart { name, .. }) => collected.tool_names.push(name),
                Ok(ModelEvent::Done(reason)) => collected.done = Some(reason),
                Ok(_) => {}
                Err(error) => {
                    collected.failure = Some(error.to_string());
                    break;
                }
            }
        }
        collected
    }

    #[tokio::test]
    async fn leaked_markup_without_a_call_fails_the_attempt() {
        // Shape produced by relays that flatten the dialect into prose: no
        // opening tag, no invoke name, finish_reason=stop and empty content.
        let url = serve_sse(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan\\n</\u{FF5C}DSML\u{FF5C} parameter>\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"</\u{FF5C}DSML\u{FF5C} invoke>\"},\"finish_reason\":\"stop\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .await;
        let collected = collect(url).await;
        assert_eq!(
            collected.done, None,
            "a swallowed call must not complete the cycle"
        );
        let failure = collected
            .failure
            .expect("leaked markup must surface an error");
        assert!(
            failure.contains("dropped a tool call"),
            "unexpected error: {failure}"
        );
    }

    #[tokio::test]
    async fn a_recovered_call_does_not_fail_the_attempt() {
        let url = serve_sse(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"plan\\n<\u{FF5C}DSML\u{FF5C} invoke name=\\\"Read\\\">\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"<\u{FF5C}DSML\u{FF5C} parameter name=\\\"path\\\" string=\\\"true\\\">/tmp/a.lua</\u{FF5C}DSML\u{FF5C} parameter>\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"</\u{FF5C}DSML\u{FF5C} invoke>\"},\"finish_reason\":\"stop\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .await;
        let collected = collect(url).await;
        assert_eq!(collected.failure, None, "a rebuilt call is not a failure");
        assert_eq!(collected.tool_names, vec!["Read".to_string()]);
        assert_eq!(collected.done, Some(FinishReason::ToolUse));
    }

    #[tokio::test]
    async fn a_nameless_invoke_is_rebuilt_from_the_declared_tools() {
        // Verbatim shape taken from a real relayed stream: the model's tool
        // call arrives as reasoning text, the region and `invoke` openers are
        // stripped and the parameter close tag lost its space. The run used to
        // end here with an empty assistant message.
        let url = serve_sse(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Let me read nx.lua.\\n\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"<\u{FF5C}DSML\u{FF5C} parameter name=\\\"path\\\" string=\\\"true\\\">d:\\\\nx.lua</\u{FF5C}DSML\u{FF5C}parameter>\\n\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"<\u{FF5C}DSML\u{FF5C} parameter name=\\\"offset\\\" string=\\\"false\\\">160</\u{FF5C}DSML\u{FF5C}parameter>\\n\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"</\u{FF5C}DSML\u{FF5C} invoke>\"},\"finish_reason\":\"stop\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .await;
        let collected = collect(url).await;
        assert_eq!(collected.failure, None, "a rebuilt call is not a failure");
        assert_eq!(collected.tool_names, vec!["Read".to_string()]);
        assert_eq!(collected.done, Some(FinishReason::ToolUse));
    }

    #[tokio::test]
    async fn plain_prose_answers_still_complete() {
        let url = serve_sse(
            "data: {\"choices\":[{\"delta\":{\"content\":\"all done\"},\"finish_reason\":\"stop\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .await;
        let collected = collect(url).await;
        assert_eq!(collected.failure, None);
        assert_eq!(collected.done, Some(FinishReason::Stop));
    }

    #[tokio::test]
    async fn markup_ending_the_visible_answer_fails_the_attempt() {
        // Verbatim shape seen when the relay put the call in `content` rather
        // than `reasoning_content`: a long stretch of prose, then nothing but
        // orphaned closing tags. The answer is non-empty, yet the turn really
        // did end on a swallowed tool call.
        let url = serve_sse(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Let me read writer.lua 84-165.\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"content\":\"</\u{FF5C}DSML\u{FF5C} parameter>\\n</\u{FF5C}DSML\u{FF5C} invoke>\\n</\u{FF5C}DSML\u{FF5C} calls>\"},\"finish_reason\":\"stop\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .await;
        let collected = collect(url).await;
        assert_eq!(
            collected.done, None,
            "a swallowed call must not complete the cycle"
        );
        let failure = collected
            .failure
            .expect("markup at the end must surface an error");
        assert!(
            failure.contains("dropped a tool call"),
            "unexpected error: {failure}"
        );
    }

    #[tokio::test]
    async fn prose_after_a_markup_mention_still_completes() {
        // A real answer that merely mentions the dialect keeps writing after
        // the tag, so it must not be mistaken for a swallowed call.
        let url = serve_sse(
            "data: {\"choices\":[{\"delta\":{\"content\":\"The tag </\u{FF5C}DSML\u{FF5C} calls> closes a block. \"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"content\":\"That is all.\"},\"finish_reason\":\"stop\"}]}\n\n\
             data: [DONE]\n\n",
        )
        .await;
        let collected = collect(url).await;
        assert_eq!(
            collected.failure, None,
            "an answer with prose after the tag is fine"
        );
        assert_eq!(collected.done, Some(FinishReason::Stop));
    }
}
