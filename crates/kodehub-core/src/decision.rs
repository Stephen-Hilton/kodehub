//! The decision model interface (build spec A3.9: H-24, H-25).
//!
//! One pluggable interface answers the hub's fast routing and scoring questions with a
//! *bounded* decision: a choice among options it was given, a score from 0 to 1, or yes / no.
//! Backends can be a decision model, a small LLM or plain rules; the hub ships the rules
//! backend (`Rules`) and never needs a model of its own (A2). The interface is synchronous and
//! pure, so a backend cannot reach the graph: everything it may use is in the question.
//!
//! The four uses (H-25): queue priority, which nodes to lock, the outcome of a negotiation,
//! and how anomalous an agent's recent work is.

use std::fmt::Debug;

use serde::{Deserialize, Serialize};

/// The five outcomes of a negotiation between a lock holder (A) and an agent that needs the
/// same node (B), as the build spec lists them (H-12).
pub const NEGOTIATION_OUTCOMES: &[&str] = &[
    "a_absorbs_b",
    "b_absorbs_a",
    "independent_then_merge",
    "a_then_b",
    "b_then_a",
];

/// What each negotiation outcome means, for people and agents.
pub fn outcome_text(outcome: &str) -> &'static str {
    match outcome {
        "a_absorbs_b" => "the holder takes over the other agent's changes",
        "b_absorbs_a" => "the other agent takes over the holder's changes",
        "independent_then_merge" => "both change independently and merge afterwards",
        "a_then_b" => "the holder goes first, then the other agent",
        "b_then_a" => "the other agent goes first, then the holder",
        _ => "unknown outcome",
    }
}

/// One question to the decision model. Each carries all the facts a backend may use.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "use", rename_all = "snake_case")]
pub enum Question {
    /// Score the priority of a new work item. The answer is a score from 0 to 1; the queue
    /// stores it times 100.
    QueuePriority {
        /// The priority the caller asked for (0 to 100).
        requested: i64,
        kind: String,
        agent_type: String,
        /// Tests that fail and that this item is to fix.
        failing_tests: usize,
        /// Items that wait for this one.
        depends_on: usize,
    },
    /// Should this node be locked for the declared change? The answer is yes or no.
    LockRecommendation {
        /// The node's collection (`code`, `tests`, `components`, …).
        collection: String,
        /// The agent named it in its declared intent.
        declared: bool,
        /// Another session holds a live lock that covers it.
        held_by_other: bool,
    },
    /// Choose the outcome of a negotiation. The answer is one of `options`.
    NegotiationOutcome {
        /// The outcomes still on the table (a subset of `NEGOTIATION_OUTCOMES`).
        options: Vec<String>,
        /// Queue priority of the holder's work item (A) and of the other agent's (B).
        priority_a: i64,
        priority_b: i64,
        /// Nodes both declared, and how many each declared in all.
        shared_nodes: usize,
        nodes_a: usize,
        nodes_b: usize,
        /// The outcome each side asked for, when it named one.
        wanted_a: Option<String>,
        wanted_b: Option<String>,
    },
    /// How anomalous is this agent's recent work? The answer is a score from 0 to 1; at 1 the
    /// circuit breaker opens.
    AnomalyScore {
        /// Failed test rounds of the agent's changes inside the window.
        failures: u64,
        /// The number of failures the project allows inside the window.
        threshold: u64,
        /// Changes the agent handed in inside the window.
        submissions: u64,
    },
}

impl Question {
    /// The name of the use, as it appears in logs and in the hub's decision counters.
    pub fn use_name(&self) -> &'static str {
        match self {
            Question::QueuePriority { .. } => "queue_priority",
            Question::LockRecommendation { .. } => "lock_recommendation",
            Question::NegotiationOutcome { .. } => "negotiation_outcome",
            Question::AnomalyScore { .. } => "anomaly_score",
        }
    }
}

/// A bounded decision (H-24).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// One of the options the question offered.
    Choice(String),
    /// A score from 0 to 1.
    Score(f64),
    YesNo(bool),
}

