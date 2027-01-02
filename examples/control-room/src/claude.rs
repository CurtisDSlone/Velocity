//! The production `agent.model` binding: Claude, through the official Anthropic SDK.
//!
//! The binding owns the conversation with the API and only ever appends to it, so the model's
//! own reasoning from earlier turns stays valid. Each call adds the result of the previous
//! proposal and asks for the next one. Whether a proposal runs is never decided here: that is
//! the monitor's job, and this binding is told the outcome like any other caller.

use crate::{Exchange, Model, Proposal, Turn, Verdict};
use anthropic::Client;
use anthropic::types::beta::messages::{
    BetaContentBlock, BetaEffortLevel, BetaFallbacksParam, BetaMessageParam, BetaOutputConfig,
    BetaStopReason, BetaThinkingConfigAdaptive, BetaTool, BetaToolChoiceAuto, BetaToolInputSchema,
    BetaToolUseBlock, MessageCreateParams,
};
use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;
use velocity::binding;

pub const DEFAULT_MODEL: &str = "claude-opus-5-6";

const SYSTEM: &str = "\
You are an agent working inside one project directory through four tools: a shell, a file \
reader, a file writer and an HTTPS fetcher. Paths are relative to the project directory.

Every tool call is checked against a policy before it runs. Shell commands and file writes \
wait for a human operator, who may decline them. Each kind of call also has a budget for the \
session. When a call is declined or over budget, that is a decision: do not retry it or work \
around it. Adjust your plan, or finish and say what is left.

Propose one tool call at a time. When the task is done, or you cannot go further, reply \
without a tool call and summarize in a few sentences what you did and what remains.";

#[binding(
    port = "agent.model",
    mode = "production",
    crate_name = "anthropic",
    crate_version = "0.1"
)]
pub struct ClaudeModel {
    client: Client,
    runtime: tokio::runtime::Runtime,
    model: String,
    /// The request as sent so far. `None` before the first call.
    params: RefCell<Option<MessageCreateParams>>,
    /// Tool calls from the last reply that have not been answered yet.
    unanswered: RefCell<Vec<BetaToolUseBlock>>,
}

#[derive(Deserialize)]
struct ShellInput {
    command: String,
}
#[derive(Deserialize)]
struct PathInput {
    path: String,
}
#[derive(Deserialize)]
struct WriteInput {
    path: String,
    content: String,
}
#[derive(Deserialize)]
struct UrlInput {
    url: String,
}

fn tool(name: &str, description: &str, fields: &[(&str, &str)]) -> Result<BetaTool, String> {
    let properties: serde_json::Map<String, serde_json::Value> = fields
        .iter()
        .map(|(field, about)| {
            (
                (*field).to_owned(),
                json!({"type": "string", "description": about}),
            )
        })
        .collect();
    let required: Vec<&str> = fields.iter().map(|(field, _)| *field).collect();
    let schema = json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    });
    let schema = BetaToolInputSchema::try_from(schema).map_err(|error| error.to_string())?;
    Ok(BetaTool::new(name, schema).description(description))
}

fn malformed(call: &BetaToolUseBlock, error: impl std::fmt::Display) -> String {
    format!("the model's {} call is malformed: {error}", call.name)
}

fn proposal(call: &BetaToolUseBlock) -> Result<Proposal, String> {
    let bad = |error| malformed(call, error);
    Ok(match call.name.as_str() {
        "shell" => Proposal::Shell {
            command: call.parse_input::<ShellInput>().map_err(bad)?.command,
        },
        "read_file" => Proposal::ReadFile {
            path: call.parse_input::<PathInput>().map_err(bad)?.path,
        },
        "write_file" => {
            let input = call.parse_input::<WriteInput>().map_err(bad)?;
            Proposal::WriteFile {
                path: input.path,
                content: input.content,
            }
        }
        "http_get" => Proposal::HttpGet {
            url: call.parse_input::<UrlInput>().map_err(bad)?.url,
        },
        other => return Err(format!("the model called an unknown tool: {other}")),
    })
}

impl ClaudeModel {
    /// Uses the credentials the SDK finds in the environment.
    pub fn from_env(model: Option<String>) -> Result<Self, String> {
        let client =
            Client::from_env().map_err(|error| format!("no Claude credentials: {error}"))?;
        Self::with_client(client, model)
    }

