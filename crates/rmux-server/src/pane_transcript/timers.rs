use std::sync::atomic::Ordering;

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PaneGroundTimer {
    pub(crate) deadline: Instant,
    token: u64,
}

/// A uniquely owned, fail-open wake for one synchronized-output interval.
///
/// Exactly one append result, scheduler error, or worker job owns the claim.
/// Dropping the timer releases it so the pane can arm another wake.
#[derive(Debug)]
pub(crate) struct PaneSynchronizedOutputTimer {
    pub(crate) deadline: Instant,
    pub(super) token: u64,
    job_ownership: PaneSynchronizedOutputTimerJobOwnership,
}

/// The sole owner of a synchronized-output timer claim.
///
/// This guard deliberately is neither `Clone` nor `Copy`. It moves with the
/// timer through each hand-off: append result, scheduler send, worker queue,
/// and stale-job replacement. Any discarded result, failed send, queue
/// shutdown, or unwinding panic drops the guard and releases the claim.
#[derive(Debug)]
struct PaneSynchronizedOutputTimerJobOwnership {
    claimed: Arc<AtomicBool>,
}

impl Drop for PaneSynchronizedOutputTimerJobOwnership {
    fn drop(&mut self) {
        self.claimed.store(false, Ordering::Release);
    }
}

impl PaneTranscript {
    pub(super) fn refresh_ground_timer(&mut self, now: Instant) -> Option<PaneGroundTimer> {
        // One read can finish the previous string and start another. A split
        // ST alone keeps the original deadline.
        let started = self.terminal.take_ground_timer_started();
        if self.terminal.ground_timer_active() {
            if started || self.ground_timer_started_at.is_none() {
                self.ground_timer_started_at = Some(now);
                self.ground_timer_token = self.ground_timer_token.saturating_add(1);
                return Some(PaneGroundTimer {
                    deadline: now + PANE_INPUT_GROUND_TIMEOUT,
                    token: self.ground_timer_token,
                });
            }
            return None;
        }

        if self.ground_timer_started_at.take().is_some() {
            self.ground_timer_token = self.ground_timer_token.saturating_add(1);
        }
        None
    }

    pub(super) fn expire_ground_timer_if_due(&mut self, now: Instant) -> bool {
        let Some(started_at) = self.ground_timer_started_at else {
            return false;
        };
        if now.duration_since(started_at) < PANE_INPUT_GROUND_TIMEOUT {
            return false;
        }
        self.expire_ground_timer_now()
    }

    pub(crate) fn expire_ground_timer(&mut self, timer: PaneGroundTimer) -> bool {
        if self.ground_timer_token != timer.token || Instant::now() < timer.deadline {
            return false;
        }
        self.expire_ground_timer_now()
    }

    fn expire_ground_timer_now(&mut self) -> bool {
        if self.ground_timer_started_at.is_none() || !self.terminal.ground_timer_active() {
            return false;
        }
        self.terminal.ground_timer_expired();
        self.ground_timer_started_at = None;
        self.ground_timer_token = self.ground_timer_token.saturating_add(1);
        true
    }

    pub(super) fn refresh_synchronized_output_timer(
        &mut self,
        now: Instant,
        synchronized_output_started: bool,
    ) -> Option<PaneSynchronizedOutputTimer> {
        if self.terminal.synchronized_output_active() {
            if self.synchronized_output_started_at.is_none() || synchronized_output_started {
                self.synchronized_output_started_at = Some(now);
                self.synchronized_output_timer_token =
                    self.synchronized_output_timer_token.saturating_add(1);
            }
            // A successful compare-and-set transfers the sole claim to the
            // returned timer. It remains held until that timer is consumed or
            // dropped, so a rapid re-entry reuses its one live worker job.
            if self
                .synchronized_output_timer_job_claimed
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return None;
            }
            let started_at = self
                .synchronized_output_started_at
                .expect("active synchronized output has a timeout origin");
            return Some(PaneSynchronizedOutputTimer {
                deadline: started_at + PANE_SYNCHRONIZED_OUTPUT_TIMEOUT,
                token: self.synchronized_output_timer_token,
                job_ownership: PaneSynchronizedOutputTimerJobOwnership {
                    claimed: Arc::clone(&self.synchronized_output_timer_job_claimed),
                },
            });
        }