/// The pluggable interface. A backend must answer every question; an answer outside the
/// question's bounds is replaced by the rules backend's (see `decide_bounded`).
pub trait DecisionModel: Send + Sync + Debug {
    /// The backend's name (`rules`, or the model's).
    fn name(&self) -> &str;
    fn decide(&self, q: &Question) -> Decision;
}

/// Plain rules: the backend the hub ships. Deterministic, no model.
#[derive(Debug, Clone, Default)]
pub struct Rules;

impl DecisionModel for Rules {
    fn name(&self) -> &str {
        "rules"
    }

    fn decide(&self, q: &Question) -> Decision {
        match q {
            // the static rule: the priority that was asked for
            Question::QueuePriority { requested, .. } => {
                Decision::Score((*requested).clamp(0, 100) as f64 / 100.0)
            }
            // lock what you declared, at the level of code, tests and components, unless
            // someone else holds it (then the lock would be refused: negotiate instead)
            Question::LockRecommendation {
                collection,
                declared,
                held_by_other,
            } => Decision::YesNo(
                *declared
                    && !*held_by_other
                    && matches!(collection.as_str(), "code" | "tests" | "components"),
            ),
            Question::NegotiationOutcome {
                options,
                priority_a,
                priority_b,
                shared_nodes,
                nodes_a,
                nodes_b,
                wanted_a,
                wanted_b,
            } => {
                let has = |o: &str| options.iter().any(|x| x == o);
                // both sides ask for the same thing: that
                if let (Some(a), Some(b)) = (wanted_a, wanted_b) {
                    if a == b && has(a) {
                        return Decision::Choice(a.clone());
                    }
                }
                // nearly the same change: one of them does both (the holder, who has started)
                let union = nodes_a + nodes_b - (*shared_nodes).min(*nodes_a).min(*nodes_b);
                let overlap = if union == 0 {
                    0.0
                } else {
                    *shared_nodes as f64 / union as f64
                };
                if overlap >= 0.6 && has("a_absorbs_b") {
                    return Decision::Choice("a_absorbs_b".into());
                }
                // otherwise sequence by queue priority; the holder goes first on a tie
                let pick = if priority_b > priority_a {
                    "b_then_a"
                } else {
                    "a_then_b"
                };
                if has(pick) {
                    Decision::Choice(pick.into())
                } else {
                    Decision::Choice(options.first().cloned().unwrap_or_default())
                }
            }
            Question::AnomalyScore {
                failures,
                threshold,
                ..
            } => {
                if *threshold == 0 {
                    // the breaker is switched off
                    Decision::Score(0.0)
                } else {
                    Decision::Score((*failures as f64 / *threshold as f64).min(1.0))
                }
            }
        }
    }
}

