//! Temporary diagnostic: decode a captured Cursor Run request and report blob-id sizes.
use cursor_server::cursor::protocol::proto::agent::v1 as pb;
use prost::Message;

fn report_state(state: &pb::ConversationStateStructure) {
    println!("  root_prompt_messages_json: {} entries", state.root_prompt_messages_json.len());
    for (i, id) in state.root_prompt_messages_json.iter().enumerate() {
        println!("ROOT {i} {}", hex_encode(id));
        if id.len() != 32 {
            println!("    !! root[{i}] len={} hex={}", id.len(), hex_encode(id));
        }
    }
    println!("  turns: {} entries", state.turns.len());
    for (i, id) in state.turns.iter().enumerate() {
        if id.len() != 32 {
            println!("    !! turn[{i}] len={} hex={}", id.len(), hex_encode(id));
        }
    }
    println!("  todos: {} entries", state.todos.len());
    for (i, id) in state.todos.iter().enumerate() {
        if id.len() != 32 {
            println!("    !! todo[{i}] len={} hex={}", id.len(), hex_encode(id));
        }
    }
    if let Some(s) = &state.summary {
        println!("  summary len={}", s.len());
    }
    println!("  summary_archives: {} entries", state.summary_archives.len());
    for (i, id) in state.summary_archives.iter().enumerate() {
        if id.len() != 32 {
            println!("    !! summary_archive[{i}] len={} hex={}", id.len(), hex_encode(id));
        }
    }
    if let Some(s) = &state.summary_archive {
        println!("  summary_archive len={}", s.len());
    }
    if let Some(p) = &state.plan {
        println!("  plan len={}", p.len());
    }
    for (k, v) in &state.file_states {
        if v.len() != 32 {
            println!("    !! file_states[{k}] len={} hex={}", v.len(), hex_encode(v));
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: inspect_run <file>");
    let buf = std::fs::read(&path).expect("read file");
    println!("file {path} {} bytes", buf.len());

    match pb::AgentRunRequest::decode(buf.as_slice()) {
        Ok(request) => {
            println!("decoded as AgentRunRequest");
            println!("  requested_model={:?} conversation_id={:?}", request.requested_model, request.conversation_id);
            println!("  pre_fetched_blobs: {}", request.pre_fetched_blobs.len());
            for (i, blob) in request.pre_fetched_blobs.iter().enumerate() {
                println!("    pre[{i}] id_len={} value_len={}", blob.id.len(), blob.value.len());
                if blob.id.len() != 32 {
                    println!("      !! hex={}", hex_encode(&blob.id));
                }
            }
            match request.conversation_state.as_ref() {
                Some(state) => {
                    println!("  conversation_state present");
                    report_state(state);
                }
                None => println!("  conversation_state absent"),
            }
        }
        Err(error) => println!("AgentRunRequest decode failed: {error}"),
    }
}
