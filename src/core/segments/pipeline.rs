use std::{
    collections::BTreeMap,
    sync::{Condvar, Mutex, mpsc},
    thread,
};

pub(crate) const PIPELINE_WORKERS: usize = 4;
pub(crate) const MAX_IN_FLIGHT: usize = 8;

/// Buffers out-of-order completed segments and flushes contiguous runs
/// starting from `next_index` as soon as they become available.
pub(crate) struct ContiguousFlusher<T> {
    next_index: usize,
    pending: BTreeMap<usize, T>,
}

impl<T> ContiguousFlusher<T> {
    pub(crate) fn new() -> Self {
        Self {
            next_index: 0,
            pending: BTreeMap::new(),
        }
    }

    /// Inserts a completed segment at `index` and returns an iterator over
    /// all newly contiguous segments ready to be flushed in order.
    pub(crate) fn push(&mut self, index: usize, item: T) -> DrainReady<'_, T> {
        debug_assert!(
            index >= self.next_index,
            "duplicate or past segment index {index} (next_index={})",
            self.next_index
        );
        self.pending.insert(index, item);
        DrainReady { flusher: self }
    }

    pub(crate) fn next_index(&self) -> usize {
        self.next_index
    }

    #[cfg(test)]
    pub(crate) fn pending_len(&self) -> usize {
        self.pending.len()
    }
}

pub(crate) struct DrainReady<'a, T> {
    flusher: &'a mut ContiguousFlusher<T>,
}

impl<T> Iterator for DrainReady<'_, T> {
    type Item = (usize, T);

    fn next(&mut self) -> Option<Self::Item> {
        let index = self.flusher.next_index;
        let item = self.flusher.pending.remove(&index)?;
        self.flusher.next_index += 1;
        Some((index, item))
    }
}

struct GateState {
    next_dispatch: usize,
    flushed: usize,
    cancelled: bool,
}

/// Bounds how far ahead worker threads can fetch past the last flushed segment.
struct PipelineGate {
    max_in_flight: usize,
    state: Mutex<GateState>,
    cvar: Condvar,
}

impl PipelineGate {
    fn new(max_in_flight: usize) -> Self {
        Self {
            max_in_flight: max_in_flight.max(1),
            state: Mutex::new(GateState {
                next_dispatch: 0,
                flushed: 0,
                cancelled: false,
            }),
            cvar: Condvar::new(),
        }
    }

    fn claim_next(&self, total: usize) -> Option<usize> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if state.cancelled || state.next_dispatch >= total {
                return None;
            }
            if state.next_dispatch < state.flushed + self.max_in_flight {
                let index = state.next_dispatch;
                state.next_dispatch += 1;
                return Some(index);
            }
            state = self.cvar.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn mark_flushed(&self, next_index: usize) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if next_index > state.flushed {
            state.flushed = next_index;
            self.cvar.notify_all();
        }
    }

    fn cancel(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.cancelled {
            state.cancelled = true;
            self.cvar.notify_all();
        }
    }
}

