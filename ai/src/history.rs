use crate::{InputContentBlock, LlmMsg};
use serde_json::{json, Value};
use std::{borrow::Cow, collections::HashMap};

pub const SYNTHETIC_TOOL_RESULT_TEXT: &str = "No result provided";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryError {
    CapacityOverflow,
    AllocationUnavailable,
}

impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CapacityOverflow => f.write_str("completed history length overflow"),
            Self::AllocationUnavailable => {
                f.write_str("completed history allocation unavailable")
            }
        }
    }
}

impl std::error::Error for HistoryError {}

#[derive(Clone, Copy)]
struct PendingCall<'a> {
    id: &'a str,
    name: Option<&'a str>,
    satisfied: bool,
}

#[derive(Default)]
struct PendingCalls<'a> {
    ordered: Vec<PendingCall<'a>>,
    by_id: HashMap<&'a str, usize>,
}

impl<'a> PendingCalls<'a> {
    fn try_insert(&mut self, id: &'a str, name: Option<&'a str>) -> Result<(), HistoryError> {
        if self.by_id.contains_key(id) {
            return Ok(());
        }
        self.ordered
            .try_reserve(1)
            .map_err(|_| HistoryError::AllocationUnavailable)?;
        self.by_id
            .try_reserve(1)
            .map_err(|_| HistoryError::AllocationUnavailable)?;
        let index = self.ordered.len();
        self.ordered.push(PendingCall {
            id,
            name,
            satisfied: false,
        });
        self.by_id.insert(id, index);
        Ok(())
    }

    fn mark_satisfied(&mut self, id: &str) {
        if let Some(index) = self.by_id.get(id).copied() {
            self.ordered[index].satisfied = true;
        }
    }

    fn missing_count(&self) -> usize {
        self.ordered.iter().filter(|call| !call.satisfied).count()
    }

    fn clear(&mut self) {
        self.ordered.clear();
        self.by_id.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CanonicalRole {
    User,
    Assistant,
    ToolResult,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TypedRole {
    User,
    Assistant,
    Tool,
    Other,
}

fn checked_increment(value: &mut usize, additional: usize) -> Result<(), HistoryError> {
    *value = value
        .checked_add(additional)
        .ok_or(HistoryError::CapacityOverflow)?;
    Ok(())
}

fn final_len(input: usize, removed: usize, inserted: usize) -> Result<usize, HistoryError> {
    input
        .checked_sub(removed)
        .and_then(|remaining| remaining.checked_add(inserted))
        .ok_or(HistoryError::CapacityOverflow)
}

fn canonical_role(message: &Value) -> CanonicalRole {
    match message.get("role").and_then(Value::as_str) {
        Some("user") => CanonicalRole::User,
        Some("assistant") => CanonicalRole::Assistant,
        Some("toolResult") => CanonicalRole::ToolResult,
        _ => CanonicalRole::Other,
    }
}

fn skipped_assistant(message: &Value) -> bool {
    matches!(message.get("stopReason").and_then(Value::as_str), Some("error" | "aborted"))
}

fn clear_json_pending(
    pending: &mut PendingCalls<'_>,
    inserted: &mut usize,
) -> Result<(), HistoryError> {
    checked_increment(inserted, pending.missing_count())?;
    pending.clear();
    Ok(())
}

fn load_json_calls<'a>(
    message: &'a Value,
    pending: &mut PendingCalls<'a>,
) -> Result<(), HistoryError> {
    let Some(content) = message.get("content") else {
        return Ok(());
    };
    if content.is_null() {
        return Ok(());
    }
    let Some(content) = content.as_array() else {
        return Ok(());
    };
    for block in content {
        if block.get("type").and_then(Value::as_str) != Some("toolCall") {
            continue;
        }
        let Some(id) = block
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
        else {
            continue;
        };
        let Some(name) = block
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        pending.try_insert(id, Some(name))?;
    }
    Ok(())
}

fn json_tool_result_id(message: &Value) -> &str {
    message
        .get("toolCallId")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn scan_json(messages: &[Value]) -> Result<(usize, usize), HistoryError> {
    let mut pending = PendingCalls::default();
    let mut inserted = 0usize;
    let mut removed = 0usize;
    for message in messages {
        match canonical_role(message) {
            CanonicalRole::Assistant => {
                clear_json_pending(&mut pending, &mut inserted)?;
                if skipped_assistant(message) {
                    checked_increment(&mut removed, 1)?;
                    continue;
                }
                load_json_calls(message, &mut pending)?;
            }
            CanonicalRole::User => clear_json_pending(&mut pending, &mut inserted)?,
            CanonicalRole::ToolResult => {
                let id = json_tool_result_id(message);
                pending.mark_satisfied(id);
            }
            CanonicalRole::Other => {}
        }
    }
    clear_json_pending(&mut pending, &mut inserted)?;
    Ok((inserted, removed))
}

fn push_json_synthetic(
    output: &mut Vec<Value>,
    pending: &mut PendingCalls<'_>,
    timestamp: i64,
) {
    for call in pending.ordered.drain(..) {
        if !call.satisfied {
            output.push(json!({
                "role": "toolResult",
                "toolCallId": call.id,
                "toolName": call.name.expect("JSON calls retain names"),
                "content": [{"type": "text", "text": SYNTHETIC_TOOL_RESULT_TEXT}],
                "isError": true,
                "timestamp": timestamp,
            }));
        }
    }
    pending.by_id.clear();
}

pub fn complete_json_tool_results<'a>(
    messages: &'a [Value],
    timestamp: i64,
) -> Result<Cow<'a, [Value]>, HistoryError> {
    let (inserted, removed) = scan_json(messages)?;
    if inserted == 0 && removed == 0 {
        return Ok(Cow::Borrowed(messages));
    }

    let capacity = final_len(messages.len(), removed, inserted)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(capacity)
        .map_err(|_| HistoryError::AllocationUnavailable)?;
    let mut pending = PendingCalls::default();
    for message in messages {
        match canonical_role(message) {
            CanonicalRole::Assistant => {
                push_json_synthetic(&mut output, &mut pending, timestamp);
                if skipped_assistant(message) {
                    continue;
                }
                load_json_calls(message, &mut pending)?;
            }
            CanonicalRole::User => push_json_synthetic(&mut output, &mut pending, timestamp),
            CanonicalRole::ToolResult => {
                let id = json_tool_result_id(message);
                pending.mark_satisfied(id);
            }
            CanonicalRole::Other => {}
        }
        output.push(message.clone());
    }
    push_json_synthetic(&mut output, &mut pending, timestamp);
    Ok(Cow::Owned(output))
}

fn typed_role(message: &LlmMsg) -> TypedRole {
    match message.role.as_str() {
        "user" => TypedRole::User,
        "assistant" => TypedRole::Assistant,
        "tool" => TypedRole::Tool,
        _ => TypedRole::Other,
    }
}

fn validate_typed_message<'a>(
    message: &'a LlmMsg,
    pending: &mut PendingCalls<'a>,
) -> Result<TypedRole, HistoryError> {
    let role = typed_role(message);
    if role == TypedRole::Assistant {
        for call in &message.tool_calls {
            let id = call.id.as_str();
            if id.trim().is_empty() {
                continue;
            }
            pending.try_insert(id, None)?;
        }
    }
    Ok(role)
}