/// Ask a backend and hold it to the bounds of the question: a choice must be one of the
/// options, a score is clamped to 0..=1, and an answer of the wrong kind is replaced by the
/// rules backend's. The hub only ever calls a backend through this.
pub fn decide_bounded(model: &dyn DecisionModel, q: &Question) -> Decision {
    let d = model.decide(q);
    let ok = match (q, &d) {
        (Question::QueuePriority { .. } | Question::AnomalyScore { .. }, Decision::Score(s)) => {
            s.is_finite()
        }
        (Question::LockRecommendation { .. }, Decision::YesNo(_)) => true,
        (Question::NegotiationOutcome { options, .. }, Decision::Choice(c)) => {
            options.iter().any(|o| o == c)
        }
        _ => false,
    };
    match (ok, d) {
        (true, Decision::Score(s)) => Decision::Score(s.clamp(0.0, 1.0)),
        (true, d) => d,
        (false, _) => Rules.decide(q),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn negotiation(pa: i64, pb: i64, shared: usize, na: usize, nb: usize) -> Question {
        Question::NegotiationOutcome {
            options: NEGOTIATION_OUTCOMES.iter().map(|s| s.to_string()).collect(),
            priority_a: pa,
            priority_b: pb,
            shared_nodes: shared,
            nodes_a: na,
            nodes_b: nb,
            wanted_a: None,
            wanted_b: None,
        }
    }

    #[test]
    fn the_rules_backend_answers_each_use_with_its_kind_of_decision() {
        let r = Rules;
        assert_eq!(
            r.decide(&Question::QueuePriority {
                requested: 70,
                kind: "implement".into(),
                agent_type: "coding".into(),
                failing_tests: 0,
                depends_on: 0
            }),
            Decision::Score(0.7)
        );
        let lock = |collection: &str, declared, held_by_other| {
            r.decide(&Question::LockRecommendation {
                collection: collection.into(),
                declared,
                held_by_other,
            })
        };
        assert_eq!(lock("code", true, false), Decision::YesNo(true));
        assert_eq!(lock("code", true, true), Decision::YesNo(false));
        assert_eq!(lock("contexts", true, false), Decision::YesNo(false));
        assert_eq!(lock("code", false, false), Decision::YesNo(false));
        // sequence by priority, the holder first on a tie
        assert_eq!(
            r.decide(&negotiation(50, 100, 1, 5, 5)),
            Decision::Choice("b_then_a".into())
        );
        assert_eq!(
            r.decide(&negotiation(50, 50, 1, 5, 5)),
            Decision::Choice("a_then_b".into())
        );
        // nearly the same change: the holder absorbs
        assert_eq!(
            r.decide(&negotiation(50, 100, 4, 5, 5)),
            Decision::Choice("a_absorbs_b".into())
        );
        let anomaly = |failures, threshold| {
            r.decide(&Question::AnomalyScore {
                failures,
                threshold,
                submissions: 5,
            })
        };
        assert_eq!(anomaly(1, 4), Decision::Score(0.25));
        assert_eq!(anomaly(9, 3), Decision::Score(1.0));
        assert_eq!(anomaly(9, 0), Decision::Score(0.0), "switched off");
    }

    /// A backend that answers everything out of bounds.
    #[derive(Debug)]
    struct Wild;
    impl DecisionModel for Wild {
        fn name(&self) -> &str {
            "wild"
        }
        fn decide(&self, q: &Question) -> Decision {
            match q {
                Question::QueuePriority { .. } => Decision::Score(7.5),
                Question::AnomalyScore { .. } => Decision::Score(f64::NAN),
                Question::LockRecommendation { .. } => Decision::Choice("everything".into()),
                Question::NegotiationOutcome { .. } => Decision::Choice("fight".into()),
            }
        }
    }

    #[test]
    fn a_backend_is_held_to_the_bounds_of_the_question() {
        let w = Wild;
        // a score above 1 is clamped
        assert_eq!(
            decide_bounded(
                &w,
                &Question::QueuePriority {
                    requested: 10,
                    kind: String::new(),
                    agent_type: String::new(),
                    failing_tests: 0,
                    depends_on: 0
                }
            ),
            Decision::Score(1.0)
        );
        // not a number, the wrong kind, and a choice that was not offered: the rules answer
        assert_eq!(
            decide_bounded(
                &w,
                &Question::AnomalyScore {
                    failures: 1,
                    threshold: 2,
                    submissions: 1
                }
            ),
            Decision::Score(0.5)
        );
        assert_eq!(
            decide_bounded(
                &w,
                &Question::LockRecommendation {
                    collection: "code".into(),
                    declared: true,
                    held_by_other: false
                }
            ),
            Decision::YesNo(true)
        );
        assert_eq!(
            decide_bounded(&w, &negotiation(10, 90, 1, 5, 5)),
            Decision::Choice("b_then_a".into())
        );
    }

    #[test]
    fn the_five_outcomes_are_the_ones_the_spec_lists() {
        assert_eq!(NEGOTIATION_OUTCOMES.len(), 5);
        for o in NEGOTIATION_OUTCOMES {
            assert_ne!(outcome_text(o), "unknown outcome");
        }
    }
}
