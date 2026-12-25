use crate::{judge, Activity, Decision, Error, Observation, MIN_CONFIDENCE};
use crate::service::{CredentialSource, CredentialStatus, Operation, Request, Response, VERSION};
use std::time::Instant;

pub fn credential_status() -> CredentialStatus {
    let (provider, _) = judge::picked();
    let stored = ox_auth::list_stored().ok().map(|rows| rows.iter().any(|row| row.id == provider));
    match ox_auth::probe_for_request(&provider) {
        Ok(Some(auth)) => {
            let source = match auth.source {
                ox_auth::AuthSource::ProcessEnvironment { .. } => CredentialSource::Environment,
                ox_auth::AuthSource::AuthStore { .. } => CredentialSource::Stored,
                _ => CredentialSource::Unavailable,
            };
            let binding = ox_auth::probe_auth_observation(&provider).ok().flatten()
                .map(|auth| format!("{}:{}", auth.owner_scope, auth.revision));
            CredentialStatus { source, stored, binding }
        }
        Ok(None) => CredentialStatus { source: CredentialSource::Missing, stored, binding: None },
        Err(_) => CredentialStatus { source: CredentialSource::Unavailable, stored, binding: None },
    }
}

fn classify(observation: &Observation) -> Result<Decision, Error> {
    let started = Instant::now();
    let answer = judge::choose(&crate::state(observation), &crate::question())?;
    let activity: Option<Activity> = answer.choice.and_then(|choice| serde_json::from_value(choice.into()).ok());
    Ok(Decision {
        activity: activity.filter(|activity| answer.confidence >= MIN_CONFIDENCE && *activity != Activity::Other),
        confidence: answer.confidence,
        model: answer.model,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        input_tokens: answer.input_tokens,
        line: None,
    })
}

pub fn respond(request: Request) -> Response {
    let mut difficulty = None;
    let result = match request.operation {
        Operation::Probe | Operation::Models => Ok(None),
        Operation::Difficulty { prompt } => difficulty_owned(&prompt).map(|decision| { difficulty = Some(decision); None }),
        Operation::Classify { observation } => classify(&observation).map(Some),
        Operation::Test => classify(&Observation::new("connection-test".into(), 0,
            "The assistant is running tests to verify a small code change.", true)).map(Some),
    };
    Response { version: VERSION, id: request.id, credential: credential_status(), result, difficulty, models: None }
}

pub fn difficulty_owned(prompt: &str) -> Result<crate::difficulty::Decision, Error> {
    static IN_FLIGHT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _permit = IN_FLIGHT.lock().map_err(|_| Error::Transport)?;
    let answer = judge::choose(&crate::difficulty::state(prompt), &crate::difficulty::question())?;
    Ok(crate::difficulty::Decision { level: answer.choice.ok_or(Error::InvalidResponse)?, input_tokens: answer.input_tokens, model: answer.model })
}
