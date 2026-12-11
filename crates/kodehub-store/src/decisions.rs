//! The hub's handle on the decision model (build spec A3.9: H-24, H-25).
//!
//! Every fast routing or scoring decision the hub makes goes through `Decisions::ask`: queue
//! priority (`Store::enqueue`), which nodes to lock (`Store::recommend_locks`), the outcome of
//! a negotiation (`negotiation.rs`) and an agent's anomaly score (`guardrails.rs`). The
//! backend is plain rules unless another is set; whatever it is, its answers are held to the
//! bounds of the question (`kodehub_core::decision::decide_bounded`). No generative LLM is
//! involved (A2, O-3).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, RwLock};

use kodehub_core::decision::{decide_bounded, Decision, DecisionModel, Question, Rules};
use serde_json::{json, Value};

#[derive(Debug, Clone)]
pub struct Decisions {
    model: Arc<RwLock<Arc<dyn DecisionModel>>>,
    asked: Arc<Mutex<BTreeMap<&'static str, u64>>>,
}

impl Default for Decisions {
    fn default() -> Self {
        Decisions {
            model: Arc::new(RwLock::new(Arc::new(Rules))),
            asked: Default::default(),
        }
    }
}

impl Decisions {
    /// Replace the backend (a decision model, a small LLM behind this interface, or a test's
    /// stub). Every clone of the store sees it.
    pub fn set(&self, model: Arc<dyn DecisionModel>) {
        *self.model.write().unwrap() = model;
    }

    pub fn backend(&self) -> String {
        self.model.read().unwrap().name().to_string()
    }

    /// Ask the backend, bounded.
    pub fn ask(&self, q: &Question) -> Decision {
        let model = self.model.read().unwrap().clone();
        *self.asked.lock().unwrap().entry(q.use_name()).or_default() += 1;
        decide_bounded(model.as_ref(), q)
    }

    /// A score from 0 to 1.
    pub fn score(&self, q: &Question) -> f64 {
        match self.ask(q) {
            Decision::Score(s) => s,
            _ => 0.0,
        }
    }

    pub fn yes(&self, q: &Question) -> bool {
        matches!(self.ask(q), Decision::YesNo(true))
    }

    pub fn choice(&self, q: &Question) -> String {
        match self.ask(q) {
            Decision::Choice(c) => c,
            _ => String::new(),
        }
    }

    /// The backend's name and how often each use asked it since this process started.
    pub fn status(&self) -> Value {
        json!({"backend": self.backend(), "asked": *self.asked.lock().unwrap(),
               "uses": ["queue_priority", "lock_recommendation", "negotiation_outcome", "anomaly_score"]})
    }
}
