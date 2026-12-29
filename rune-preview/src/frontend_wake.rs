//! Scoped, transport-independent async watch-to-frontend wake adapter.
//! It observes core watch channels only; it never issues a device request or synthesizes a sample.
use dewpoint_core::{
    display_temp::{DISPLAY_TEMP_MAX_AGE, DisplayTemperature, DisplayTemperatureState},
    snapshot::{ConnStatus, Snapshot},
};
use std::{future::pending, sync::Arc, time::Instant};
use tokio::{
    runtime::Handle,
    sync::{oneshot, watch},
    task::JoinHandle,
};
fn deadline(sample: Option<DisplayTemperature>) -> Option<Instant> {
    sample.and_then(|s| s.received_at.checked_add(DISPLAY_TEMP_MAX_AGE))
}
fn visible(s: &Snapshot, t: &DisplayTemperatureState, now: Instant) -> Option<DisplayTemperature> {
    t.visible(
        s.connection.status == ConnStatus::Connected && s.device.is_some() && s.carta.is_none(),
        s.live.temp_display_epoch,
        s.live.temp_display_sequence,
        now,
    )
}
async fn await_deadline(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
        None => pending::<()>().await,
    }
}
pub struct WakeObserver {
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}
impl WakeObserver {
    pub fn start(
        handle: &Handle,
        mut snapshots: watch::Receiver<Arc<Snapshot>>,
        mut temperatures: watch::Receiver<DisplayTemperatureState>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (stop, mut stop_rx) = oneshot::channel();
        let task = handle.spawn(async move {
            loop {
                let at = {
                    let s = snapshots.borrow();
                    let t = temperatures.borrow();
                    deadline(visible(&s, &t, Instant::now()))
                };
                tokio::select! {biased;
                  _=&mut stop_rx=>break,
                  r=snapshots.changed()=>{if r.is_err(){break;}wake();},
                  r=temperatures.changed()=>{if r.is_err(){break;}wake();},
                  _=await_deadline(at)=>{wake();},
                }
            }
        });
        Self {
            stop: Some(stop),
            task: Some(task),
        }
    }
    #[cfg(test)]
    pub async fn shutdown(mut self) {
        self.signal_stop();
        if let Some(t) = self.task.take() {
            let _ = t.await;
        }
    }
    fn signal_stop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
    }
}
impl Drop for WakeObserver {
    fn drop(&mut self) {
        self.signal_stop();
        // Detach the already-signalled observer, as dropping its JoinHandle did
        // previously. Only the test harness awaits shutdown explicitly.
        drop(self.task.take());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    #[test]
    fn expiration_deadline_comes_only_from_accepted_sample() {
        let at = Instant::now();
        let sample = DisplayTemperature {
            epoch: 1,
            sequence: 2,
            temp_f: 500.0,
            state: dewpoint_core::fields::OpState::Idle,
            received_at: at,
        };
        assert_eq!(deadline(Some(sample)), at.checked_add(DISPLAY_TEMP_MAX_AGE));
        assert!(deadline(None).is_none());
    }
    #[tokio::test]
    async fn both_watch_channels_wake_and_shutdown_stops() {
        let (st, sr) = watch::channel(Arc::new(Snapshot::default()));
        let (tt, tr) = watch::channel(DisplayTemperatureState::default());
        let count = Arc::new(AtomicUsize::new(0));
        let n = count.clone();
        let observer = WakeObserver::start(&Handle::current(), sr, tr, move || {
            n.fetch_add(1, Ordering::SeqCst);
        });
        st.send_replace(Arc::new(Snapshot::default()));
        tt.send_replace(DisplayTemperatureState::default());
        tokio::time::timeout(Duration::from_secs(1), async {
            while count.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        observer.shutdown().await;
        let before = count.load(Ordering::SeqCst);
        st.send_replace(Arc::new(Snapshot::default()));
        tt.send_replace(DisplayTemperatureState::default());
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert_eq!(count.load(Ordering::SeqCst), before);
    }
}