fn clear_typed_pending(
    pending: &mut PendingCalls<'_>,
    inserted: &mut usize,
) -> Result<(), HistoryError> {
    checked_increment(inserted, pending.missing_count())?;
    pending.clear();
    Ok(())
}

fn scan_typed(messages: &[LlmMsg]) -> Result<usize, HistoryError> {
    let mut pending = PendingCalls::default();
    let mut inserted = 0usize;
    for message in messages {
        let role = typed_role(message);
        if matches!(role, TypedRole::Assistant | TypedRole::User) {
            clear_typed_pending(&mut pending, &mut inserted)?;
        }
        let role = validate_typed_message(message, &mut pending)?;
        if role == TypedRole::Tool {
            let id = message.tool_call_id.as_deref().unwrap_or_default();
            pending.mark_satisfied(id);
        }
    }
    clear_typed_pending(&mut pending, &mut inserted)?;
    Ok(inserted)
}

fn synthetic_typed_result(id: &str) -> Result<LlmMsg, HistoryError> {
    let mut ordered_content = Vec::new();
    ordered_content
        .try_reserve_exact(1)
        .map_err(|_| HistoryError::AllocationUnavailable)?;
    ordered_content.push(InputContentBlock::Text(SYNTHETIC_TOOL_RESULT_TEXT.into()));
    let mut tool_call_id = String::new();
    tool_call_id
        .try_reserve_exact(id.len())
        .map_err(|_| HistoryError::AllocationUnavailable)?;
    tool_call_id.push_str(id);
    Ok(LlmMsg {
        provider_content: None,
        role: "tool".into(),
        text: Default::default(),
        thinking: Default::default(),
        tool_call_id: Some(tool_call_id),
        tool_calls: Vec::new(),
        images: Vec::new(),
        ordered_content: Some(ordered_content),
        tool_result_is_error: true,
    })
}

fn push_typed_synthetic(
    output: &mut Vec<LlmMsg>,
    pending: &mut PendingCalls<'_>,
) -> Result<(), HistoryError> {
    for call in pending.ordered.drain(..) {
        if !call.satisfied {
            output.push(synthetic_typed_result(call.id)?);
        }
    }
    pending.by_id.clear();
    Ok(())
}

pub fn complete_tool_results<'a>(
    messages: &'a [LlmMsg],
) -> Result<Cow<'a, [LlmMsg]>, HistoryError> {
    let inserted = scan_typed(messages)?;
    if inserted == 0 {
        return Ok(Cow::Borrowed(messages));
    }

    let capacity = final_len(messages.len(), 0, inserted)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(capacity)
        .map_err(|_| HistoryError::AllocationUnavailable)?;
    let mut pending = PendingCalls::default();
    for message in messages {
        let role = typed_role(message);
        if matches!(role, TypedRole::Assistant | TypedRole::User) {
            push_typed_synthetic(&mut output, &mut pending)?;
        }
        let role = validate_typed_message(message, &mut pending)?;
        if role == TypedRole::Tool {
            let id = message.tool_call_id.as_deref().unwrap_or_default();
            pending.mark_satisfied(id);
        }
        output.push(message.clone());
    }
    push_typed_synthetic(&mut output, &mut pending)?;
    Ok(Cow::Owned(output))
}