        self.clear_synchronized_output_timer();
        None
    }

    pub(super) fn expire_synchronized_output_if_due(&mut self, now: Instant) -> bool {
        let Some(started_at) = self.synchronized_output_started_at else {
            return false;
        };
        if now.duration_since(started_at) < PANE_SYNCHRONIZED_OUTPUT_TIMEOUT {
            return false;
        }
        self.finish_synchronized_output()
    }

    pub(crate) fn handle_synchronized_output_timer(
        &mut self,
        timer: PaneSynchronizedOutputTimer,
    ) -> (bool, Option<PaneSynchronizedOutputTimer>) {
        // Consume the timer's unique guard. An expired/inactive timer drops it;
        // a stale timer moves it into the replacement, preserving one live job
        // across release/re-entry without opening a second queue slot.
        let PaneSynchronizedOutputTimer {
            deadline,
            token,
            job_ownership,
        } = timer;
        if self.synchronized_output_timer_token == token && Instant::now() >= deadline {
            let changed = self.finish_synchronized_output();
            drop(job_ownership);
            return (changed, None);
        }

        let replacement =
            self.synchronized_output_started_at
                .map(|started_at| PaneSynchronizedOutputTimer {
                    deadline: started_at + PANE_SYNCHRONIZED_OUTPUT_TIMEOUT,
                    token: self.synchronized_output_timer_token,
                    job_ownership,
                });
        (false, replacement)
    }

    pub(crate) fn finish_synchronized_output(&mut self) -> bool {
        let changed = self.terminal.finish_synchronized_output();
        self.clear_synchronized_output_timer();
        changed
    }

    pub(super) fn clear_synchronized_output_timer(&mut self) {
        if self.synchronized_output_started_at.take().is_some() {
            self.synchronized_output_timer_token =
                self.synchronized_output_timer_token.saturating_add(1);
        }
        // Do not clear `synchronized_output_timer_job_claimed` here. A queued
        // job may still need to observe this token change and re-arm a later
        // interval; only its ownership guard may release the claim.
    }

    #[cfg(test)]
    pub(crate) fn force_ground_timer_expired_for_test(&mut self, timer: PaneGroundTimer) -> bool {
        if self.ground_timer_token != timer.token {
            return false;
        }
        self.expire_ground_timer_now()
    }

    #[cfg(test)]
    pub(crate) fn make_ground_timer_due_for_test(&mut self) {
        if self.ground_timer_started_at.is_some() {
            self.ground_timer_started_at = Some(Instant::now() - PANE_INPUT_GROUND_TIMEOUT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn program_status_ground_timer_rearms_for_consecutive_st() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for split in [false, true] {
            let mut pane = PaneTranscript::new(10, TerminalSize { cols: 80, rows: 24 });
            let first = pane.append_bytes_with_effects_at(b"\x1b]7501;state=done\x1b", start);
            assert!(!pane.program_status().observed());
            let old = first.ground_timer.unwrap();
            assert_eq!(old.deadline, at(5000));

            let joined = b"\\\x1b]7501;?\x1b";
            let next = if split {
                let end = pane.append_bytes_with_effects_at(&joined[..1], at(4900));
                assert!(end.ground_timer.is_none());
                assert!(end.replies.is_empty());
                &joined[1..]
            } else {
                &joined[..]
            };
            let second = pane.append_bytes_with_effects_at(next, at(4900));
            assert_eq!(pane.program_status().records()[0].state.as_str(), "done");
            assert!(second.replies.is_empty());
            let new = second
                .ground_timer
                .expect("new sequence needs its own timer");
            assert_ne!(new.token, old.token);
            assert_eq!(new.deadline, at(9900));
            assert!(!pane.force_ground_timer_expired_for_test(old));

            let end = pane.append_bytes_with_effects_at(b"\\", at(5100));
            assert_eq!(
                end.replies,
                b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\"
            );
            assert!(end.ground_timer.is_none());
            assert!(!pane.force_ground_timer_expired_for_test(new));
        }
    }

    #[test]
    fn program_status_ground_timer_keeps_deadline_across_fragments() {
        let mut pane = PaneTranscript::new(10, TerminalSize { cols: 80, rows: 24 });
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let first = pane.append_bytes_with_effects_at(b"\x1b]7501;", start);
        assert_eq!(first.ground_timer.unwrap().deadline, at(5000));
        let tail = pane.append_bytes_with_effects_at(b"?\x1b", at(4900));
        assert!(tail.ground_timer.is_none());
        assert!(tail.replies.is_empty());
        assert!(!pane.expire_ground_timer_if_due(at(4999)));
        assert!(pane.expire_ground_timer_if_due(at(5000)));
        let late = pane.append_bytes_with_effects_at(b"\\", at(5100));
        assert!(late.replies.is_empty());
    }
}
