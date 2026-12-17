// Optional AI help for "My Vibe": a free Gemini or Groq key of the listener re-orders the candidate tracks.
// Nothing is sent anywhere unless the listener entered a key in the My Vibe settings.
use std::collections::HashSet;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Ctx;

fn s(v: Option<&Value>) -> &str {
    v.and_then(Value::as_str).unwrap_or("")
}

fn clean_prompt_line(raw: &str) -> String {
    raw.chars()
        .map(|c| if c == '\r' || c == '\n' || c.is_control() { ' ' } else { c })
        .take(140)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Extracts the first valid balanced JSON object from an LLM response (preferring ```json ... ``` fenced blocks).
fn parse_json_object(text: &str) -> Result<Value, String> {
    let parse_balanced_from = |hay: &str| -> Option<Value> {
        let bytes = hay.as_bytes();
        let mut start_search = 0;
        while let Some(rel) = hay[start_search..].find('{') {
            let start = start_search + rel;
            let mut depth = 0i32;
            let mut in_str = false;
            let mut esc = false;
            for (offset, &b) in bytes[start..].iter().enumerate() {
                if in_str {
                    if esc {
                        esc = false;
                    } else if b == b'\\' {
                        esc = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                    continue;
                }
                match b {
                    b'"' => in_str = true,
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            let candidate = &hay[start..=start + offset];
                            if let Ok(v) = serde_json::from_str::<Value>(candidate)
                                && v.is_object()
                            {
                                return Some(v);
                            }
                            break;
                        }
                    }
                    _ => {}
                }
            }
            start_search = start + 1;
        }
        None
    };

    let trimmed = text.trim();
    if let Some(fence_pos) = trimmed.find("```") {
        let after_open = &trimmed[fence_pos + 3..];
        let body_start = after_open.find('\n').map_or(0, |n| n + 1);
        let body = &after_open[body_start..];
        let fenced = body.find("```").map_or(body, |end| &body[..end]);
        if let Some(v) = parse_balanced_from(fenced) {
            return Ok(v);
        }
    }
    parse_balanced_from(trimmed).ok_or_else(|| "bad answer: no valid JSON object found".into())
}

/// Asks the model and returns its answer as JSON.
async fn ask(ctx: &Ctx, ai: &Value, prompt: &str) -> Result<Value, String> {
    let provider = s(ai.get("provider"));
    let key = s(ai.get("key")).trim();
    if key.is_empty() {
        return Err("no key".into());
    }
    let text = match provider {
        "groq" => {
            let body = json!({
                "model": "llama-3.3-70b-versatile",
                "messages": [{ "role": "user", "content": prompt }],
                "response_format": { "type": "json_object" },
                "temperature": 0.4
            });
            let resp = ctx
                .client
                .post("https://api.groq.com/openai/v1/chat/completions")
                .bearer_auth(key)
                .timeout(Duration::from_secs(8))
                .json(&body)
                .send()
                .await
                .map_err(|e| e.to_string())?;
            let status = resp.status();
            let raw = resp.text().await.map_err(|e| e.to_string())?;
            let root: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
            if !status.is_success() {
                let msg = s(root.pointer("/error/message"));
                return Err(if msg.is_empty() { format!("HTTP {status}") } else { msg.to_string() });
            }
            s(root.pointer("/choices/0/message/content")).to_string()
        }
        _ => {
            let mut last = String::from("no answer");
            let mut out = String::new();
            for model in ["gemini-2.5-flash-lite", "gemini-flash-lite-latest", "gemini-2.0-flash-lite"] {
                let url = format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent");
                let body = json!({
                    "contents": [{ "parts": [{ "text": prompt }] }],
                    "generationConfig": { "responseMimeType": "application/json", "temperature": 0.4 }
                });
                let resp = ctx
                    .client
                    .post(url)
                    .header("x-goog-api-key", key)
                    .timeout(Duration::from_secs(5))
                    .json(&body)
                    .send()
                    .await
                    .map_err(|e| e.to_string())?;
                let status = resp.status();
                let raw = resp.text().await.map_err(|e| e.to_string())?;
                let root: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
                if status.is_success() {
                    out = s(root.pointer("/candidates/0/content/parts/0/text")).to_string();
                    break;
                }
                let msg = s(root.pointer("/error/message"));
                last = if msg.is_empty() { format!("HTTP {status}") } else { msg.to_string() };
                if !matches!(status.as_u16(), 403 | 404 | 429) {
                    return Err(last);
                }
            }
            if out.is_empty() {
                return Err(last);
            }
            out
        }
    };
    parse_json_object(&text)
}

