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

/// Parameter names of one tool declared in the request. Relays that strip the
/// `<...DSML...invoke name="...">` opener still leave the parameter block
/// behind, so the declared signatures are what lets a call be rebuilt.
#[derive(Clone, Debug)]
pub(crate) struct ToolSignature {
    pub name: String,
    pub properties: Vec<String>,
    pub required: Vec<String>,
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
    /// True once any markup tag was consumed, whether or not it completed a call.
    saw_markup: bool,
    /// True once prose was emitted after the first swallowed tag.
    text_after_markup: bool,
    /// Declared tools, used to name an invoke whose name tag was dropped.
    signatures: Vec<ToolSignature>,
}

impl Default for DsmlParser {
    fn default() -> Self {
        Self::new()
    }
}

impl DsmlParser {
    pub(crate) fn new() -> Self {
        Self::with_signatures(Vec::new())
    }

    pub(crate) fn with_signatures(signatures: Vec<ToolSignature>) -> Self {
        Self {
            buf: String::new(),
            mode: Mode::Prose,
            invoke: None,
            in_region: false,
            saw_markup: false,
            text_after_markup: false,
            signatures,
        }
    }

    /// True when markup was swallowed from the stream. Callers use this to
    /// detect relays that leak a tool call into prose and then end the turn.
    pub(crate) fn saw_markup(&self) -> bool {
        self.saw_markup
    }

    /// True when the swallowed markup was the last thing in the stream: no
    /// prose followed it. A relay that downgrades a tool call ends its turn
    /// like this, while a model that merely mentioned markup keeps writing.
    pub(crate) fn trailing_markup(&self) -> bool {
        self.saw_markup && !self.text_after_markup
    }

