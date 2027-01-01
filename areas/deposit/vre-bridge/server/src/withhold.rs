//! Which panics' payloads a panic hook must not log: those raised by the bridge's own work, whose
//! message may quote the data it handles, a dump's contents included.

use std::cell::Cell;
use std::future::Future;

use tokio::task::JoinHandle;

thread_local! {
    static WITHHELD: Cell<bool> = const { Cell::new(false) };
}

/// Whether the code running on this thread is the bridge's work. A panic hook asks it while the
/// panic unwinds from that work, and then logs no payload.
#[must_use]
pub fn panic_payload_withheld() -> bool {
    WITHHELD.get()
}

/// Runs `f` with this thread's panics withheld.
pub(crate) fn withheld<T>(f: impl FnOnce() -> T) -> T {
    let _scope = Scope(WITHHELD.replace(true));
    f()
}

#[expect(clippy::disallowed_methods)]
pub(crate) fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future<Output: Send> + Send + 'static,
{
    tokio::spawn(withhold(future))
}

/// `tokio::task::spawn_blocking` inside the caller's span, so what the store logs there names the
/// project and server, with its panics' payloads withheld.
#[expect(clippy::disallowed_methods)]
pub(crate) fn spawn_blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    let span = tracing::Span::current();
    tokio::task::spawn_blocking(move || withheld(|| span.in_scope(f)))
}

/// `future`, with every poll of it withheld, on whichever runtime thread polls it. A task it
/// spawns is not covered: [`spawn`] covers that one too.
fn withhold<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let mut future = Box::pin(future);
    std::future::poll_fn(move |cx| withheld(|| future.as_mut().poll(cx)))
}

/// Restores the flag as it was, on return and on unwind alike.
struct Scope(bool);

impl Drop for Scope {
    fn drop(&mut self) {
        WITHHELD.set(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_withheld_only_inside_and_restored_after() {
        assert!(!panic_payload_withheld());
        assert!(withheld(panic_payload_withheld));
        assert!(withheld(|| withheld(|| true) && panic_payload_withheld()));
        assert!(!panic_payload_withheld());
    }

    #[test]
    fn test_withheld_restored_after_a_panic() {
        let caught = std::panic::catch_unwind(|| withheld(|| panic!("a payload")));
        assert!(caught.is_err());
        assert!(!panic_payload_withheld());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_spawn_covers_every_poll_and_spawn_blocking_its_closure() {
        let polled = spawn(async {
            let before = panic_payload_withheld();
            tokio::task::yield_now().await;
            before && panic_payload_withheld()
        });
        assert!(polled.await.unwrap());

        let blocking = spawn_blocking(panic_payload_withheld);
        assert!(blocking.await.unwrap());

        let unwrapped = tokio::spawn(async { panic_payload_withheld() });
        assert!(!unwrapped.await.unwrap());
    }
}