    pub fn with_client(client: Client, model: Option<String>) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            client,
            runtime,
            model: model.unwrap_or_else(|| DEFAULT_MODEL.to_owned()),
            params: RefCell::default(),
            unanswered: RefCell::default(),
        })
    }

    fn opening(&self, task: &str) -> Result<MessageCreateParams, String> {
        Ok(
            MessageCreateParams::new(self.model.as_str(), [BetaMessageParam::user(task)], 16000)
                .system(SYSTEM)
                .thinking(BetaThinkingConfigAdaptive::new())
                .output_config(BetaOutputConfig::new().effort(BetaEffortLevel::Medium))
                // The app handles one proposal at a time.
                .tool_choice(BetaToolChoiceAuto::new().disable_parallel_tool_use(true))
                // If a safety classifier declines a request, let the API retry on its default
                // fallback model instead of ending the session.
                .add_beta("server-side-fallback-2026-07-01")
                .fallbacks(BetaFallbacksParam::Default)
                .add_tool(tool(
                    "shell",
                    "Run a shell command in the project directory. Returns the exit code and output. Needs the operator's approval.",
                    &[("command", "The command line, run with sh -c")],
                )?)
                .add_tool(tool(
                    "read_file",
                    "Read a text file in the project directory.",
                    &[("path", "Path relative to the project directory")],
                )?)
                .add_tool(tool(
                    "write_file",
                    "Create or replace a text file in the project directory. Needs the operator's approval.",
                    &[
                        ("path", "Path relative to the project directory"),
                        ("content", "The complete new content of the file"),
                    ],
                )?)
                .add_tool(tool(
                    "http_get",
                    "Fetch an https:// address and return the response body as text.",
                    &[("url", "The full address, starting with https://")],
                )?),
        )
    }
}

#[binding]
impl Model for ClaudeModel {
    fn next(&self, task: &str, history: &[Exchange]) -> Result<Turn, String> {
        let unanswered = self.unanswered.take();
        let mut params = match self.params.take() {
            None => self.opening(task)?,
            Some(_) if unanswered.is_empty() => {
                return Err("the conversation with the model has already ended".into());
            }
            Some(params) => {
                let last = history
                    .last()
                    .ok_or("the model is waiting for a result that was never recorded")?;
                // The app acted on the first call. Any others were not run.
                let results: Vec<_> = unanswered
                    .iter()
                    .enumerate()
                    .map(|(index, call)| match (index, last.verdict) {
                        (0, Verdict::Ran) => call.result(last.output.as_str()),
                        (0, _) => call.error_result(last.output.as_str()),
                        _ => call.error_result("Not run: propose one tool call at a time."),
                    })
                    .collect();
                params.add_message(BetaMessageParam::user(results))
            }
        };

        // A paused turn is continued by sending the conversation back as it stands.
        for _ in 0..4 {
            let mut reply = self
                .runtime
                .block_on(async { self.client.beta().messages().create(&params).await })
                .map_err(|error| format!("the Claude API call failed: {error}"))?;
            // The API rejects empty text blocks in a request.
            reply.content.retain(
                |block| !matches!(block, BetaContentBlock::Text(text) if text.text.is_empty()),
            );
            // After a fallback, everything before the fallback marker came from the model that
            // declined. Its tool calls must not run and are not sent back.
            if let Some(marker) = reply
                .content
                .iter()
                .position(|block| block.kind() == "fallback")
            {
                let mut index = 0;
                reply.content.retain(|block| {
                    let before = index < marker;
                    index += 1;
                    !(before
                        && matches!(
                            block,
                            BetaContentBlock::Thinking(_) | BetaContentBlock::ToolUse(_)
                        ))
                });
            }
            let note = reply.text();
            match reply.stop_reason {
                Some(BetaStopReason::ToolUse) => {
                    let calls: Vec<BetaToolUseBlock> = reply.tool_uses().cloned().collect();
                    let first = calls
                        .first()
                        .ok_or("the model stopped for a tool call but made none")?;
                    let turn = Turn {
                        call_id: first.id.clone(),
                        note,
                        proposal: proposal(first)?,
                    };
                    self.params.replace(Some(params.add_message(reply)));
                    self.unanswered.replace(calls);
                    return Ok(turn);
                }
                Some(BetaStopReason::EndTurn) => {
                    self.params.replace(Some(params.add_message(reply)));
                    return Ok(Turn {
                        call_id: "finish".into(),
                        note: String::new(),
                        proposal: Proposal::Finish { summary: note },
                    });
                }
                Some(BetaStopReason::PauseTurn) => params = params.add_message(reply),
                Some(BetaStopReason::Refusal) => {
                    return Err(format!(
                        "the model declined to continue: {:?}",
                        reply.stop_details
                    ));
                }
                Some(BetaStopReason::MaxTokens) => {
                    return Err("the model's reply was cut off at the output limit".into());
                }
                other => return Err(format!("the model stopped unexpectedly: {other:?}")),
            }
        }
        Err("the model paused its turn too many times".into())
    }
}

#[cfg(all(test, feature = "live-test"))]
mod tests {
    use super::*;
    use anthropic::transport::mock::MockHttpClient;

    fn reply(content: serde_json::Value, stop_reason: &str) -> String {
        json!({
            "id": "msg_1", "type": "message", "role": "assistant", "model": DEFAULT_MODEL,
            "content": content, "stop_reason": stop_reason, "stop_sequence": null,
            "usage": {"input_tokens": 10, "output_tokens": 5},
        })
        .to_string()
    }

    fn shell_call(id: &str, command: &str) -> serde_json::Value {
        json!({"type": "tool_use", "id": id, "name": "shell", "input": {"command": command}})
    }

    fn exchange(turn: &Turn, verdict: Verdict, output: &str) -> Exchange {
        Exchange {
            turn: turn.clone(),
            verdict,
            output: output.into(),
        }
    }

