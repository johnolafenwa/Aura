use super::*;

/// Runs `work` as the root task of a scheduler.
fn in_task(work: impl FnOnce() + Send + 'static) {
    run_lightweight_root_task(move || {
        work();
        Ok(Value::Unit)
    })
    .unwrap();
}

fn sleep_for(milliseconds: u64) -> RuntimeSchedulerWakeReason {
    sleep_with_runtime_scheduler(
        Duration::from_millis(milliseconds),
        current_lightweight_task_cancellation().as_ref(),
    )
    .unwrap()
}

const MS: i128 = 1_000_000;

#[test]
fn a_spent_budget_traps_once_until_it_is_caught() {
    in_task(|| {
        assert!(time_budget_trap().is_none());
        begin_time_budget(0);
        assert_eq!(time_budget_trap().unwrap().code, "AU4012");
        assert!(time_budget_trap().is_none(), "the exits run");
        time_budget_trap_caught(false);
        assert!(time_budget_trap().is_some());
        end_time_budget();
        assert!(time_budget_trap().is_none());
    });
}

#[test]
fn a_wait_ends_with_the_budget() {
    in_task(|| {
        begin_time_budget(10 * MS);
        let start = Instant::now();
        assert_eq!(sleep_for(60_000), RuntimeSchedulerWakeReason::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(30));
        assert!(time_budget_cancellation()
            .unwrap()
            .message
            .contains("its budget of 10ms"));
        end_time_budget();
        assert!(time_budget_cancellation().is_none());
        assert_eq!(sleep_for(1), RuntimeSchedulerWakeReason::TimedOut);
    });
}

#[test]
fn the_shorter_of_two_budgets_counts() {
    in_task(|| {
        begin_time_budget(0);
        begin_time_budget(60_000 * MS);
        assert!(time_budget_trap().unwrap().message.contains("0ms"));
        end_time_budget();
        end_time_budget();

        begin_time_budget(i128::MAX);
        begin_time_budget(0);
        assert!(time_budget_trap().is_some());
        end_time_budget();
        assert!(time_budget_trap().is_none());
        assert_eq!(sleep_for(1), RuntimeSchedulerWakeReason::TimedOut);
        end_time_budget();
    });
}

#[test]
fn a_cancelled_task_is_not_out_of_time() {
    in_task(|| {
        let group = TaskGroupValue::new(&CancellationContext::default());
        group.cancel();
        begin_time_budget(0);
        assert!(time_budget_cancellation().is_some());
        CURRENT_LIGHTWEIGHT_TASK_CANCELLATION.with(|slot| {
            let mut slot = slot.borrow_mut();
            let merged = slot.as_ref().unwrap().merged(&group.child_cancellation());
            assert!(merged.budget.is_some());
            *slot = Some(merged);
        });
        assert!(time_budget_cancellation().is_none());
    });
}

#[test]
fn a_group_hands_its_budget_to_its_tasks() {
    in_task(|| {
        begin_time_budget(0);
        let group = TaskGroupValue::new(&current_lightweight_task_cancellation().unwrap());
        assert!(!group.is_cancelled());
        assert!(group.child_cancellation().is_cancelled());
        end_time_budget();
    });
}

#[test]
fn a_blocking_call_ends_with_the_budget() {
    in_task(|| {
        begin_time_budget(50 * MS);
        let start = Instant::now();
        let outcome = run_blocking_io(
            || {
                std::thread::sleep(Duration::from_secs(20));
                Ok(())
            },
            current_lightweight_task_cancellation().as_ref(),
        );
        assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(start.elapsed() < Duration::from_secs(10));
        end_time_budget();
    });
}

#[test]
fn exits_run_to_their_end_after_a_wait() {
    in_task(|| {
        begin_time_budget(0);
        assert_eq!(sleep_for(60_000), RuntimeSchedulerWakeReason::Cancelled);
        time_budget_unwinds();
        assert!(time_budget_trap().is_none());
        // A call that catches a trap of its own changes nothing.
        time_budget_trap_caught(time_budget_unwinding());
        assert!(time_budget_trap().is_none());
        // One with a budget has all of it, and only that.
        begin_time_budget(60_000 * MS);
        assert_eq!(sleep_for(1), RuntimeSchedulerWakeReason::TimedOut);
        begin_time_budget(0);
        assert!(time_budget_trap().is_some());
        end_time_budget();
        assert!(time_budget_trap().is_none());
        end_time_budget();
        assert!(time_budget_unwinding() && time_budget_trap().is_none());
        end_time_budget();
        assert!(!time_budget_unwinding());
    });
}
