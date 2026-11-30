//! Recovers tool calls that upstream relays leak as plain text.
//!
//! Some OpenAI-compatible relays do not translate DeepSeek's native tool-call
//! tokens into `tool_calls` deltas. They emit the raw markup as ordinary text
//! instead, so the model believes it called a tool while the client only sees
//! prose and the turn ends early. This module recognises that markup in a
//! stream and rebuilds real tool calls from it.

/// Full-width vertical line used by DeepSeek's special-token delimiters.
const BAR: char = '\u{FF5C}';

/// Accumulated tool call recovered from text markup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecoveredToolCall {
    pub name: String,
    pub arguments: String,
}

/// One piece of parsed output: either prose to forward verbatim, or a tool
/// call recovered from markup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DsmlItem {
    Text(String),
    ToolCall(RecoveredToolCall),
}

#[derive(Clone, Debug)]
struct PendingParam {
    name: String,
    is_string: bool,
    value: String,
}

#[derive(Clone, Debug)]
struct PendingInvoke {
    name: String,
    params: Vec<PendingParam>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Outside any markup: text belongs to the user.
    Prose,
    /// A delimiter was seen; waiting for the closing angle bracket.
    Tag,
    /// Inside a `<...DSML...parameter ...>` block: text is the parameter value.
    Param,
    /// Inside the markup but outside any parameter: text is padding.
    Padding,
}

/// Streaming recogniser for DeepSeek's `｜DSML｜` tool-call markup.
pub(crate) struct DsmlParser {
    buf: String,
    mode: Mode,
    invoke: Option<PendingInvoke>,
    /// True between the opening and closing markup region delimiters.
    in_region: bool,
}

impl Default for DsmlParser {
    fn default() -> Self {
        Self::new()
    }
}

impl DsmlParser {
    pub(crate) fn new() -> Self {
        Self {
            buf: String::new(),
            mode: Mode::Prose,
            invoke: None,
            in_region: false,
        }
    }

    /// Feeds one delta and returns everything that became decidable.
    pub(crate) fn feed(&mut self, delta: &str) -> Vec<DsmlItem> {
        self.buf.push_str(delta);
        let mut items = Vec::new();
        loop {
            match self.mode {
                Mode::Prose => {
                    let Some(start) = find_open_marker(&self.buf) else {
                        let keep = suffix_prefix_len(&self.buf, &open_markers());
                        let drain = self.buf.len() - keep;
                        if drain > 0 {
                            items.push(DsmlItem::Text(self.buf[..drain].to_string()));
                            self.buf.drain(..drain);
                        }
                        break;
                    };
                    if start > 0 {
                        items.push(DsmlItem::Text(self.buf[..start].to_string()));
                        self.buf.drain(..start);
                    }
                    strip_marker_prefix(&mut self.buf);
                    self.mode = Mode::Tag;
                }
                Mode::Tag => {
                    let Some(end) = self.buf.find('>') else { break };
                    let body = self.buf[..end].trim().to_string();
                    self.buf.drain(..=end);
                    if let Some(item) = self.handle_tag(&body) {
                        items.push(item);
                    }
                }
                Mode::Param => {
                    let close = close_param_marker();
                    if let Some(end) = self.buf.find(&close) {
                        let value = self.buf[..end].to_string();
                        self.buf.drain(..end);
                        if let Some(invoke) = &mut self.invoke {
                            if let Some(param) = invoke.params.last_mut() {
                                param.value.push_str(&value);
                            }
                        }
                        self.mode = Mode::Tag;
                    } else {
                        // Hold back a possible partial delimiter, forward the rest.
                        let keep = suffix_prefix_len(&self.buf, std::slice::from_ref(&close));
                        let drain = self.buf.len() - keep;
                        if drain == 0 {
                            break;
                        }
                        let value = self.buf[..drain].to_string();
                        self.buf.drain(..drain);
                        if let Some(invoke) = &mut self.invoke {
                            if let Some(param) = invoke.params.last_mut() {
                                param.value.push_str(&value);
                            }
                        }
                        break;
                    }
                }
                Mode::Padding => {
                    let Some(start) = find_open_marker(&self.buf) else {
                        let keep = suffix_prefix_len(&self.buf, &open_markers());
                        let drain = self.buf.len() - keep;
                        self.buf.drain(..drain);
                        break;
                    };
                    self.buf.drain(..start);
                    strip_marker_prefix(&mut self.buf);
                    self.mode = Mode::Tag;
                }
            }
        }
        merge_text(items)
    }

