use crate::Diagnostic;

const RESULT_VERSION: i64 = 1;
const INDENT: &str = "    ";

#[derive(Clone, Debug, PartialEq)]
pub enum CommandValue {
    Null,
    Bool(bool),
    Integer(i64),
    Float(f64),
    String(String),
    List(Vec<CommandValue>),
    Dictionary(Vec<(String, CommandValue)>),
}

impl CommandValue {
    pub fn dictionary(entries: Vec<(String, CommandValue)>) -> Self {
        Self::Dictionary(entries)
    }

    pub fn strings(values: impl IntoIterator<Item = String>) -> Self {
        Self::List(values.into_iter().map(Self::String).collect())
    }

    pub fn from_jval(value: &crate::JVal) -> Self {
        match value {
            crate::JVal::Null => Self::Null,
            crate::JVal::Bool(value) => Self::Bool(*value),
            crate::JVal::Int(value) => Self::Integer(*value),
            crate::JVal::Float(value) => Self::Float(*value),
            crate::JVal::Str(value) => Self::String(value.clone()),
            crate::JVal::Arr(values) => Self::List(values.iter().map(Self::from_jval).collect()),
            crate::JVal::Obj(entries) => Self::Dictionary(
                entries
                    .iter_pairs()
                    .map(|(key, value)| (key.clone(), Self::from_jval(value)))
                    .collect(),
            ),
        }
    }

