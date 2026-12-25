//! One message from start to end: which language it is, whether it was translated before, and the
//! other service if the first one fails.
use crate::{
    cache::{self, Cache},
    detect::detect,
    providers::{self, Before, Request},
    services::{self, Pick, Way},
    text::{code, is_chinese},
    web::{Failure, Kind, Log, Web, TIMEOUT},
    AUTO,
};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio::time::timeout;

const FALLBACK: Duration = Duration::from_secs(60);
const TASK: Duration = Duration::from_secs(160);
const TEST: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
pub struct Service {
    pub pick: Pick,
    pub thinking: String,
}
impl Service {
    pub fn of(data: &Value, way: Way) -> Self {
        let thinking = data["thinking"][way.thinking_key()].as_str().unwrap_or_default().into();
        Self { pick: services::pick(data, way), thinking }
    }
}
/// Everything about one message, as the settings were when it came.
#[derive(Clone, Debug)]
pub struct Task {
    pub text: String,
    pub source: String,
    pub target: String,
    pub sending: bool,
    pub cached: bool,
    pub first: Service,
    /// Only if it is another service.
    pub second: Option<Service>,
    pub before: Before,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Service,
    Cache,
    /// It was in the right language already.
    Skipped,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Translated {
    pub text: String,
    pub from: From,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub result: Result<Translated, Failure>,
    /// Why the first service didn't do it, if the second was asked as well.
    pub first_failure: Option<Failure>,
}

pub async fn run(web: &dyn Web, cache: &Cache, log: &Log, task: &Task) -> Outcome {
    let mut first_failure = None;
    let work = async {
        let error = match attempt(web, cache, log, task, &task.first, TIMEOUT).await {
            Err(error) => error,
            done => return done,
        };
        let Some(second) = &task.second else { return Err(error) };
        first_failure = Some(error);
        attempt(web, cache, log, task, second, FALLBACK).await
    };
    let result = timeout(TASK, work).await;
    let late = || Err(Failure::of(Kind::TaskTimeout(TASK), "Translation task timed out"));
    Outcome { result: result.unwrap_or_else(|_| late()), first_failure }
}
async fn attempt(web: &dyn Web, cache: &Cache, log: &Log, task: &Task, service: &Service, time: Duration) -> Result<Translated, Failure> {
    let found = detect(&task.text);
    let (mut source, target) = (code(&task.source), code(&task.target));
    if let Some(found) = found {
        if found == target || is_chinese(found) && is_chinese(target) {
            return Ok(Translated { text: task.text.clone(), from: From::Skipped });
        }
        if source == AUTO {
            source = found;
        }
    }
    let key = cache::key(task.sending, source, target, &task.text);
    if let Some(text) = task.cached.then(|| cache.get(&key)).flatten() {
        return Ok(Translated { text, from: From::Cache });
    }
    let request =
        Request { text: &task.text, source, target, pick: &service.pick, thinking: &service.thinking, before: &task.before };
    let late = |_| Failure::of(Kind::RequestTimeout(time), "Translation request timed out");
    let text = timeout(time, providers::translate(web, &request, log)).await.map_err(late)??;
    if text.trim().is_empty() {
        return Err(Failure::new("Invalid translation response"));
    }
    if task.cached && cache.set(&key, &text) {
        if let Err(error) = cache.save() {
            log.failed("Cache", &Failure::new(format!("{error:#}")));
        }
    }
    Ok(Translated { text, from: From::Service })
}

/// Translates a word to see if a service works. Returns the translation and how long it took.
pub async fn test(web: &dyn Web, log: &Log, service: &Service, target: &str) -> Result<(String, Duration), Failure> {
    let target = Some(code(target.trim())).filter(|target| *target != AUTO && crate::is_language(target)).unwrap_or("en");
    let (text, source) = if target == "en" { ("你好", "zh-Hans") } else { ("Hello", "en") };
    let before = Before::default();
    let request = Request { text, source, target, pick: &service.pick, thinking: &service.thinking, before: &before };
    let start = Instant::now();
    let late = |_| Failure::of(Kind::RequestTimeout(TEST), "Translation request timed out");
    let answer = timeout(TEST, providers::translate(web, &request, log)).await.map_err(late)??;
    match answer.trim() {
        "" => Err(Failure::new("Invalid translation response")),
        text => Ok((text.into(), start.elapsed())),
    }
}
/// For the settings page: does the work on this thread and waits for it.
pub mod now {
    use super::*;
    use crate::web::Internet;

    fn wait<T>(work: impl AsyncFnOnce(Internet) -> Result<T, Failure>) -> Result<T, Failure> {
        let failed = |error: anyhow::Error| Failure::new(format!("{error:#}"));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|error| failed(error.into()))?;
        let answer = runtime.block_on(async { work(Internet::new().map_err(failed)?).await });
        runtime.shutdown_background();
        answer
    }
    pub fn test(service: &Service, target: &str) -> Result<(String, Duration), Failure> {
        wait(async |web| super::test(&web, &Log::default(), service, target).await)
    }
    /// The models that an added service has.
    pub fn models(service: &services::Service) -> Result<Vec<String>, Failure> {
        wait(async |web| {
            let work = providers::models(&web, &service.url, &service.key);
            timeout(TEST, work).await.map_err(|_| Failure::of(Kind::RequestTimeout(TEST), "The request timed out"))?
        })
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