    /// Flushes whatever is left when the stream ends. Unfinished markup is
    /// dropped rather than shown to the user as garbage.
    pub(crate) fn finish(&mut self) -> Vec<DsmlItem> {
        let mut items = Vec::new();
        if self.mode == Mode::Prose && !self.buf.is_empty() {
            items.push(DsmlItem::Text(std::mem::take(&mut self.buf)));
        }
        self.buf.clear();
        merge_text(items)
    }

    /// Handles one complete tag body. Returns a recovered tool call when the
    /// tag closed a complete invoke block.
    fn handle_tag(&mut self, body: &str) -> Option<DsmlItem> {
        let body = body.trim();
        let closing = body.starts_with('/');
        let body = body.trim_start_matches('/').trim();
        let (kind, attrs) = split_kind(body);
        match (closing, kind) {
            (false, "calls") | (false, "tool_calls") => {
                self.in_region = true;
                self.invoke = None;
                self.mode = Mode::Padding;
                None
            }
            (true, "calls") | (true, "tool_calls") => {
                self.in_region = false;
                let recovered = self.invoke.take().and_then(finish_invoke);
                self.mode = Mode::Prose;
                recovered.map(DsmlItem::ToolCall)
            }
            (false, "invoke") => {
                self.in_region = true;
                let name = attribute(attrs, "name").unwrap_or_default();
                if name.is_empty() {
                    self.invoke = None;
                } else {
                    self.invoke = Some(PendingInvoke {
                        name,
                        params: Vec::new(),
                    });
                }
                self.mode = Mode::Padding;
                None
            }
            (true, "invoke") => {
                let recovered = self.invoke.take().and_then(finish_invoke);
                self.mode = Mode::Padding;
                recovered.map(DsmlItem::ToolCall)
            }
            (false, "parameter") => {
                let name = attribute(attrs, "name").unwrap_or_default();
                let is_string = attribute(attrs, "string")
                    .map(|value| value != "false")
                    .unwrap_or(true);
                if let Some(invoke) = &mut self.invoke {
                    if name.is_empty() {
                        invoke.params.push(PendingParam {
                            name: String::new(),
                            is_string,
                            value: String::new(),
                        });
                    } else {
                        invoke.params.push(PendingParam {
                            name,
                            is_string,
                            value: String::new(),
                        });
                    }
                }
                self.mode = if self.invoke.is_some() { Mode::Param } else { Mode::Padding };
                None
            }
            (true, "parameter") => {
                self.mode = if self.in_region { Mode::Padding } else { Mode::Prose };
                None
            }
            // Unknown tag: keep the region state intact and swallow the tag.
            _ => {
                self.mode = if self.in_region { Mode::Padding } else { Mode::Prose };
                None
            }
        }
    }
}

/// Joins adjacent text items so downstream consumers see one continuous run
/// of prose instead of per-delta fragments.
fn merge_text(items: Vec<DsmlItem>) -> Vec<DsmlItem> {
    let mut merged: Vec<DsmlItem> = Vec::with_capacity(items.len());
    for item in items {
        match (merged.last_mut(), item) {
            (Some(DsmlItem::Text(previous)), DsmlItem::Text(next)) => previous.push_str(&next),
            (_, item) => merged.push(item),
        }
    }
    merged.retain(|item| !matches!(item, DsmlItem::Text(text) if text.is_empty()));
    merged
}

fn finish_invoke(invoke: PendingInvoke) -> Option<RecoveredToolCall> {
    if invoke.name.is_empty() {
        return None;
    }
    let mut map = serde_json::Map::new();
    for param in invoke.params {
        if param.name.is_empty() {
            continue;
        }
        let value = if param.is_string {
            serde_json::Value::String(trim_param(&param.value).to_string())
        } else {
            let trimmed = param.value.trim();
            serde_json::from_str(trimmed).unwrap_or_else(|_| serde_json::Value::String(trimmed.into()))
        };
        map.insert(param.name, value);
    }
    Some(RecoveredToolCall {
        name: invoke.name,
        arguments: serde_json::Value::Object(map).to_string(),
    })
}

/// Trims the single leading newline the model writes after parameter tags while
/// preserving intentional indentation.
fn trim_param(value: &str) -> &str {
    value.strip_prefix('\n').unwrap_or(value)
}

/// Splits `invoke name="Read"` into (`invoke`, `name="Read"`).
fn split_kind(body: &str) -> (&str, &str) {
    match body.find(|ch: char| ch.is_whitespace()) {
        Some(index) => (&body[..index], body[index..].trim()),
        None => (body, ""),
    }
}

