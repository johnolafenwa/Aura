use super::*;
use std::collections::HashSet;

#[test]
fn every_task_runs_once_on_any_number_of_threads() {
    for threads in [0, 1, 2, 3, 16] {
        for tasks in [0, 1, 2, 5, 100] {
            let counts: Vec<AtomicUsize> = (0..tasks).map(|_| AtomicUsize::new(0)).collect();
            share(threads, tasks, &|task| {
                counts[task].fetch_add(1, Ordering::Relaxed);
            });
            assert!(
                counts.iter().all(|c| c.load(Ordering::Relaxed) == 1),
                "{tasks} tasks on {threads} threads"
            );
        }
    }
}

#[test]
fn products_at_once_and_inside_each_other_finish() {
    let total = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..50 {
                    share(4, 8, &|_| {
                        share(4, 3, &|_| {
                            total.fetch_add(1, Ordering::Relaxed);
                        });
                    });
                }
            });
        }
    });
    assert_eq!(total.load(Ordering::Relaxed), 4 * 50 * 8 * 3);
}

#[test]
fn helpers_wake_after_they_have_slept() {
    // The other tests may hold the helpers, so this tries until a job has
    // had them.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        std::thread::sleep(SPIN * 50);
        let threads = Mutex::new(HashSet::new());
        share(3, 12, &|_| {
            lock(&threads).insert(std::thread::current().id());
            std::thread::sleep(Duration::from_millis(5));
        });
        let used = lock(&threads).len();
        assert!((1..=3).contains(&used), "{used} threads");
        if used > 1 {
            break;
        }
        assert!(Instant::now() < deadline, "no helper joined a job");
    }
}

#[test]
fn a_panic_reaches_the_caller_and_the_helpers_survive() {
    for _ in 0..3 {
        let caught = catch_unwind(|| {
            share(4, 64, &|task| assert!(task != 7, "task seven"));
        });
        assert!(caught.is_err());
    }
    let done = AtomicUsize::new(0);
    share(4, 64, &|_| {
        done.fetch_add(1, Ordering::Relaxed);
    });
    assert_eq!(done.load(Ordering::Relaxed), 64);
}