/// Runs a bounded-window concurrent fetch pipeline that flushes contiguous
/// completed segments in strict index order as soon as they become ready.
pub(crate) fn run_pipeline<T, E, Fetch, Flush>(
    total: usize,
    workers: usize,
    max_in_flight: usize,
    fetch: Fetch,
    mut flush: Flush,
) -> Result<(), E>
where
    T: Send,
    E: Send,
    Fetch: Fn(usize) -> Result<T, E> + Sync,
    Flush: FnMut(usize, T) -> Result<(), E>,
{
    if total == 0 {
        return Ok(());
    }
    let worker_count = workers.clamp(1, total);
    let gate = PipelineGate::new(max_in_flight.max(worker_count));
    let (tx, rx) = mpsc::channel::<(usize, Result<T, E>)>();

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let tx = tx.clone();
            let gate = &gate;
            let fetch = &fetch;
            scope.spawn(move || {
                while let Some(index) = gate.claim_next(total) {
                    let result = fetch(index);
                    let failed = result.is_err();
                    if tx.send((index, result)).is_err() || failed {
                        break;
                    }
                }
            });
        }
        drop(tx);

        let mut flusher = ContiguousFlusher::new();
        while flusher.next_index() < total {
            let Ok((index, result)) = rx.recv() else {
                break;
            };
            match result {
                Ok(item) => {
                    for (ready_idx, ready_item) in flusher.push(index, item) {
                        if let Err(err) = flush(ready_idx, ready_item) {
                            gate.cancel();
                            return Err(err);
                        }
                    }
                    gate.mark_flushed(flusher.next_index());
                }
                Err(err) => {
                    gate.cancel();
                    return Err(err);
                }
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };

    #[test]
    fn contiguous_flusher_drains_in_order_when_gaps_close() {
        let mut flusher = ContiguousFlusher::new();

        // Out-of-order arrivals before index 0 cannot flush yet.
        assert_eq!(flusher.push(2, "seg2").collect::<Vec<_>>(), vec![]);
        assert_eq!(flusher.push(1, "seg1").collect::<Vec<_>>(), vec![]);
        assert_eq!(flusher.next_index(), 0);
        assert_eq!(flusher.pending_len(), 2);

        // Arrival of index 0 flushes 0, 1, 2 immediately.
        assert_eq!(
            flusher.push(0, "seg0").collect::<Vec<_>>(),
            vec![(0, "seg0"), (1, "seg1"), (2, "seg2")]
        );
        assert_eq!(flusher.next_index(), 3);
        assert_eq!(flusher.pending_len(), 0);

        // Subsequent in-order arrival flushes immediately with zero buffering.
        assert_eq!(flusher.push(3, "seg3").collect::<Vec<_>>(), vec![(3, "seg3")]);
        assert_eq!(flusher.next_index(), 4);
        assert_eq!(flusher.pending_len(), 0);
    }

    #[test]
    fn pipeline_flushes_ordered_output_under_out_of_order_completion() {
        let total = 24;
        let mut flushed = Vec::new();
        let result = run_pipeline(
            total,
            4,
            8,
            |idx| -> Result<usize, String> {
                // Make earlier segments occasionally slower than later ones.
                if idx % 3 == 0 {
                    thread::sleep(Duration::from_millis(5));
                }
                Ok(idx * 10)
            },
            |idx, val| {
                flushed.push((idx, val));
                Ok(())
            },
        );
        assert!(result.is_ok());
        let expected: Vec<_> = (0..total).map(|i| (i, i * 10)).collect();
        assert_eq!(flushed, expected);
    }

    #[test]
    fn pipeline_respects_max_in_flight_window() {
        let total = 16;
        let max_in_flight = 4;
        let active = AtomicUsize::new(0);
        let peak_active = AtomicUsize::new(0);
        let mut flushed = Vec::new();

        let result = run_pipeline(
            total,
            4,
            max_in_flight,
            |idx| -> Result<usize, String> {
                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak_active.fetch_max(current, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(2));
                active.fetch_sub(1, Ordering::SeqCst);
                Ok(idx)
            },
            |idx, val| {
                flushed.push((idx, val));
                Ok(())
            },
        );

        assert!(result.is_ok());
        assert_eq!(flushed.len(), total);
        assert!(peak_active.load(Ordering::SeqCst) <= max_in_flight);
    }

    #[test]
    fn pipeline_cancels_remaining_work_on_fetch_error() {
        let fetched_count = AtomicUsize::new(0);
        let mut flushed = Vec::new();

        let result = run_pipeline(
            100,
            4,
            6,
            |idx| -> Result<usize, String> {
                fetched_count.fetch_add(1, Ordering::SeqCst);
                if idx == 2 {
                    return Err("boom".to_owned());
                }
                thread::sleep(Duration::from_millis(2));
                Ok(idx)
            },
            |idx, val| {
                flushed.push((idx, val));
                Ok(())
            },
        );

        assert_eq!(result, Err("boom".to_owned()));
        // Should stop early rather than fetching all 100 segments.
        assert!(fetched_count.load(Ordering::SeqCst) < 20);
    }
}