fn attribute(attrs: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = attrs.find(&needle)? + needle.len();
    let rest = &attrs[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn open_markers() -> Vec<String> {
    vec![format!("<{BAR}DSML{BAR}"), format!("</{BAR}DSML{BAR}")]
}

fn close_param_marker() -> String {
    format!("</{BAR}DSML{BAR} parameter>")
}

/// Finds the earliest opening marker, returning the offset of the leading `<`.
fn find_open_marker(buf: &str) -> Option<usize> {
    let open = format!("<{BAR}DSML{BAR}");
    let close = format!("</{BAR}DSML{BAR}");
    let a = buf.find(&open);
    let b = buf.find(&close);
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

fn strip_marker_prefix(buf: &mut String) {
    let open = format!("<{BAR}DSML{BAR}");
    let close = format!("</{BAR}DSML{BAR}");
    if let Some(rest) = buf.strip_prefix(&close) {
        let rest = rest.to_string();
        buf.clear();
        buf.push('/');
        buf.push_str(&rest);
        return;
    }
    if let Some(rest) = buf.strip_prefix(&open) {
        let rest = rest.to_string();
        buf.clear();
        buf.push_str(&rest);
    }
}

/// Length of the longest buffer suffix that is a proper prefix of any marker.
/// Those bytes must stay buffered because the next delta may complete them.
fn suffix_prefix_len(buf: &str, markers: &[String]) -> usize {
    let bytes = buf.as_bytes();
    let mut best = 0usize;
    for marker in markers {
        let marker = marker.as_bytes();
        let max = marker.len().saturating_sub(1).min(bytes.len());
        for len in (1..=max).rev() {
            if len <= best {
                break;
            }
            if buf.is_char_boundary(buf.len() - len) && bytes[buf.len() - len..] == marker[..len] {
                best = len;
                break;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(deltas: &[&str]) -> Vec<DsmlItem> {
        let mut parser = DsmlParser::new();
        let mut items = Vec::new();
        for delta in deltas {
            items.extend(parser.feed(delta));
        }
        items.extend(parser.finish());
        items
    }

    #[test]
    fn plain_prose_passes_through_unchanged() {
        // Each delta is forwarded as it arrives so the UI keeps streaming.
        let items = run(&["hello ", "world"]);
        let text: String = items
            .into_iter()
            .map(|item| match item {
                DsmlItem::Text(text) => text,
                DsmlItem::ToolCall(_) => panic!("plain prose produced a tool call"),
            })
            .collect();
        assert_eq!(text, "hello world");
    }

    #[test]
    fn recovers_a_tool_call_split_across_deltas() {
        let items = run(&[
            "reading.\n",
            "<\u{FF5C}DSML\u{FF5C} calls>\n",
            "<\u{FF5C}DSML\u{FF5C} invoke name=\"Read\">\n",
            "<\u{FF5C}DSML\u{FF5C} parameter name=\"path\" string=\"true\">/tmp/a.lua</\u{FF5C}DSML\u{FF5C} parameter>\n",
            "</\u{FF5C}DSML\u{FF5C} invoke>\n",
            "</\u{FF5C}DSML\u{FF5C} calls>",
        ]);
        assert_eq!(
            items,
            vec![
                DsmlItem::Text("reading.\n".into()),
                DsmlItem::ToolCall(RecoveredToolCall {
                    name: "Read".into(),
                    arguments: r#"{"path":"/tmp/a.lua"}"#.into(),
                }),
            ]
        );
    }

    #[test]
    fn parameter_values_may_contain_angle_brackets() {
        let items = run(&[
            "<\u{FF5C}DSML\u{FF5C} invoke name=\"Bash\">",
            "<\u{FF5C}DSML\u{FF5C} parameter name=\"command\" string=\"true\">echo '<x>'</\u{FF5C}DSML\u{FF5C} parameter>",
            "</\u{FF5C}DSML\u{FF5C} invoke>",
            "</\u{FF5C}DSML\u{FF5C} calls>",
        ]);
        assert_eq!(
            items,
            vec![DsmlItem::ToolCall(RecoveredToolCall {
                name: "Bash".into(),
                arguments: r#"{"command":"echo '<x>'"}"#.into(),
            })]
        );
    }

    #[test]
    fn incomplete_markup_is_dropped_instead_of_leaking() {
        let items = run(&["done.<\u{FF5C}DSML\u{FF5C} invoke name=\"Read\">"]);
        assert_eq!(items, vec![DsmlItem::Text("done.".into())]);
    }
}