    /// Emits prose while remembering whether any text came after the markup.
    /// Whitespace does not count: relays pad the markup with newlines, and a
    /// turn that ends on `newline + closing tags` still ended on the markup.
    fn push_text(&mut self, items: &mut Vec<DsmlItem>, value: String) {
        if self.saw_markup && value.chars().any(|character| !character.is_whitespace()) {
            self.text_after_markup = true;
        }
        items.push(DsmlItem::Text(value));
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
                            let value = self.buf[..drain].to_string();
                            self.buf.drain(..drain);
                            self.push_text(&mut items, value);
                        }
                        break;
                    };
                    if start > 0 {
                        let value = self.buf[..start].to_string();
                        self.buf.drain(..start);
                        self.push_text(&mut items, value);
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
                    if let Some(end) = find_param_close(&self.buf) {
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
                        let markers = close_param_markers();
                        let keep = suffix_prefix_len(&self.buf, &markers);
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
            let value = std::mem::take(&mut self.buf);
            self.push_text(&mut items, value);
        }
        self.buf.clear();
        // The stream can also end before the closing tags arrive. Only a call
        // that already carries parameters is worth rebuilding; anything less
        // could not be executed anyway.
        let has_params = self
            .invoke
            .as_ref()
            .is_some_and(|invoke| invoke.params.iter().any(|param| !param.name.is_empty()));
        if has_params {
            if let Some(item) = self.take_invoke() {
                items.push(item);
            }
        }
        merge_text(items)
    }

    /// Closes the pending invoke, naming it from the declared signatures when
    /// the relay dropped the `name` attribute.
    fn take_invoke(&mut self) -> Option<DsmlItem> {
        let invoke = self.invoke.take()?;
        finish_invoke(invoke, &self.signatures).map(DsmlItem::ToolCall)
    }

    /// Handles one complete tag body. Returns a recovered tool call when the
    /// tag closed a complete invoke block.
    fn handle_tag(&mut self, body: &str) -> Option<DsmlItem> {
        // Reaching this point means a marker-delimited tag was found in the
        // stream, even if the tag turns out to be an orphaned close tag that
        // cannot rebuild a call. Record it so callers can tell a genuine prose
        // answer apart from markup that was silently swallowed.
        self.saw_markup = true;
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
                let recovered = self.take_invoke();
                self.mode = Mode::Prose;
                recovered
            }
            (false, "invoke") => {
                self.in_region = true;
                // An invoke without a name is kept rather than dropped: relays
                // that strip the name still leave the parameter block behind,
                // and the declared signatures can identify the tool.
                self.invoke = Some(PendingInvoke {
                    name: attribute(attrs, "name").unwrap_or_default(),
                    params: Vec::new(),
                });
                self.mode = Mode::Padding;
                None
            }
            (true, "invoke") => {
                let recovered = self.take_invoke();
                self.mode = if self.in_region {
                    Mode::Padding
                } else {
                    Mode::Prose
                };
                recovered
            }
            (false, "parameter") => {
                let name = attribute(attrs, "name").unwrap_or_default();
                let is_string = attribute(attrs, "string")
                    .map(|value| value != "false")
                    .unwrap_or(true);
                // No invoke at all: the relay ate the opener. Start an unnamed
                // one so the parameter values still stream into something.
                let invoke = self.invoke.get_or_insert_with(|| PendingInvoke {
                    name: String::new(),
                    params: Vec::new(),
                });
                invoke.params.push(PendingParam {
                    name,
                    is_string,
                    value: String::new(),
                });
                self.mode = Mode::Param;
                None
            }
            (true, "parameter") => {
                self.mode = if self.in_region {
                    Mode::Padding
                } else {
                    Mode::Prose
                };
                None
            }
            // Unknown tag: keep the region state intact and swallow the tag.
            _ => {
                self.mode = if self.in_region {
                    Mode::Padding
                } else {
                    Mode::Prose
                };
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

fn finish_invoke(invoke: PendingInvoke, signatures: &[ToolSignature]) -> Option<RecoveredToolCall> {
    // A named invoke is taken at its word. A nameless one is attributed from
    // its parameters, and then limited to the properties that tool declares:
    // models write stray arguments such as `-n` that no tool accepts.
    let (name, allowed) = if invoke.name.is_empty() {
        let signature = infer_signature(&invoke, signatures)?;
        (signature.name.clone(), Some(signature))
    } else {
        (invoke.name.clone(), None)
    };
    let mut map = serde_json::Map::new();
    for param in invoke.params {
        if param.name.is_empty() {
            continue;
        }
        if let Some(signature) = allowed {
            if !signature.properties.iter().any(|name| name == &param.name) {
                continue;
            }
        }
        let value = if param.is_string {
            serde_json::Value::String(trim_param(&param.value).to_string())
        } else {
            let trimmed = param.value.trim();
            serde_json::from_str(trimmed)
                .unwrap_or_else(|_| serde_json::Value::String(trimmed.into()))
        };
        map.insert(param.name, value);
    }
    Some(RecoveredToolCall {
        name,
        arguments: serde_json::Value::Object(map).to_string(),
    })
}

/// How many leaked parameters may fall outside the chosen tool's schema before
/// the match is refused. Relays drop tags, so one or two strays are normal;
/// more than that means the block no longer describes the tool.
const MAX_STRAY_PARAMS: usize = 2;

/// Names a nameless invoke from the tools declared in the request: the winner
/// must accept every parameter the tool requires and leave the fewest leaked
/// parameters unexplained. A tie means the block does not identify a tool, and
/// guessing would run the wrong one.
fn infer_signature<'a>(
    invoke: &PendingInvoke,
    signatures: &'a [ToolSignature],
) -> Option<&'a ToolSignature> {
    let used: Vec<&str> = invoke
        .params
        .iter()
        .map(|param| param.name.as_str())
        .filter(|name| !name.is_empty())
        .collect();
    if used.is_empty() {
        return None;
    }
    let mut best: Option<(usize, &ToolSignature)> = None;
    let mut tied = false;
    for signature in signatures {
        if signature
            .required
            .iter()
            .any(|name| !used.iter().any(|used| used == name))
        {
            continue;
        }
        let covered = used
            .iter()
            .filter(|name| {
                signature
                    .properties
                    .iter()
                    .any(|property| property == *name)
            })
            .count();
        let stray = used.len() - covered;
        match best {
            Some((best_stray, _)) if stray == best_stray => tied = true,
            Some((best_stray, _)) if stray > best_stray => {}
            _ => {
                best = Some((stray, signature));
                tied = false;
            }
        }
    }
    let (stray, signature) = best?;
    if tied || stray > MAX_STRAY_PARAMS {
        return None;
    }
    Some(signature)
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

/// Markers that end a parameter value. DeepSeek itself writes
/// `</...DSML... parameter>` with a space; relays that rewrite the markup drop
/// it, so both spellings must close the value.
fn close_param_markers() -> Vec<String> {
    vec![
        format!("</{BAR}DSML{BAR} parameter>"),
        format!("</{BAR}DSML{BAR}parameter>"),
    ]
}