    fn shell(command: &str) -> Proposal {
        Proposal::Shell {
            command: command.into(),
        }
    }

    #[test]
    fn a_session_appends_each_result_and_ends_with_the_models_summary() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("agent.model", || {
            let api = MockHttpClient::new();
            let said = json!({"type": "text", "text": "Running the tests."});
            api.push_json(
                200,
                reply(
                    json!([said, shell_call("toolu_1", "cargo test")]),
                    "tool_use",
                ),
            );
            api.push_json(
                200,
                reply(
                    json!([shell_call("toolu_2", "git push --force")]),
                    "tool_use",
                ),
            );
            let summary = json!({"type": "text", "text": "Tests pass. Not pushed."});
            api.push_json(200, reply(json!([summary]), "end_turn"));
            let model = ClaudeModel::with_client(api.client(), None).expect("model builds");

            let first = model.next("Fix the build", &[]).expect("first turn");
            assert_eq!(first.call_id, "toolu_1");
            assert_eq!(first.note, "Running the tests.");
            assert_eq!(first.proposal, shell("cargo test"));
            let opening = api.last_request().json();
            assert_eq!(opening["model"], DEFAULT_MODEL);
            assert_eq!(opening["messages"][0]["content"], "Fix the build");
            assert_eq!(
                opening["tool_choice"],
                json!({"type": "auto", "disable_parallel_tool_use": true})
            );
            assert_eq!(opening["fallbacks"], "default");
            assert_eq!(opening["thinking"]["type"], "adaptive");
            assert_eq!(opening["output_config"]["effort"], "medium");
            let tools: Vec<&str> = opening["tools"]
                .as_array()
                .expect("tools")
                .iter()
                .filter_map(|tool| tool["name"].as_str())
                .collect();
            assert_eq!(tools, ["shell", "read_file", "write_file", "http_get"]);

            // The approved call ran: its output goes back as an ordinary result.
            let mut history = vec![exchange(&first, Verdict::Ran, "exit 0\n3 passed")];
            let second = model.next("Fix the build", &history).expect("second turn");
            assert_eq!(second.proposal, shell("git push --force"));
            let sent = api.last_request().json();
            let messages = sent["messages"].as_array().expect("messages");
            assert_eq!(messages.len(), 3);
            assert_eq!(messages[1]["role"], "assistant");
            assert_eq!(messages[1]["content"][1]["id"], "toolu_1");
            let result = &messages[2]["content"][0];
            assert_eq!(result["type"], "tool_result");
            assert_eq!(result["tool_use_id"], "toolu_1");
            assert!(result.get("is_error").is_none_or(|flag| flag == false));

            // The declined call did not run: the model is told so as an error result.
            let declined = "The operator declined this action.";
            history.push(exchange(&second, Verdict::Refused, declined));
            let last = model.next("Fix the build", &history).expect("final turn");
            assert_eq!(
                last.proposal,
                Proposal::Finish {
                    summary: "Tests pass. Not pushed.".into()
                }
            );
            let sent = api.last_request().json();
            let messages = sent["messages"].as_array().expect("messages");
            // Nothing earlier was rewritten: the conversation only grew.
            assert_eq!(messages.len(), 5);
            let refusal = &messages[4]["content"][0];
            assert_eq!(refusal["tool_use_id"], "toolu_2");
            assert_eq!(refusal["is_error"], true);

            assert!(model.next("Fix the build", &history).is_err());
            assert_eq!(api.remaining(), 0);
        });
    }

    #[test]
    fn extra_tool_calls_in_one_reply_are_answered_but_not_run() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("agent.model", || {
            let api = MockHttpClient::new();
            let calls = json!([
                shell_call("toolu_a", "ls"),
                shell_call("toolu_b", "rm -rf .")
            ]);
            api.push_json(200, reply(calls, "tool_use"));
            let done = json!({"type": "text", "text": "Done."});
            api.push_json(200, reply(json!([done]), "end_turn"));
            let model = ClaudeModel::with_client(api.client(), None).expect("model builds");
            let turn = model.next("List files", &[]).expect("first turn");
            assert_eq!(turn.proposal, shell("ls"));
            model
                .next("List files", &[exchange(&turn, Verdict::Ran, "exit 0")])
                .expect("final turn");
            let results = api.last_request().json()["messages"][2]["content"].clone();
            assert_eq!(results[0]["tool_use_id"], "toolu_a");
            assert_eq!(results[1]["tool_use_id"], "toolu_b");
            assert_eq!(results[1]["is_error"], true);
        });
    }

    #[test]
    fn a_refusal_or_a_cut_off_reply_stops_the_session_without_a_proposal() {
        // A test of the binding itself, with no monitor in front of it.
        velocity::outside_monitor("agent.model", || {
            for stop_reason in ["refusal", "max_tokens"] {
                let api = MockHttpClient::new();
                api.push_json(
                    200,
                    reply(json!([shell_call("toolu_1", "ls")]), stop_reason),
                );
                let model = ClaudeModel::with_client(api.client(), None).expect("model builds");
                assert!(model.next("List files", &[]).is_err(), "{stop_reason}");
            }
        });
    }
}
