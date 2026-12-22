pub fn runtime_identity(model: Option<&serde_json::Value>) -> String {
    let Some(model) = model else {
        return String::new();
    };
    let facts = serde_json::json!({"application":"OX","runtime":"OXv0",
        "selectedProvider":model["provider"],"requestedModel":model["id"]});
    format!("\n\nRuntime identity supplied by OX:\n{facts}\nWhen asked who you are, distinguish the OX coding assistant from its selected provider and requested model. Use the runtime facts above. Do not infer model/vendor identity from project documents or earlier assistant self-descriptions, which may be incorrect. These are request configuration facts, not an attestation of the provider's internal implementation.")
}

pub fn build() -> String {
    build_for_tools(&ox_tool_specs::BASE_TOOL_NAMES)
}

pub fn build_for_tools(tool_names: &[&str]) -> String {
    build_for_runtime(tool_names, "OXv0")
}

pub fn build_for_runtime(tool_names: &[&str], runtime: &str) -> String {
    let definitions = ox_tool_specs::definitions();
    let mut tools = Vec::new();
    let mut guidelines = Vec::new();
    for definition in &definitions {
        let Some(name) = definition
            .pointer("/function/name")
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        if !tool_names.contains(&name) {
            continue;
        }
        let snippet = match name {
            "bash" => "Run a shell command from the session directory",
            "ls" => "Inspect a directory, including hidden entries",
            "find" => "Match paths against a glob using the project's ignore rules",
            "grep" => "Locate matching lines in files covered by the search",
            "read" => "Open an image or a range of text lines",
            "write" => "Save a complete UTF-8 file, creating parent directories as needed",
            "edit" => "Replace one or more distinct passages in a file",
            _ => continue,
        };
        tools.push(format!("- {name}: {snippet}"));
        match name {
            "read" => guidelines.push("Inspect files with read. For long text, request a smaller range with offset and limit."),
            "write" => guidelines.push("Reserve write for creating a file or replacing its entire contents."),
            "edit" => guidelines.extend([
                "For a local change, copy the shortest unique passage verbatim into oldText and put its replacement in newText.",
                "Plan all replacements in a file against the same original text. Send them together in one edits array.",
                "Combine nearby changes into one replacement so each source character belongs to at most one edit.",
            ]),
            _ => {}
        }
    }
    guidelines.extend([
        "Keep the reply brief and identify affected files by path.",
    ]);
    let guidelines = guidelines
        .into_iter()
        .map(|line| format!("- {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("You are the OX coding assistant running on {runtime}. Work in the user's workspace with the tools enabled for this session. The project may supply additional tools.\n\nSession tools\n{}\n\nWorking instructions\n{guidelines}", tools.join("\n"))
}