/// Offset of the earliest parameter terminator in `buf`.
fn find_param_close(buf: &str) -> Option<usize> {
    close_param_markers()
        .iter()
        .filter_map(|marker| buf.find(marker.as_str()))
        .min()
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

    #[test]
    fn prose_does_not_report_markup() {
        let mut parser = DsmlParser::new();
        parser.feed("plain reasoning, no tags at all");
        parser.finish();
        assert!(!parser.saw_markup());
    }

    #[test]
    fn orphaned_closing_tags_report_markup_without_a_call() {
        // Shape seen from a relay that downgrades the dialect: the opening
        // tags are gone and only closing tags survive, so nothing can be
        // rebuilt. The parser must still report that markup was present.
        let mut parser = DsmlParser::new();
        let mut items = parser.feed("</\u{FF5C}DSML\u{FF5C} parameter>");
        items.extend(parser.feed("<parameter>"));
        items.extend(parser.feed("</\u{FF5C}DSML\u{FF5C} invoke>"));
        items.extend(parser.finish());
        assert!(
            !items
                .iter()
                .any(|item| matches!(item, DsmlItem::ToolCall(_))),
            "no call should be recovered from orphan tags"
        );
        assert!(parser.saw_markup());
    }

    #[test]
    fn recovered_call_also_reports_markup() {
        let mut parser = DsmlParser::new();
        let items = parser.feed(
            "<\u{FF5C}DSML\u{FF5C} invoke name=\"Read\">\
             <\u{FF5C}DSML\u{FF5C} parameter name=\"path\" string=\"true\">/tmp/a.lua</\u{FF5C}DSML\u{FF5C} parameter>\
             </\u{FF5C}DSML\u{FF5C} invoke>",
        );
        assert!(items
            .iter()
            .any(|item| matches!(item, DsmlItem::ToolCall(_))));
        assert!(parser.saw_markup());
    }

    #[test]
    fn markup_is_trailing_only_when_no_prose_follows() {
        let mut trailing = DsmlParser::new();
        trailing.feed("Let me read it.</\u{FF5C}DSML\u{FF5C} calls>");
        assert!(trailing.saw_markup());
        assert!(trailing.trailing_markup());

        let mut followed = DsmlParser::new();
        followed.feed("The tag </\u{FF5C}DSML\u{FF5C} calls> closes a block. ");
        followed.feed("That is all.");
        assert!(followed.saw_markup());
        assert!(!followed.trailing_markup());
    }

    fn read_signature() -> ToolSignature {
        ToolSignature {
            name: "Read".into(),
            properties: vec!["path".into(), "offset".into(), "limit".into()],
            required: vec!["path".into()],
        }
    }

    fn only_call(items: Vec<DsmlItem>) -> RecoveredToolCall {
        items
            .into_iter()
            .find_map(|item| match item {
                DsmlItem::ToolCall(call) => Some(call),
                DsmlItem::Text(_) => None,
            })
            .expect("expected a recovered tool call")
    }

    #[test]
    fn parameter_values_close_without_the_space_deepseek_writes() {
        // A relay rewrote `</|DSML| parameter>` into `</|DSML|parameter>`;
        // the value must still end there instead of swallowing the rest.
        let mut parser = DsmlParser::with_signatures(vec![read_signature()]);
        let items = parser.feed(
            "<\u{FF5C}DSML\u{FF5C} invoke name=\"Read\">\
             <\u{FF5C}DSML\u{FF5C} parameter name=\"path\" string=\"true\">/tmp/a.lua</\u{FF5C}DSML\u{FF5C}parameter>\
             </\u{FF5C}DSML\u{FF5C} invoke>",
        );
        let call = only_call(items);
        assert_eq!(call.name, "Read");
        assert_eq!(call.arguments, r#"{"path":"/tmp/a.lua"}"#);
    }

    #[test]
    fn a_nameless_invoke_is_named_from_the_declared_signatures() {
        // Verbatim shape from a relay: the region and invoke openers were
        // swallowed, the parameter block survived.
        let mut parser = DsmlParser::with_signatures(vec![
            read_signature(),
            ToolSignature {
                name: "Grep".into(),
                properties: vec!["pattern".into(), "path".into(), "output_mode".into()],
                required: vec!["pattern".into()],
            },
        ]);
        let items = parser.feed(
            "<\u{FF5C}DSML\u{FF5C} parameter name=\"path\" string=\"true\">d:\\nx.lua</\u{FF5C}DSML\u{FF5C}parameter>\n\
             <\u{FF5C}DSML\u{FF5C} parameter name=\"offset\" string=\"false\">160</\u{FF5C}DSML\u{FF5C}parameter>\n\
             <\u{FF5C}DSML\u{FF5C} parameter name=\"limit\" string=\"false\">70</\u{FF5C}DSML\u{FF5C}parameter>\n\
             </\u{FF5C}DSML\u{FF5C} invoke>\n",
        );
        let call = only_call(items);
        assert_eq!(call.name, "Read");
        let arguments: serde_json::Value = serde_json::from_str(&call.arguments).unwrap();
        assert_eq!(arguments["path"], "d:\\nx.lua");
        assert_eq!(arguments["offset"], 160);
        assert_eq!(arguments["limit"], 70);
    }

    #[test]
    fn stray_parameters_do_not_prevent_attribution() {
        // Real leaked block: Grep declares pattern/path/output_mode, but the
        // model also wrote `description` and an invented `-n`. Grep remains the
        // only tool that both needs nothing missing and explains the rest.
        let mut parser = DsmlParser::with_signatures(vec![
            read_signature(),
            ToolSignature {
                name: "Grep".into(),
                properties: vec![
                    "pattern".into(),
                    "path".into(),
                    "output_mode".into(),
                    "head_limit".into(),
                ],
                required: vec!["pattern".into()],
            },
            ToolSignature {
                name: "StrReplace".into(),
                properties: vec!["path".into(), "old_string".into(), "new_string".into()],
                required: vec!["new_string".into(), "old_string".into(), "path".into()],
            },
        ]);
        let items = parser.feed(
            "<\u{FF5C}DSML\u{FF5C} parameter name=\"description\" string=\"true\">Finds gradient usages</\u{FF5C}DSML\u{FF5C}parameter>\n\
             <\u{FF5C}DSML\u{FF5C} parameter name=\"pattern\" string=\"true\">linear-gradient</\u{FF5C}DSML\u{FF5C}parameter>\n\
             <\u{FF5C}DSML\u{FF5C} parameter name=\"path\" string=\"true\">E:\\pages</\u{FF5C}DSML\u{FF5C}parameter>\n\
             <\u{FF5C}DSML\u{FF5C} parameter name=\"output_mode\" string=\"true\">content</\u{FF5C}DSML\u{FF5C}parameter>\n\
             <\u{FF5C}DSML\u{FF5C} parameter name=\"-n\" string=\"false\">true</\u{FF5C}DSML\u{FF5C}parameter>\n\
             </\u{FF5C}DSML\u{FF5C} invoke>\n",
        );
        let call = only_call(items);
        assert_eq!(call.name, "Grep");
        let arguments: serde_json::Value = serde_json::from_str(&call.arguments).unwrap();
        assert_eq!(arguments["pattern"], "linear-gradient");
        assert_eq!(arguments["output_mode"], "content");
        // Arguments the tool does not declare are dropped, not forwarded.
        assert!(arguments.get("description").is_none());
        assert!(arguments.get("-n").is_none());
    }

    #[test]
    fn an_ambiguous_nameless_invoke_is_not_guessed() {
        // Both tools accept only `path`, so the tool cannot be identified and
        // guessing would run the wrong one.
        let mut parser = DsmlParser::with_signatures(vec![
            read_signature(),
            ToolSignature {
                name: "ListDir".into(),
                properties: vec!["path".into()],
                required: vec!["path".into()],
            },
        ]);
        let items = parser.feed(
            "<\u{FF5C}DSML\u{FF5C} parameter name=\"path\" string=\"true\">/tmp</\u{FF5C}DSML\u{FF5C}parameter>\n\
             </\u{FF5C}DSML\u{FF5C} invoke>\n",
        );
        assert!(!items
            .iter()
            .any(|item| matches!(item, DsmlItem::ToolCall(_))));
        assert!(parser.saw_markup());
    }

    #[test]
    fn an_invoke_that_lost_its_name_but_keeps_required_params_is_rebuilt() {
        // `command` is required by Shell and only Shell, so the call survives
        // even though every other parameter is missing.
        let mut parser = DsmlParser::with_signatures(vec![ToolSignature {
            name: "Shell".into(),
            properties: vec!["command".into(), "description".into()],
            required: vec!["command".into()],
        }]);
        let items = parser.feed(
            "<\u{FF5C}DSML\u{FF5C} parameter name=\"command\" string=\"true\">ls -la</\u{FF5C}DSML\u{FF5C}parameter>\n\
             </\u{FF5C}DSML\u{FF5C} invoke>\n",
        );
        let call = only_call(items);
        assert_eq!(call.name, "Shell");
    }
}