/// Returns `(ordered_indices, dropped_indices)` for `cands`.
pub async fn rerank(
    ctx: &Ctx,
    ai: &Value,
    liked: &[String],
    disliked: &[String],
    context: &[String],
    cands: &[Value],
    settings: &Value,
) -> Option<(Vec<usize>, HashSet<usize>)> {
    if cands.len() < 6 {
        return None;
    }
    let mut prompt = String::from(
        "You choose the next songs for a listener's endless music stream.\nTracks the listener LIKED:\n",
    );
    for l in liked {
        prompt.push_str(&format!("- {}\n", clean_prompt_line(l)));
    }
    if !disliked.is_empty() {
        prompt.push_str("Tracks and artists the listener DISLIKED (avoid similar ones):\n");
        for d in disliked {
            prompt.push_str(&format!("- {}\n", clean_prompt_line(d)));
        }
    }
    if !context.is_empty() {
        let clean_ctx: Vec<String> = context.iter().map(|c| clean_prompt_line(c)).collect();
        prompt.push_str(&format!("Listening this session: {}\n", clean_ctx.join(", ")));
    }
    let act = s(settings.get("activity"));
    if matches!(act, "morning" | "day" | "evening" | "night") {
        prompt.push_str(&format!("Time of day: {act}\n"));
    }
    let wanted: Vec<String> = ["activity", "mood", "language", "familiarity"]
        .iter()
        .filter_map(|k| {
            let v = clean_prompt_line(s(settings.get(*k)));
            if v.is_empty() { None } else { Some(format!("{k}: {v}")) }
        })
        .collect();
    if !wanted.is_empty() {
        prompt.push_str(&format!("Requested by the listener: {}\n", wanted.join(", ")));
    }
    prompt.push_str("\nCandidates:\n");
    for (i, c) in cands.iter().enumerate() {
        prompt.push_str(&format!(
            "{i}: {} - {}\n",
            clean_prompt_line(s(c.get("artist"))),
            clean_prompt_line(s(c.get("title")))
        ));
    }
    prompt.push_str(
        "\nReturn only JSON like {\"order\":[3,0,7],\"drop\":[5]}. \"order\" lists up to 25 candidate numbers, the best fit for this listener first, \
         with some variety (not many songs by one artist). \"drop\" lists numbers that clearly do not fit. Use only the numbers above.",
    );
    let answer = tokio::time::timeout(Duration::from_secs(7), ask(ctx, ai, &prompt))
        .await
        .ok()?
        .ok()?;
    let drop_set: HashSet<usize> = answer
        .get("drop")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .map(|n| n as usize)
        .filter(|&i| i < cands.len())
        .collect();
    let mut seen_order = HashSet::new();
    let order: Vec<usize> = answer
        .get("order")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_u64)
        .map(|n| n as usize)
        .filter(|i| *i < cands.len() && !drop_set.contains(i) && seen_order.insert(*i))
        .collect();
    if order.is_empty() && drop_set.is_empty() {
        None
    } else {
        Some((order, drop_set))
    }
}

/// For the "Check" button next to the key: does the key work?
pub async fn test(ctx: &Ctx, ai: &Value) -> Value {
    match ask(ctx, ai, "Reply with this JSON and nothing else: {\"ok\":true}").await {
        Ok(_) => json!({ "success": true }),
        Err(e) => json!({ "success": false, "error": e }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_from_fenced_block_or_balanced_braces_with_prose() {
        let fenced = "Here is my pick (note {ignore this}):\n```JSON\n{\"order\":[2,0],\"drop\":[1]}\n```\nEnjoy {ok}!";
        let v = parse_json_object(fenced).unwrap();
        assert_eq!(v["order"], json!([2, 0]));
        assert_eq!(v["drop"], json!([1]));

        let prose = "Note {not:json} real answer: {\"order\":[3,1],\"note\":\"brace } inside string\",\"drop\":[0]} trailing";
        let v2 = parse_json_object(prose).unwrap();
        assert_eq!(v2["order"], json!([3, 1]));
        assert_eq!(v2["drop"], json!([0]));
    }
}
