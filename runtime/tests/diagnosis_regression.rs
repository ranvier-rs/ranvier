//! M435 U6 (O2) regression: the six DIAG-CMP-01 incidents (stored traces of
//! the Ranvier reference implementation, before recovery) diagnosed with
//! `ranvier.diagnosis.v1`, compared with that experiment's answer key for the
//! Ranvier treatment (`experiments/dur-cmp-01/diag/keys.json`, committed before
//! judging). The key states what the record can honestly show.
//!
//! Mapping from the key's questions:
//! - Q1 last step with a result → last `completed` step;
//! - Q2 effect per step → `effect`, which must be one of the accepted answers;
//! - Q4 cause → `interrupted` for process_stopped/cannot_tell, `fault` (with
//!   the fault payload) for permanent_failure and unknown_result;
//! - Q5 next action → `confirm_external` (rerun_safe from the app's declared
//!   policy: the reference app sends idempotency keys for stock, payment and
//!   notification, not for the carrier) or `review_fault`.

use ranvier_core::schematic::Schematic;
use ranvier_runtime::diagnosis::*;
use ranvier_runtime::persistence::PersistedTrace;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/diag_cmp_01");

struct Key {
    order: &'static str,
    last_step: &'static str,
    effects: [(&'static str, &'static [&'static str]); 4],
    cause: &'static [&'static str],
    next: &'static str,
}

// keys.json, treatment "ranvier" (SHA-256 08865392…, see the DIAG-CMP-01 record).
const KEYS: [Key; 6] = [
    Key {
        order: "ord-1",
        last_step: "reserve",
        effects: [
            ("reserve", &["applied"]),
            ("charge", &["unknown"]),
            ("book", &["not_applied", "unknown"]),
            ("notify", &["not_applied", "unknown"]),
        ],
        cause: &["process_stopped", "cannot_tell"],
        next: "rerun_safe",
    },
    Key {
        order: "ord-2",
        last_step: "charge",
        effects: [
            ("reserve", &["applied"]),
            ("charge", &["applied"]),
            ("book", &["unknown"]),
            ("notify", &["not_applied", "unknown"]),
        ],
        cause: &["process_stopped", "cannot_tell"],
        next: "check_carrier_first",
    },
    Key {
        order: "ord-3",
        last_step: "charge",
        effects: [
            ("reserve", &["applied"]),
            ("charge", &["applied"]),
            ("book", &["unknown"]),
            ("notify", &["not_applied", "unknown"]),
        ],
        cause: &["process_stopped", "cannot_tell"],
        next: "check_carrier_first",
    },
    Key {
        order: "ord-4",
        last_step: "book",
        effects: [
            ("reserve", &["applied"]),
            ("charge", &["applied"]),
            ("book", &["not_applied", "unknown"]),
            ("notify", &["not_applied", "unknown"]),
        ],
        cause: &["permanent_failure"],
        next: "fail_or_compensate",
    },
    Key {
        order: "ord-5",
        last_step: "book",
        effects: [
            ("reserve", &["applied"]),
            ("charge", &["applied"]),
            ("book", &["unknown"]),
            ("notify", &["not_applied", "unknown"]),
        ],
        cause: &["unknown_result"],
        next: "check_carrier_first",
    },
    Key {
        order: "ord-6",
        last_step: "book",
        effects: [
            ("reserve", &["applied"]),
            ("charge", &["applied"]),
            ("book", &["applied"]),
            ("notify", &["unknown"]),
        ],
        cause: &["process_stopped", "cannot_tell"],
        next: "rerun_safe",
    },
];

fn label(short: &str) -> &'static str {
    match short {
        "reserve" => "ReserveStock",
        "charge" => "ChargePayment",
        "book" => "BookShipment",
        "notify" => "NotifyCustomer",
        other => panic!("unknown step {other}"),
    }
}

fn effect_name(effect: EffectState) -> String {
    serde_json::to_value(effect)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}

fn load<T: serde::de::DeserializeOwned>(name: &str) -> T {
    let text = std::fs::read_to_string(format!("{FIXTURES}/{name}")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn diagnosis_matches_the_diag_cmp_01_key_for_all_six_incidents() {
    let schematic: Schematic = load("schematic.json");
    let options = DiagnosisOptions::new()
        .with_fault_payload()
        .with_rerun_safe("ReserveStock")
        .with_rerun_safe("ChargePayment")
        .with_rerun_safe("NotifyCustomer");
    for key in &KEYS {
        let trace: PersistedTrace = load(&format!("{}.json", key.order));
        let diagnosis = diagnose(&trace, &schematic, &options);
        let order = key.order;
        assert_eq!(diagnosis.kind, DIAGNOSIS_KIND);
        assert!(diagnosis.schematic_match, "{order}");

        // Q1: last step with a recorded result (completed or failed).
        let last = diagnosis
            .steps
            .iter()
            .filter(|s| matches!(s.state, StepState::Completed | StepState::Failed))
            .next_back()
            .and_then(|s| s.label.as_deref());
        assert_eq!(last, Some(label(key.last_step)), "{order} Q1");

        // Q2: every effect is one of the accepted answers.
        for (short, accepted) in key.effects {
            let step = diagnosis
                .steps
                .iter()
                .find(|s| s.label.as_deref() == Some(label(short)))
                .unwrap_or_else(|| panic!("{order}: no step {short}"));
            let effect = effect_name(step.effect);
            assert!(
                accepted.contains(&effect.as_str()),
                "{order} Q2 {short}: {effect} not in {accepted:?}"
            );
        }

        // Q4: cause.
        if key.cause.contains(&"process_stopped") {
            assert_eq!(diagnosis.cause, StopCause::Interrupted, "{order} Q4");
            assert!(diagnosis.fault.is_none(), "{order}");
        } else {
            assert_eq!(diagnosis.cause, StopCause::Fault, "{order} Q4");
            let fault = diagnosis.fault.as_ref().expect("fault payload").to_string();
            let marker = if key.cause == ["permanent_failure"] {
                "Permanent"
            } else {
                "Unknown"
            };
            assert!(fault.contains(marker), "{order} Q4: {fault}");
        }

        // Q5: next action.
        let first = &diagnosis.next[0];
        match key.next {
            "rerun_safe" => {
                assert_eq!(first.action, NextActionKind::ConfirmExternal, "{order} Q5");
                assert_eq!(first.rerun_safe, Some(true), "{order} Q5");
            }
            "check_carrier_first" if diagnosis.cause == StopCause::Interrupted => {
                assert_eq!(first.action, NextActionKind::ConfirmExternal, "{order} Q5");
                assert_eq!(first.rerun_safe, Some(false), "{order} Q5");
                let step = first.step.unwrap();
                assert_eq!(
                    diagnosis.steps[step as usize - 1].label.as_deref(),
                    Some("BookShipment")
                );
            }
            // An unknown carrier result recorded as a fault: the payload says
            // "Unknown", so the agent checks the carrier before deciding.
            "check_carrier_first" | "fail_or_compensate" => {
                assert!(
                    diagnosis
                        .next
                        .iter()
                        .any(|n| n.action == NextActionKind::ReviewFault),
                    "{order} Q5"
                );
            }
            other => panic!("unmapped key {other}"),
        }
    }
}

#[test]
fn another_schematic_version_drops_labels() {
    let mut schematic: Schematic = load("schematic.json");
    schematic.schema_version = "2.1".into();
    let trace: PersistedTrace = load("ord-1.json");
    let diagnosis = diagnose(&trace, &schematic, &DiagnosisOptions::new());
    assert!(!diagnosis.schematic_match);
    assert!(diagnosis.steps.iter().all(|s| s.label.is_none()));
    assert_eq!(diagnosis.next[0].rerun_safe, Some(false));
    // Steps still come from the record.
    assert_eq!(diagnosis.steps.len(), 2);
}

#[test]
fn fault_payload_is_omitted_by_default() {
    let schematic: Schematic = load("schematic.json");
    let trace: PersistedTrace = load("ord-4.json");
    let diagnosis = diagnose(&trace, &schematic, &DiagnosisOptions::new());
    assert_eq!(diagnosis.cause, StopCause::Fault);
    assert!(diagnosis.fault.is_none());
    let json = serde_json::to_value(&diagnosis).unwrap();
    assert_eq!(json["kind"], "ranvier.diagnosis.v1");
    assert_eq!(json["completion"], "fault");
    assert_eq!(json["steps"][0]["effect"], "applied");
}
