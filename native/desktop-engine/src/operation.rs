//! Request-local cancellation and opt-in, content-free performance telemetry.
use crate::server::{Error, Result};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}
thread_local! {
    static TOKEN: RefCell<Option<(Cancellation, f64)>> = const { RefCell::new(None) };
    static METRICS: RefCell<Option<BTreeMap<String, (f64, u64)>>> = const { RefCell::new(None) };
    static DEADLINE: RefCell<Option<Instant>> = const { RefCell::new(None) };
}
pub struct CancelScope(Option<(Cancellation, f64)>);
impl CancelScope {
    pub fn enter(token: Cancellation, queue_ms: f64) -> Self {
        Self(TOKEN.with(|v| v.replace(Some((token, queue_ms)))))
    }
}
impl Drop for CancelScope {
    fn drop(&mut self) {
        TOKEN.with(|v| v.replace(self.0.take()));
    }
}
pub struct DeadlineScope(Option<Instant>);
impl DeadlineScope {
    pub fn enter(timeout: Duration) -> Self {
        let requested = Instant::now() + timeout;
        Self(DEADLINE.with(|v| {
            let previous = *v.borrow();
            v.replace(Some(previous.map_or(requested, |old| old.min(requested))));
            previous
        }))
    }
}
impl Drop for DeadlineScope {
    fn drop(&mut self) {
        DEADLINE.with(|v| v.replace(self.0.take()));
    }
}
pub fn check() -> Result<()> {
    crate::user_input::check()?;
    if TOKEN.with(|v| v.borrow().as_ref().is_some_and(|(t, _)| t.cancelled())) {
        return Err(Error::new(
            "CANCELLED",
            "Se canceló la solicitud. Verifica el estado antes de repetir una acción.",
        )
        .context(json!({"actions_may_have_completed":true,"automatic_retry":false})));
    }
    if DEADLINE.with(|v| {
        v.borrow()
            .is_some_and(|deadline| Instant::now() >= deadline)
    }) {
        return Err(Error::new(
            "WAIT_TIMEOUT",
            "Se agotó el plazo de la espera.",
        ));
    }
    Ok(())
}
pub fn sleep(duration: Duration) -> Result<()> {
    let started = Instant::now();
    loop {
        check()?;
        let remaining = duration.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Ok(());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}
pub struct Measurement {
    started: Instant,
    previous: Option<BTreeMap<String, (f64, u64)>>,
}
impl Measurement {
    pub fn begin(enabled: bool) -> Self {
        Self {
            started: Instant::now(),
            previous: METRICS.with(|v| v.replace(enabled.then(BTreeMap::new))),
        }
    }
    pub fn value(&self) -> Value {
        let metrics = METRICS.with(|v| v.borrow().clone().unwrap_or_default());
        let phases: BTreeMap<_, _> = metrics
            .iter()
            .map(|(k, (ms, _))| (k.clone(), *ms))
            .collect();
        let counts: BTreeMap<_, _> = metrics.iter().map(|(k, (_, n))| (k.clone(), *n)).collect();
        json!({"total_ms":self.started.elapsed().as_secs_f64()*1000.0,"queue_ms":TOKEN.with(|v|v.borrow().as_ref().map_or(0.0,|(_,ms)|*ms)),"phase_ms":phases,"counts":counts,"scope":"local-execute-excludes-client-inference-and-response-encoding","nested_phases":true})
    }
}
impl Drop for Measurement {
    fn drop(&mut self) {
        METRICS.with(|v| v.replace(self.previous.take()));
    }
}
pub struct Span {
    name: &'static str,
    started: Option<Instant>,
}
pub(crate) fn record(name: &'static str, milliseconds: f64) {
    METRICS.with(|v| {
        if let Some(map) = v.borrow_mut().as_mut() {
            let entry = map.entry(name.into()).or_default();
            entry.0 += milliseconds;
            entry.1 += 1;
        }
    });
}
pub(crate) fn count(name: &'static str, number: u64) {
    METRICS.with(|v| {
        if let Some(map) = v.borrow_mut().as_mut() {
            map.entry(name.into()).or_default().1 += number;
        }
    });
}
pub fn span(name: &'static str) -> Span {
    Span {
        name,
        started: METRICS.with(|v| v.borrow().is_some()).then(Instant::now),
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            record(self.name, started.elapsed().as_secs_f64() * 1000.0);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_interrupts_sleep_and_is_request_scoped() {
        let token = Cancellation::default();
        let copy = token.clone();
        let task = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            copy.cancel();
        });
        let started = Instant::now();
        {
            let _guard = CancelScope::enter(token, 0.0);
            assert!(sleep(Duration::from_secs(2)).is_err());
        }
        task.join().unwrap();
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(check().is_ok());
    }
    #[test]
    fn telemetry_is_opt_in_and_contains_only_fixed_labels() {
        let m = Measurement::begin(true);
        {
            let _s = span("worker");
        }
        assert_eq!(m.value()["counts"]["worker"], 1);
        drop(m);
        let m = Measurement::begin(false);
        {
            let _s = span("absent");
        }
        assert_eq!(m.value()["counts"], json!({}));
    }
    #[test]
    fn deadline_bounds_a_worker_wait_without_poisoning_the_next_request() {
        let started = Instant::now();
        {
            let _deadline = DeadlineScope::enter(Duration::from_millis(20));
            let error = sleep(Duration::from_secs(2)).unwrap_err();
            assert_eq!(error.value()["code"], "WAIT_TIMEOUT");
        }
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(check().is_ok());
    }
}
