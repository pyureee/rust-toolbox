use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
pub type Random = Arc<dyn Fn() -> f64 + Send + Sync>;
pub fn system() -> Random {
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
        ^ u64::from(std::process::id());
    let state = Arc::new(AtomicU64::new(seed.max(1)));
    Arc::new(move || {
        let mut old = state.load(Ordering::Relaxed);
        loop {
            let mut next = old;
            next ^= next << 13;
            next ^= next >> 7;
            next ^= next << 17;
            match state.compare_exchange_weak(old, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return (next >> 11) as f64 / 9007199254740992.0,
                Err(value) => old = value,
            }
        }
    })
}
pub fn range(random: &Random, min: u64, max: u64) -> u64 {
    min + (random() * ((max - min + 1) as f64)).floor() as u64
}
