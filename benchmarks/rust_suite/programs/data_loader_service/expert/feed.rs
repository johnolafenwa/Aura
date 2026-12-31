//! The batches of a rank: its lanes work ahead in threads of their own and take turns.

use std::io;
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::batch;
use crate::fault::{Fault, Result};
use crate::lane::{Lane, Made};
use crate::position::{LaneState, Position};
use crate::queue::{queue, Receiver};
use crate::settings::Config;

struct Worker {
    /// Gives batches until the lane has ended or stopped with a fault.
    batches: Receiver<Result<Made>>,
    ended: bool,
    fault: Option<Fault>,
}

pub struct Feed {
    workers: Vec<Worker>,
    threads: Vec<JoinHandle<()>>,
    position: Position,
}

impl Feed {
    pub fn start(config: &Arc<Config>, rank: usize, position: Position) -> Feed {
        let (mut workers, mut threads) = (Vec::new(), Vec::new());
        for (worker, state) in position.lanes.iter().enumerate() {
            let (sender, batches) = queue(config.settings.prefetch);
            let (config, state): (_, Arc<LaneState>) = (config.clone(), state.clone());
            threads.push(std::thread::spawn(move || {
                let mut lane = match Lane::new(config, rank, worker, &state) {
                    Ok(lane) => lane,
                    Err(fault) => {
                        sender.send(Err(fault));
                        return;
                    }
                };
                while let Some(made) = lane.next().transpose() {
                    let failed = made.is_err();
                    if !sender.send(made) || failed {
                        return;
                    }
                }
            }));
            workers.push(Worker {
                batches,
                ended: false,
                fault: None,
            });
        }
        Feed {
            workers,
            threads,
            position,
        }
    }

    /// The position after the last batch.
    pub fn position(&self) -> &Position {
        &self.position
    }

    /// The frame of the next batch, or nothing once all lanes have ended.
    /// Calls `idle` before it waits for a lane.
    pub fn next(
        &mut self,
        mut idle: impl FnMut() -> io::Result<()>,
    ) -> io::Result<Result<Option<Vec<u8>>>> {
        let count = self.workers.len();
        for step in 0..count {
            let turn = (self.position.turn + step) % count;
            let worker = &mut self.workers[turn];
            if let Some(fault) = &worker.fault {
                return Ok(Err(fault.clone()));
            }
            if worker.ended {
                continue;
            }
            if worker.batches.is_empty() {
                idle()?;
            }
            match worker.batches.receive() {
                Some(Ok(Made { mut frame, state })) => {
                    batch::finish(&mut frame, self.position.batch);
                    self.position.batch += 1;
                    self.position.turn = (turn + 1) % count;
                    self.position.lanes[turn] = Arc::new(state);
                    return Ok(Ok(Some(frame)));
                }
                Some(Err(fault)) => {
                    worker.fault = Some(fault.clone());
                    return Ok(Err(fault));
                }
                None => worker.ended = true,
            }
        }
        Ok(Ok(None))
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        // Lanes stop when nobody can receive their batches.
        self.workers.clear();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}
