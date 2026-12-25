use serde_json::{json, Value};

#[must_use]
pub fn totals<'a>(usages: impl Iterator<Item = (&'a Value, bool)>) -> Value {
    let mut totals = [0u64; 5];
    let (mut known, mut missing, mut known_messages, mut missing_messages) = (0usize, 0usize, 0usize, 0usize);
    let (mut cost, mut known_cost, mut missing_cost) = (0.0f64, 0usize, 0usize);
    for (usage, is_message) in usages {
        let reported_cost = (usage["costAvailable"] != false)
            .then(|| usage["cost"]["total"].as_f64())
            .flatten()
            .filter(|value| value.is_finite() && *value >= 0.0);
        if let Some(next) = reported_cost.map(|value| cost + value).filter(|value| value.is_finite()) {
            cost = next;
            known_cost += 1;
        } else {
            missing_cost += 1;
        }
        let values: Option<Vec<u64>> = ["input", "output", "cacheRead", "cacheWrite", "totalTokens"]
            .iter()
            .map(|field| usage[*field].as_u64())
            .collect();
        if let Some(values) = values {
            let next: Option<Vec<u64>> =
                totals.iter().zip(values).map(|(total, value)| total.checked_add(value)).collect();
            if let Some(next) = next {
                totals.copy_from_slice(&next);
                known += 1;
                known_messages += usize::from(is_message);
                continue;
            }
        }
        missing += 1;
        missing_messages += usize::from(is_message);
    }
    let cost_complete = known_cost > 0 && missing_cost == 0;
    json!({"usageAvailable":known>0,"usageComplete":known>0&&missing==0,
        "knownUsageMessages":known_messages,"missingUsageMessages":missing_messages,
        "knownUsageRecords":known,"missingUsageRecords":missing,
        "tokens":if known>0 {json!({"input":totals[0],"output":totals[1],"cacheRead":totals[2],"cacheWrite":totals[3],"total":totals[4]})} else {Value::Null},
        "cost":if cost_complete {json!(cost)} else {Value::Null},
        "costAvailable":cost_complete,"costComplete":cost_complete,
        "knownCost":if known_cost>0 {json!(cost)} else {Value::Null},
        "knownCostRecords":known_cost,"missingCostRecords":missing_cost})
}

