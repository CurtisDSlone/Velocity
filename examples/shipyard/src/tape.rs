//! Recorded calls for the replay bindings.

use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One call that reached a port: what it was asked and what it answered.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Call<I, O> {
    pub input: I,
    pub result: Result<O, String>,
}

/// Recorded calls handed back in order. Being asked anything but the next recorded input is an
/// error, so a replay also proves that each stage was given what the earlier ones produced.
#[derive(Debug)]
pub struct Tape<I, O> {
    calls: Vec<Call<I, O>>,
    next: AtomicUsize,
}

impl<I: Debug + PartialEq, O: Clone> Tape<I, O> {
    pub fn new(calls: Vec<Call<I, O>>) -> Self {
        Self {
            calls,
            next: AtomicUsize::new(0),
        }
    }

    pub fn play(&self, input: &I) -> Result<O, String> {
        let Some(call) = self.calls.get(self.next.load(Ordering::Relaxed)) else {
            return Err(format!(
                "replay diverged: nothing more was recorded, but {input:?} was asked"
            ));
        };
        if call.input != *input {
            return Err(format!(
                "replay diverged: recorded {:?}, but {input:?} was asked",
                call.input
            ));
        }
        self.next.fetch_add(1, Ordering::Relaxed);
        call.result.clone()
    }

    /// How many recorded calls have been made.
    #[cfg(test)]
    pub fn played(&self) -> usize {
        self.next.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tape_answers_in_order_and_refuses_anything_else() {
        let tape = Tape::new(vec![
            Call {
                input: "a",
                result: Ok(1),
            },
            Call {
                input: "b",
                result: Err("down".to_owned()),
            },
        ]);
        assert_eq!(
            tape.play(&"b").unwrap_err(),
            "replay diverged: recorded \"a\", but \"b\" was asked"
        );
        assert_eq!(tape.play(&"a"), Ok(1));
        assert_eq!(tape.play(&"b").unwrap_err(), "down");
        assert_eq!(
            tape.play(&"a").unwrap_err(),
            "replay diverged: nothing more was recorded, but \"a\" was asked"
        );
        assert_eq!(tape.played(), 2);
    }
}