    fn validate(&self) -> Result<(), String> {
        match self {
            Self::Float(value) if !value.is_finite() => {
                Err("command result contains a non-finite float".to_string())
            }
            Self::List(values) => values.iter().try_for_each(Self::validate),
            Self::Dictionary(entries) => {
                let mut keys = Vec::with_capacity(entries.len());
                for (key, value) in entries {
                    if keys.contains(&key.as_str()) {
                        return Err(format!("command result contains duplicate key {key:?}"));
                    }
                    keys.push(key.as_str());
                    value.validate()?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn write_json(&self, output: &mut String) {
        match self {
            Self::Null => output.push_str("null"),
            Self::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
            Self::Integer(value) => output.push_str(&value.to_string()),
            Self::Float(value) => output.push_str(&crate::julia_float_repr(*value)),
            Self::String(value) => write_json_string(output, value),
            Self::List(values) => {
                output.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        output.push(',');
                    }
                    value.write_json(output);
                }
                output.push(']');
            }
            Self::Dictionary(entries) => {
                output.push('{');
                for (index, (key, value)) in entries.iter().enumerate() {
                    if index > 0 {
                        output.push(',');
                    }
                    write_json_string(output, key);
                    output.push(':');
                    value.write_json(output);
                }
                output.push('}');
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CommandResult {
    command: String,
    exit_code: i32,
    data: CommandValue,
    diagnostics: Vec<Diagnostic>,
}

impl CommandResult {
    pub fn new(
        command: impl Into<String>,
        exit_code: i32,
        data: CommandValue,
        diagnostics: Vec<Diagnostic>,
    ) -> Result<Self, String> {
        let command = command.into();
        if command.is_empty() {
            return Err("command result command is empty".to_string());
        }
        if !matches!(data, CommandValue::Null | CommandValue::Dictionary(_)) {
            return Err("command result data must be a dictionary or null".to_string());
        }
        data.validate()?;

        Ok(Self {
            command,
            exit_code,
            data,
            diagnostics,
        })
    }

    pub fn render(&self, renderer: &dyn ResultRenderer) -> String {
        renderer.render(self)
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }

    pub fn data(&self) -> &CommandValue {
        &self.data
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

pub trait ResultRenderer {
    fn render(&self, result: &CommandResult) -> String;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct JsonResultRenderer;

impl ResultRenderer for JsonResultRenderer {
    fn render(&self, result: &CommandResult) -> String {
        let mut output = format!("{{\"version\":{RESULT_VERSION},\"command\":");
        write_json_string(&mut output, &result.command);
        output.push_str(",\"exitCode\":");
        output.push_str(&result.exit_code.to_string());
        output.push_str(",\"data\":");
        result.data.write_json(&mut output);
        output.push_str(",\"diagnostics\":[");
        for (index, diagnostic) in result.diagnostics.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            write_json_diagnostic(&mut output, diagnostic);
        }
        output.push_str("]}");
        output
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NestedTextResultRenderer;

impl ResultRenderer for NestedTextResultRenderer {
    fn render(&self, result: &CommandResult) -> String {
        let mut output = String::new();
        let mut path = Vec::new();
        if let CommandValue::Dictionary(entries) = &result.data {
            if result.command == "dor" {
                write_dor_dictionary(&mut output, entries, &mut path);
            } else {
                write_dictionary(&mut output, entries, 0, &mut path);
            }
        }
        if !result.diagnostics.is_empty() {
            write_nested_entry(
                &mut output,
                "diagnostics",
                &CommandValue::List(result.diagnostics.iter().map(diagnostic_value).collect()),
                0,
                &mut path,
            );
        }
        output
    }
}

fn diagnostic_value(diagnostic: &Diagnostic) -> CommandValue {
    let mut entries = vec![
        (
            "severity".to_string(),
            CommandValue::String(diagnostic.severity.as_str().to_string()),
        ),
        (
            "code".to_string(),
            CommandValue::String(diagnostic.code.as_str().to_string()),
        ),
        (
            "issue".to_string(),
            CommandValue::String(diagnostic.issue.clone()),
        ),
    ];
    if !diagnostic.details.is_empty() {
        entries.push((
            "details".to_string(),
            CommandValue::Dictionary(
                diagnostic
                    .details
                    .iter()
                    .map(|(key, value)| (key.clone(), CommandValue::String(value.clone())))
                    .collect(),
            ),
        ));
    }
    CommandValue::Dictionary(entries)
}

fn write_dictionary(
    output: &mut String,
    entries: &[(String, CommandValue)],
    depth: usize,
    path: &mut Vec<String>,
) {
    for (key, value) in entries {
        write_nested_entry(output, key, value, depth, path);
    }
}

fn write_dor_dictionary(
    output: &mut String,
    entries: &[(String, CommandValue)],
    path: &mut Vec<String>,
) {
    let conjuncts = dictionary_value(entries, "conjuncts");
    let ready = dictionary_value(entries, "ready");
    let readiness = match (conjuncts, ready) {
        (Some(CommandValue::List(conjuncts)), Some(CommandValue::Bool(ready)))
            if conjuncts
                .iter()
                .all(|value| readiness_line(value).is_some()) =>
        {
            Some((conjuncts.as_slice(), *ready))
        }
        _ => None,
    };

    for (key, value) in entries {
        if key == "conjuncts" {
            if let Some((conjuncts, ready)) = readiness {
                write_readiness(output, "readiness", conjuncts, ready, 0, path);
                continue;
            }
        }
        if key == "ready" && readiness.is_some() {
            continue;
        }
        write_nested_entry(output, key, value, 0, path);
    }
}

fn write_nested_entry(
    output: &mut String,
    key: &str,
    value: &CommandValue,
    depth: usize,
    path: &mut Vec<String>,
) {
    if key == "readiness" {
        if let Some((conjuncts, ready)) = readiness_parts(value) {
            write_readiness(output, key, conjuncts, ready, depth, path);
            return;
        }
    }

    let label = display_label(path, key);
    if !is_inline_key(&label) {
        write_multiline_key(output, &label, depth);
        path.push(key.to_string());
        write_nested_key_value(output, value, depth + 1, path);
        path.pop();
        return;
    }
    write_indent(output, depth);
    output.push_str(&label);
    output.push(':');
    if let Some(inline) = inline_value(value) {
        output.push(' ');
        output.push_str(&inline);
        output.push('\n');
        return;
    }
    output.push('\n');
    path.push(key.to_string());
    write_nested_value(output, value, depth + 1, path);
    path.pop();
}

fn readiness_parts(value: &CommandValue) -> Option<(&[CommandValue], bool)> {
    let CommandValue::Dictionary(entries) = value else {
        return None;
    };
    match (
        dictionary_value(entries, "conjuncts"),
        dictionary_value(entries, "ready"),
    ) {
        (Some(CommandValue::List(conjuncts)), Some(CommandValue::Bool(ready))) => conjuncts
            .iter()
            .all(|value| readiness_line(value).is_some())
            .then_some((conjuncts, *ready)),
        _ => None,
    }
}

fn dictionary_value<'a>(
    entries: &'a [(String, CommandValue)],
    key: &str,
) -> Option<&'a CommandValue> {
    entries
        .iter()
        .find_map(|(entry_key, value)| (entry_key == key).then_some(value))
}

fn write_readiness(
    output: &mut String,
    key: &str,
    conjuncts: &[CommandValue],
    ready: bool,
    depth: usize,
    path: &[String],
) {
    write_indent(output, depth);
    output.push_str(&display_label(path, key));
    output.push_str(":\n");
    write_indent(output, depth + 1);
    output.push_str("Conjuncts:\n");
    for line in conjuncts.iter().filter_map(readiness_line) {
        write_indent(output, depth + 2);
        output.push_str("- ");
        output.push_str(&line);
        output.push('\n');
    }
    write_indent(output, depth + 1);
    output.push_str("Ready: ");
    output.push_str(if ready {
        "⊤ (true)\n"
    } else {
        "⊥ (false)\n"
    });
}

fn readiness_line(value: &CommandValue) -> Option<String> {
    let CommandValue::Dictionary(entries) = value else {
        return None;
    };
    let (
        Some(CommandValue::String(label)),
        Some(CommandValue::Bool(ok)),
        Some(CommandValue::String(detail)),
    ) = (
        dictionary_value(entries, "label"),
        dictionary_value(entries, "ok"),
        dictionary_value(entries, "detail"),
    )
    else {
        return None;
    };

    let normalized_detail = normalize_readiness_detail(detail);
    let mut line = format!("{} [{label}", if *ok { "⊤" } else { "⊥" });
    if !normalized_detail.is_empty() {
        line.push_str(" (");
        line.push_str(normalized_detail);
        line.push(')');
    }
    line.push(']');
    Some(line)
}

fn normalize_readiness_detail(detail: &str) -> &str {
    detail
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .unwrap_or(detail)
}

fn display_label(path: &[String], key: &str) -> String {
    if path == ["record", "attrs"] {
        match key {
            "t_created" => return "Created at".to_string(),
            "t_updated" => return "Updated at".to_string(),
            "session_at" => return "Session claimed at".to_string(),
            "origin_id" => return "Origin ID".to_string(),
            _ => {}
        }
    }

    if path == ["record", "fields"] {
        match key {
            "ac" => return "Acceptance criteria".to_string(),
            "vm" => return "Validation method".to_string(),
            _ => {}
        }
    }

    match key {
        "acceptance" => return "Acceptance criteria".to_string(),
        "attrs" => return "Attributes".to_string(),
        "cv_series" => return "Coefficient of variation series".to_string(),
        "done_w" => return "Completed work items".to_string(),
        "dones" => return "Completed work items".to_string(),
        "dor" => return "Definition of Ready".to_string(),
        "exit" => return "Exit criteria".to_string(),
        "fitness" => return "Fitness contribution".to_string(),
        "id" => return "ID".to_string(),
        "id_filter" => return "ID filter".to_string(),
        "linked_das" => return "Linked decisions and assumptions".to_string(),
        "linked_decisions" => return "Linked decisions".to_string(),
        "n" => return "Done threshold".to_string(),
        "origin_id" => return "Origin ID".to_string(),
        "per_w" => return "Per work item".to_string(),
        "readiness" => return "Definition of Ready".to_string(),
        "repro" => return "Reproduction".to_string(),
        "stale_after_s" => return "Stale after seconds".to_string(),
        "ts" => return "Timestamp".to_string(),
        "tw" => return "Treewidth".to_string(),
        "tw_delta" => return "Treewidth delta".to_string(),
        "tw_now" => return "Treewidth now".to_string(),
        "w" => return "Work".to_string(),
        "waited_s" => return "Waited seconds".to_string(),
        _ => {}
    }

    let fallback = key.replace('_', " ");
    let mut characters = fallback.chars();
    let Some(first) = characters.next() else {
        return fallback;
    };
    first.to_uppercase().chain(characters).collect()
}

fn write_multiline_key(output: &mut String, key: &str, depth: usize) {
    let normalized = key.replace("\r\n", "\n").replace('\r', "\n");
    for line in normalized.split('\n') {
        write_indent(output, depth);
        output.push(':');
        if !line.is_empty() {
            output.push(' ');
            output.push_str(line);
        }
        output.push('\n');
    }
}

fn write_nested_key_value(
    output: &mut String,
    value: &CommandValue,
    depth: usize,
    path: &mut Vec<String>,
) {
    if let Some(inline) = inline_value(value) {
        match value {
            CommandValue::List(_) | CommandValue::Dictionary(_) => {
                write_indent(output, depth);
                output.push_str(&inline);
                output.push('\n');
            }
            _ => write_block_string(output, &inline, depth),
        }
    } else {
        write_nested_value(output, value, depth, path);
    }
}

fn is_inline_key(key: &str) -> bool {
    !key.is_empty()
        && key.trim() == key
        && !key.contains([':', '\n', '\r'])
        && !matches!(key.chars().next(), Some('-' | '>' | '[' | '{' | '#' | ':'))
}

fn write_nested_value(
    output: &mut String,
    value: &CommandValue,
    depth: usize,
    path: &mut Vec<String>,
) {
    match value {
        CommandValue::String(value) => write_block_string(output, value, depth),
        CommandValue::List(values) => write_list(output, values, depth, path),
        CommandValue::Dictionary(entries) => write_dictionary(output, entries, depth, path),
        _ => unreachable!("non-inline command value"),
    }
}

fn write_list(output: &mut String, values: &[CommandValue], depth: usize, path: &mut Vec<String>) {
    for value in values {
        write_indent(output, depth);
        output.push('-');
        if let Some(inline) = inline_value(value) {
            output.push(' ');
            output.push_str(&inline);
            output.push('\n');
        } else {
            output.push('\n');
            write_nested_value(output, value, depth + 1, path);
        }
    }
}

fn inline_value(value: &CommandValue) -> Option<String> {
    match value {
        CommandValue::Null => Some("null".to_string()),
        CommandValue::Bool(value) => Some(value.to_string()),
        CommandValue::Integer(value) => Some(value.to_string()),
        CommandValue::Float(value) => Some(crate::julia_float_repr(*value)),
        CommandValue::String(value) if !needs_block_string(value) => Some(value.clone()),
        CommandValue::List(values) if values.is_empty() => Some("[]".to_string()),
        CommandValue::Dictionary(entries) if entries.is_empty() => Some("{}".to_string()),
        _ => None,
    }
}

fn needs_block_string(value: &str) -> bool {
    value.is_empty()
        || value.contains(['\n', '\r'])
        || value.trim() != value
        || matches!(value, "[]" | "{}")
}

fn write_block_string(output: &mut String, value: &str, depth: usize) {
    let normalized = value.replace("\r\n", "\n").replace('\r', "\n");
    for line in normalized.split('\n') {
        write_indent(output, depth);
        output.push('>');
        if !line.is_empty() {
            output.push(' ');
            output.push_str(line);
        }
        output.push('\n');
    }
}

fn write_indent(output: &mut String, depth: usize) {
    for _ in 0..depth {
        output.push_str(INDENT);
    }
}

fn write_json_diagnostic(output: &mut String, diagnostic: &Diagnostic) {
    output.push_str("{\"severity\":");
    write_json_string(output, diagnostic.severity.as_str());
    output.push_str(",\"code\":");
    write_json_string(output, diagnostic.code.as_str());
    output.push_str(",\"issue\":");
    write_json_string(output, &diagnostic.issue);
    if !diagnostic.details.is_empty() {
        output.push_str(",\"details\":{");
        for (index, (key, value)) in diagnostic.details.iter().enumerate() {
            if index > 0 {
                output.push(',');
            }
            write_json_string(output, key);
            output.push(':');
            write_json_string(output, value);
        }
        output.push('}');
    }
    output.push('}');
}

fn write_json_string(output: &mut String, value: &str) {
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{08}' => output.push_str("\\b"),
            '\t' => output.push_str("\\t"),
            '\n' => output.push_str("\\n"),
            '\u{0c}' => output.push_str("\\f"),
            '\r' => output.push_str("\\r"),
            _ if (character as u32) < 0x20 || character == '\u{7f}' => {
                output.push_str(&format!("\\u{:04x}", character as u32));
            }
            _ => output.push(character),
        }
    }
    output.push('"');
}
