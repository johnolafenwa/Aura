//! The proof stability report (ADR-0244): `aura verify --stability` asks
//! the solver again about each check it proved, with other random seeds
//! and with half the resource limit, and reports a check whose answer
//! changes. Such a proof holds, but the next solver release, a reordered
//! fact or a small edit can lose it, so it is worth a hint (`by`, `calc`,
//! a lemma or a trigger) that makes the proof plain.

use super::*;

/// A way of asking again: Z3's random seed, the share of the limit, and
/// what the report calls it.
pub(super) struct Variant {
    pub seed: u32,
    pub divisor: u64,
    pub name: &'static str,
}

/// The first entry asks the same way the run did, in the same order as
/// the others, so a change the others see comes from the variant and not
/// from the order of the questions.
pub(super) const VARIANTS: [Variant; 5] = [
    Variant {
        seed: 0,
        divisor: 1,
        name: "a fresh solver",
    },
    Variant {
        seed: 1,
        divisor: 1,
        name: "seed 1",
    },
    Variant {
        seed: 2,
        divisor: 1,
        name: "seed 2",
    },
    Variant {
        seed: 3,
        divisor: 1,
        name: "seed 3",
    },
    Variant {
        seed: 0,
        divisor: 2,
        name: "half the limit",
    },
];

/// The solvers of each variant, kept from one function to the next.
pub(super) type Slots = [Option<smt::Solver>; VARIANTS.len()];

/// By check of `exec`: the variants that did not prove a check the run
/// proved. A check the built-in engine proves is left out, since its
/// answer does not depend on the solver.
pub(super) fn stability(
    slots: &mut Slots,
    command: &smt::SolverCommand,
    timeout_ms: u64,
    exec: &exec::Exec<'_>,
    statuses: &[Status],
    engine_mode: EngineMode,
    trace: bool,
) -> std::result::Result<Vec<Vec<&'static str>>, String> {
    let mut lost = vec![Vec::new(); statuses.len()];
    let asked = asked_checks(exec, statuses, engine_mode);
    if asked.is_empty() {
        return Ok(lost);
    }
    let mut prelude = String::from("(push 1)\n");
    for decl in &exec.decls {
        prelude.push_str(decl);
        prelude.push('\n');
    }
    let described = exec.described_by();
    for (variant, slot) in VARIANTS.iter().zip(slots.iter_mut()) {
        let limit = (timeout_ms / variant.divisor).max(1);
        let start = || smt::Solver::start_seeded(command, limit, variant.seed);
        let mut lane = Lane::new(slot, &start);
        lane.send(&prelude)?;
        let mut asserted = 0usize;
        for &index in &asked {
            let obligation = &exec.obligations[index];
            let exec::Goal::Holds(goal) = &obligation.goal else {
                continue;
            };
            if obligation.facts > asserted {
                lane.send(&shared_facts(exec, asserted, obligation.facts))?;
                asserted = obligation.facts;
            }
            let answer = lane.ask(
                &check_query(
                    exec,
                    &described,
                    obligation,
                    goal,
                    &exec.lazy_reached(obligation),
                ),
                None,
            )?;
            if trace {
                eprintln!(
                    "; {} at {}:{} with {} => {answer:?}",
                    obligation.message, obligation.span.line, obligation.span.column, variant.name
                );
            }
            if answer != Status::Proved {
                lost[index].push(variant.name);
            }
        }
        lane.close();
    }
    Ok(lost)
}

/// The checks the stability report asks about: proved, by the solver,
/// with a goal of their own.
fn asked_checks(exec: &exec::Exec<'_>, statuses: &[Status], engine_mode: EngineMode) -> Vec<usize> {
    let mut engine = (engine_mode != EngineMode::Off).then(|| {
        let mut engine = aura_proof::Engine::new();
        for decl in &exec.decls {
            engine.declare(decl);
        }
        engine
    });
    let described = exec.described_by();
    let mut asserted = 0usize;
    let mut asked = Vec::new();
    for (index, (obligation, status)) in exec.obligations.iter().zip(statuses).enumerate() {
        if let Some(engine) = engine.as_mut() {
            for fact in asserted..obligation.facts.max(asserted) {
                let shared = !exec.lazy.contains_key(&fact) && !exec.is_described(fact);
                engine.assume(shared.then_some(exec.facts[fact].as_str()));
            }
        }
        asserted = asserted.max(obligation.facts);
        let exec::Goal::Holds(goal) = &obligation.goal else {
            continue;
        };
        // An example's proof is a model, which no seed takes away.
        if *status != Status::Proved || obligation.kind == ObligationKind::Example {
            continue;
        }
        // The engine sees the same query the run gave it: without the
        // facts kept for a second try.
        let first: Vec<usize> = exec
            .lazy_reached(obligation)
            .into_iter()
            .filter(|index| !exec.second_try.contains(index))
            .collect();
        let query = check_query(exec, &described, obligation, goal, &first);
        let by_engine = engine.as_mut().is_some_and(|engine| {
            engine.prove(obligation.facts, &query, aura_proof::Budget::default())
                == aura_proof::Answer::Proved
        });
        if !by_engine {
            asked.push(index);
        }
    }
    asked
}
