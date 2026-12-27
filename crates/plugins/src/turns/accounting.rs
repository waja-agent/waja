//! One record per completed exchange, including checks and relayed workers.
//! What a request held is estimated by length, never additional billed tokens.
use super::{State, tell};
use serde_json::{Map, Value};
use waja_core::{App, config::Settings};
use waja_ext::agent::sent::{self, Back, Sent};
use waja_ext::llm;
use waja_protocol::{FromWaja, Sample, Share};

pub(crate) struct Member {
    pub id: u64,
    pub parent: Option<u64>,
    pub depth: u64,
    pub role: String,
}
tokio::task_local! {
    pub(crate) static REVIEW: Member;
}

fn assign(s: &mut Sample, member: &Member) {
    s.worker = Some(member.id);
    s.parent = member.parent;
    s.depth = member.depth;
    s.role.clone_from(&member.role);
}

pub(super) fn counted(app: &App, counts: &Settings) {
    let mut usage = counts.clone();
    // Never accept a provider-defined extension as our own telemetry.
    usage.remove("waja");
    usage.remove("context");
    if let Some(obs) = llm::take_observation(app) {
        let details = |a: &str, b: &str| counts.get(a)?.get(b)?.as_u64();
        let request = Sent {
            rows: &obs.messages.borrow(),
            tools: &obs.schemas,
            back: &Back::of(&obs),
            home: app.home(),
        };
        let shares = sent::shares(&request.parts());
        let mut sample = Sample {
            provider: obs.provider.clone(),
            model: obs.model.clone(),
            effort: obs.effort.clone(),
            ms: obs.ms,
            decode_ms: obs.decode_ms,
            input: counts.get("prompt_tokens").and_then(Value::as_u64),
            output: counts.get("completion_tokens").and_then(Value::as_u64),
            cached: details("prompt_tokens_details", "cached_tokens"),
            reasoning: details("completion_tokens_details", "reasoning_tokens"),
            kind: if waja_ext::agent::compaction::SUMMARIZING.try_with(|_| ()).is_ok() {
                "compaction"
            } else if waja_ext::agent::goal::REVIEWING.try_with(|_| ()).is_ok() {
                "review"
            } else if waja_ext::agent::warming::WARMING.try_with(|_| ()).is_ok() {
                "warming"
            } else if llm::APPROVAL.try_with(|_| ()).is_ok() {
                "approval"
            } else {
                "chat"
            }
            .into(),
            parts: shares.iter().map(|share| (share.kind.clone(), share.tokens)).collect(),
            tools: obs.tools.clone(),
            ..Default::default()
        };
        let _ = REVIEW.try_with(|member| {
            assign(&mut sample, member);
            sample.kind = "review".into();
        });
        if sample.kind == "chat" {
            usage.insert("context".into(), shares.iter().map(Share::value).collect());
            let _ = sent::save(app, &obs); // what is only shown never fails a turn
        }
        record(app, usage, sample);
    } else {
        tell(app, || FromWaja::Usage(usage));
    }
}

pub(crate) fn relay(app: &App, usage: &Settings, member: Member) {
    if let Some(mut sample) = usage.get("waja").and_then(Sample::read) {
        assign(&mut sample, &member);
        // No raw child usage or double counting in legacy clients.
        record(app, Map::new(), sample);
    }
}

/// Tells what another program has used for a message.
pub(crate) fn of_program(app: &App, sample: Sample) {
    record(app, Map::new(), sample);
}

fn record(app: &App, mut usage: Settings, sample: Sample) {
    usage.insert("waja".into(), sample.value());
    if let Some(turn) = app.state::<State>().told.borrow_mut().as_mut() {
        turn.samples.push(sample);
    }
    tell(app, || FromWaja::Usage(usage));
}
